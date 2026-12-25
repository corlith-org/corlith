//! Hostile and malformed documents: refused with located errors that repeat nothing of what was
//! sent, and never a panic.

mod common;

use common::{FILE, designed, document, documents, every_kind, ordinary, problems, valid};
use corlith_composition::content_only::content_only;
use corlith_composition::convert::{
    add_design, remove_design, show_design, show_without_design, simplify,
};
use corlith_composition::{
    Composition, CompositionField, CompositionSettings, DesignedRules, InlineRules, check,
    check_links, plain,
};
use corlith_entity::FieldType;
use proptest::prelude::*;
use serde_json::{Map, Value, json};

/// Everything that reads a value from outside.
fn read_everything(value: &Value) {
    let field = CompositionField;
    let settings = json!({ "design": true });
    let _ = field.validate_value_text(value, &settings);
    let _ = field.embedded(value, &settings);
    let _ = field.normalize(value.clone(), &settings);
    for convert in [add_design, remove_design, show_design, show_without_design] {
        let _ = convert(value);
    }
    if let Some(mut composition) = Composition::from_value(value) {
        let _ = plain::parts(&composition.parts);
        let _ = simplify(&composition, &designed(), None);
        let _ = content_only(&composition, &composition, &|_, _, _| false);
        let _ = check_links(&composition, &InlineRules::all());
        composition.retain_embeds(&|_| false);
        composition.retain(&|_, entry| entry.is_none());
    }
}

const NASTY: &[&str] = &[
    "red;}body{display:none",
    "javascript:alert(1)",
    "url(https://evil.example/x)",
    "<script>alert(1)</script>",
    "\u{0}",
    "\u{202E}",
    "__proto__",
    "constructor",
    "../../etc/passwd",
    "",
];

fn nasty_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        prop::sample::select(NASTY).prop_map(|text| json!(text)),
        any::<i64>().prop_map(|number| json!(number)),
        Just(json!(u64::MAX)),
        Just(json!(1.5)),
        Just(json!(1e300)),
        any::<bool>().prop_map(|value| json!(value)),
        Just(Value::Null),
    ];
    leaf.prop_recursive(3, 12, 3, |inner| {
        let keys = prop::sample::select(vec![
            "kind",
            "id",
            "parts",
            "items",
            "columns",
            "design",
            "version",
            "styles",
            "self",
            "base",
            "at",
            "link",
            "text",
            "file",
            "conditions",
            "follow",
            "__proto__",
        ]);
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..3).prop_map(Value::Array),
            prop::collection::vec((keys, inner), 0..3).prop_map(|entries| {
                let map: Map<String, Value> = entries
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect();
                Value::Object(map)
            }),
        ]
    })
}

/// Pointers to every value inside `value`.
fn pointers(value: &Value, at: &str, out: &mut Vec<String>) {
    out.push(at.to_owned());
    match value {
        Value::Array(values) => {
            for (index, value) in values.iter().enumerate() {
                pointers(value, &format!("{at}/{index}"), out);
            }
        }
        Value::Object(map) => {
            for (key, value) in map {
                pointers(value, &format!("{at}/{key}"), out);
            }
        }
        _ => {}
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(192))]

    #[test]
    fn anything_at_all_is_read_without_a_panic(value in nasty_value()) {
        read_everything(&value);
        read_everything(&json!({ "parts": value }));
        read_everything(&json!({ "parts": [], "design": value }));
        read_everything(&json!({ "parts": [{ "kind": "box", "id": "b", "parts": value }], "design": { "version": 1, "parts": { "b": value } } }));
    }

    #[test]
    fn a_valid_document_spoilt_anywhere_is_refused_or_still_sound(
        stored in documents(true),
        at in any::<prop::sample::Index>(),
        nasty in nasty_value(),
    ) {
        let mut all = Vec::new();
        pointers(&stored, "", &mut all);
        let mut spoilt = stored.clone();
        *spoilt.pointer_mut(&all[at.index(all.len())]).expect("there") = nasty;
        read_everything(&spoilt);
        match check(&spoilt, &designed(), DesignedRules::all()) {
            Ok(composition) => {
                // Sound: what was checked is what is stored, and it compiles.
                let again = serde_json::to_value(&composition).expect("json");
                prop_assert!(check(&again, &designed(), DesignedRules::all()).is_ok());
                // As it was sent, too: that is what is stored.
                if let Some(design) = spoilt.get("design") {
                    let table = corlith_design::Table::core();
                    let made = corlith_design::compile(table, design, &table.devices);
                    prop_assert!(made.is_ok(), "{:?}: {}", made, design);
                }
            }
            Err(found) => {
                prop_assert!(!found.is_empty());
                for problem in found {
                    prop_assert!(!problem.is_empty());
                    // `__proto__` and `constructor` are valid ids, which a refusal may name.
                    for text in ["alert", "evil", "display:none", "passwd"] {
                        prop_assert!(!problem.contains(text), "{}", problem.as_str());
                    }
                }
            }
        }
    }
}

#[test]
fn malformed_parts_are_located_wherever_they_are() {
    let bad = json!({ "kind": "script", "id": "x" });
    let good = json!({ "kind": "separator", "id": "s" });
    let tabs = json!({ "kind": "tabs", "id": "t", "label": "T", "items": [
        { "id": "a", "title": "A", "parts": [good] }, { "id": "b", "title": "B", "parts": [bad] } ] });
    let value =
        json!({ "parts": [good, { "kind": "box", "id": "b1", "parts": [good, good, tabs] }] });
    let found = problems(&value);
    assert_eq!(found.len(), 1);
    assert!(found[0].starts_with("part 2.3.2:"), "{found:?}");
    let columns = json!({ "parts": [{ "kind": "columns", "id": "c", "columns": [{ "parts": [] }, { "parts": [bad] }] }] });
    assert!(problems(&columns)[0].starts_with("part 1.1:"));
}

#[test]
fn lists_do_not_pass_for_objects() {
    // The parser would take the values of an object in order, without their names.
    for value in [
        document(json!({ "kind": "notice", "id": "n", "tone": "error", "text": [["words"]] })),
        document(json!({ "kind": "columns", "id": "c", "columns": [[[]], { "parts": [] }] })),
        document(json!({ "kind": "map", "id": "m", "zoom": 3, "places": [["Shop", 1, 2]] })),
    ] {
        let found = problems(&value);
        assert_eq!(found.len(), 1, "{value}: {found:?}");
        assert!(found[0].starts_with("part 1:"), "{found:?}");
    }
    let entry = styled(json!({ "kind": "separator", "id": "x" }), json!(["Name"]));
    assert!(problems(&entry)[0].contains("`design.parts.x`"));
    // What is left out, empty or `null` means the same as ever.
    valid(&document(
        json!({ "kind": "list", "id": "l", "items": [[{ "text": "a", "marks": [], "link": null }]] }),
    ));
}

#[test]
fn a_design_leaves_out_what_is_not_set() {
    let separator = json!({ "kind": "separator", "id": "x" });
    for entry in [
        json!({ "styles": null }),
        json!({ "name": null }),
        json!({ "conditions": null }),
        json!({ "styles": { "self": { "base": null } } }),
        json!({ "styles": { "self": { "hover": { "at": null } } } }),
        json!({ "conditions": { "signed_in": true, "roles": null } }),
    ] {
        let found = problems(&styled(separator.clone(), entry.clone()));
        assert!(found[0].contains("`design.parts.x"), "{entry}: {found:?}");
    }
    for (key, value) in [
        ("off", Value::Null),
        ("page", Value::Null),
        ("page", json!({ "frame": null })),
    ] {
        let mut design = json!({ "version": 1 });
        design[key] = value;
        let found = problems(&json!({ "parts": [], "design": design }));
        let at = format!("`design.{key}` is not");
        assert!(found[0].contains(&at), "{design}: {found:?}");
    }
    valid(&json!({ "parts": [], "design": { "version": 1, "off": true } }));
}

#[test]
fn ids_are_one_namespace_and_may_be_any_word() {
    let tab = |id: &str, parts: Value| json!({ "id": id, "title": "T", "parts": parts });
    let part = |id: &str| json!([{ "kind": "separator", "id": id }]);
    let tabs =
        |items: Value| document(json!({ "kind": "tabs", "id": "t", "label": "T", "items": items }));
    valid(&tabs(json!([tab("a", part("b")), tab("c", json!([]))])));
    for twice in [
        json!([tab("a", part("a"))]),
        json!([tab("a", part("b")), tab("b", json!([]))]),
        json!([tab("a", json!([])), tab("a", json!([]))]),
        json!([tab("t", json!([]))]),
    ] {
        let found = problems(&tabs(twice.clone()));
        assert!(found[0].contains("same id"), "{twice}: {found:?}");
    }
    // An ordinary composition may have such ids, and becoming designed changes none: whatever
    // reads them in JavaScript must not keep them as keys of a plain object.
    for id in ["__proto__", "constructor"] {
        let ordinary = document(json!({ "kind": "separator", "id": id }));
        let mut value = add_design(&ordinary).expect("designed");
        value["design"]["parts"] =
            json!({ id: { "styles": { "self": { "base": { "order": 1 } } } } });
        valid(&value);
        let table = corlith_design::Table::core();
        let made = corlith_design::compile(table, &value["design"], &table.devices);
        assert!(made.expect("compiles").classes.contains_key(id));
    }
}

#[test]
fn every_key_of_every_kind_is_strict() {
    for part in every_kind() {
        let kind = part["kind"].clone();
        valid(&document(part.clone()));
        let mut more = part.clone();
        more["onclick"] = json!("alert(1)");
        assert!(!problems(&document(more)).is_empty(), "{kind}");
        for key in part.as_object().expect("a part").keys() {
            if kind == "piece" && key == "settings" {
                continue; // its package's to say
            }
            let mut wrong = part.clone();
            wrong[key] = json!({ "html": "<b>" });
            let found = problems(&document(wrong));
            assert!(
                found.iter().any(|problem| problem.starts_with("part 1")),
                "{kind} {key}: {found:?}"
            );
        }
    }
    // An accordion says what its titles are, if only `null`.
    let accordion = json!({ "kind": "accordion", "id": "a", "items": [{ "id": "i", "title": "T", "parts": [] }] });
    assert!(!problems(&document(accordion)).is_empty());
}

#[test]
fn ordinary_fields_are_as_strict_as_before() {
    let old = [
        "paragraph",
        "quote",
        "file",
        "embed",
        "table",
        "columns",
        "group",
    ];
    for part in every_kind() {
        let kind = part["kind"].as_str().expect("a kind").to_owned();
        let mut value = document(part);
        let mark = "underline";
        let refused = |value: &Value| check(value, &ordinary(), DesignedRules::all()).is_err();
        if old.contains(&kind.as_str()) {
            let text = serde_json::to_string(&value).expect("json").contains(mark);
            assert_eq!(refused(&value), text, "{kind}");
        } else {
            assert!(refused(&value), "{kind}");
        }
        value = json!({ "parts": [], "design": { "version": 1 } });
        assert!(refused(&value));
    }
    for part in [
        json!({ "kind": "heading", "id": "h", "level": 2, "text": [], "link": { "path": "/a" } }),
        json!({ "kind": "heading", "id": "h", "level": 0, "text": [] }),
        json!({ "kind": "image", "id": "i", "file": FILE, "alt": "A", "opens_large": false }),
        json!({ "kind": "image", "id": "i", "file": FILE, "alt": "A", "link": { "path": "/a" } }),
        json!({ "kind": "image", "id": "i", "file": FILE, "alt": "A", "small": { "file": FILE, "on": "phone" } }),
        json!({ "kind": "list", "id": "l", "items": [[]], "icon": { "name": "star" } }),
        json!({ "kind": "code", "id": "c", "text": "a", "file_name": "a.rs" }),
        json!({ "kind": "code", "id": "c", "text": "a", "numbers": false }),
        json!({ "kind": "code", "id": "c", "text": "a", "copies": true }),
        json!({ "kind": "separator", "id": "s", "text": "Our breads" }),
        json!({ "kind": "separator", "id": "s", "icon": { "name": "star" } }),
    ] {
        assert!(
            check(&document(part.clone()), &ordinary(), &InlineRules::all()).is_err(),
            "{part}"
        );
        valid(&document(part));
    }
}

#[test]
fn links_lead_only_where_they_say() {
    let button =
        |link: Value| document(json!({ "kind": "button", "id": "b", "text": "T", "link": link }));
    for link in [
        json!({ "path": "/a?b=c#d" }),
        json!({ "web": "https://example.org/" }),
        json!({ "email": "a@example.org" }),
        json!({ "phone": "+33 (0)1 23.45-67" }),
        json!({ "anchor": "opening" }),
        json!({ "file": FILE }),
        json!({ "item": { "entity_type": "content", "id": FILE } }),
        json!({ "path": "/", "new_tab": true, "rel": ["nofollow", "sponsored"] }),
    ] {
        valid(&button(link));
    }
    for link in [
        json!({}),
        json!({ "new_tab": true }),
        json!({ "path": "/a", "web": "https://example.org/" }),
        json!({ "path": "https://evil.example/" }),
        json!({ "path": "//evil.example" }),
        json!({ "path": "/\\evil.example" }),
        json!({ "path": "javascript:alert(1)" }),
        json!({ "web": "javascript:alert(1)" }),
        json!({ "web": "/a" }),
        json!({ "web": "mailto:a@example.org" }),
        json!({ "email": "a@example.org?bcc=b@example.org" }),
        json!({ "email": "mailto:a@example.org" }),
        json!({ "email": "nobody" }),
        json!({ "phone": "javascript:1234" }),
        json!({ "phone": "12+34" }),
        json!({ "anchor": "a b" }),
        json!({ "anchor": "#a" }),
        json!({ "anchor": "" }),
        json!({ "file": "/etc/passwd" }),
        json!({ "item": { "entity_type": "Bad Type", "id": FILE } }),
        json!({ "path": "/a", "rel": ["nofollow", "nofollow"] }),
        json!({ "path": "/a", "rel": ["opener"] }),
        json!({ "path": "/a", "onclick": "x" }),
    ] {
        assert!(!problems(&button(link.clone())).is_empty(), "{link}");
    }
    // The text format decides about web links of a part as it does in text.
    let https_only = InlineRules {
        schemes: ["https".to_owned()].into(),
        relative: false,
        ..InlineRules::all()
    };
    let read = |link: Value| Composition::from_value(&button(link)).expect("parses");
    assert!(!check_links(&read(json!({ "path": "/a" })), &https_only).is_empty());
    assert!(!check_links(&read(json!({ "email": "a@example.org" })), &https_only).is_empty());
    assert!(check_links(&read(json!({ "web": "https://example.org/" })), &https_only).is_empty());
    assert!(check_links(&read(json!({ "phone": "12345" })), &https_only).is_empty());
}

fn styled(kind: Value, entry: Value) -> Value {
    json!({ "parts": [{ "kind": "separator", "id": "first" }, kind], "design": { "version": 1, "parts": { "x": entry } } })
}

#[test]
fn looks_are_held_to_the_table_and_located() {
    let heading = json!({ "kind": "heading", "id": "x", "level": 2, "text": [] });
    for (styles, expected) in [
        (
            json!({ "self": { "base": { "text_colour": "red;}body{x:y" } } }),
            "styles.self.base.text_colour` does not have a value",
        ),
        (
            json!({ "self": { "at": { "phone": { "order": 101 } } } }),
            "styles.self.at.phone.order` does not have a value",
        ),
        (
            json!({ "self": { "base": { "behaviour": 1 } } }),
            "styles.self.base` sets a property that does not exist",
        ),
        (
            json!({ "self": { "base": { "layout": "row" } } }),
            "styles.self.base.layout` cannot be set on this area",
        ),
        (
            json!({ "self": { "hover": { "order": 1 } } }),
            "styles.self.hover.order` cannot differ by state",
        ),
        (
            json!({ "self": { "focus": { "opacity": 0 } } }),
            "styles.self.focus.opacity` could hide",
        ),
        (
            json!({ "self": { "focus": { "at": { "phone": { "opacity": 0 } } } } }),
            "styles.self.focus.at.phone.opacity` could hide",
        ),
        (json!({ "caption": { "base": {} } }), "names an area"),
        (
            json!({ "self": { "at": { "Bad Name": {} } } }),
            "styles.self.at` is not for a valid device",
        ),
        (
            json!({ "self": { "at": { "wide": {} } } }),
            "is not for a valid device",
        ),
    ] {
        let found = problems(&styled(heading.clone(), json!({ "styles": styles })));
        assert_eq!(found.len(), 1, "{styles}: {found:?}");
        assert!(found[0].starts_with("part 2 (heading): "), "{found:?}");
        assert!(found[0].contains(expected), "{styles}: {found:?}");
    }
    let page = json!({ "parts": [], "design": { "version": 1, "page": { "styles": { "base": { "order": "1" } } } } });
    assert!(problems(&page)[0].starts_with("the page: `styles.base.order`"));
    // Every value the compilers' own samples refuse is refused here.
    let refused: Vec<Value> =
        serde_json::from_str(include_str!("../../corlith-design/samples/refused.json"))
            .expect("samples");
    for sample in refused {
        let name = sample["property"].as_str().expect("a name");
        let value = json!({ "parts": [], "design": { "version": 1, "page": { "styles": { "base": { name: sample["value"] } } } } });
        assert!(!problems(&value).is_empty(), "{sample}");
    }
}

#[test]
fn films_and_slideshows_are_behind_a_whole_part_that_can_hold_their_button() {
    let refused = |value: &Value, expected: &str| {
        let found = problems(value);
        assert!(
            found.iter().any(|problem| problem.contains(expected)),
            "{value}: {found:?}"
        );
    };
    let film = json!([{ "film": { "file": FILE, "start": 4, "end": 9, "not_on": ["phone"] } }, { "colour": { "token": "text" } }]);
    let shows = json!([{ "slideshow": { "files": [FILE, FILE], "every": 5000, "how": "slide", "zooms": "yes" } }]);
    let on = |styles: Value| {
        styled(
            json!({ "kind": "box", "id": "x", "parts": [] }),
            json!({ "styles": styles }),
        )
    };
    for background in [&film, &shows] {
        for kind in [
            json!({ "kind": "box", "id": "x", "parts": [] }),
            json!({ "kind": "group", "id": "x", "parts": [] }),
            json!({ "kind": "columns", "id": "x", "columns": [{ "parts": [] }, { "parts": [] }] }),
        ] {
            valid(&styled(
                kind,
                json!({ "styles": { "self": { "base": { "background": background } } } }),
            ));
        }
        let look = json!({ "background": background });
        let place = "can only be behind a whole box";
        for styles in [
            json!({ "self": { "at": { "phone": look } } }),
            json!({ "self": { "hover": look } }),
            json!({ "self": { "selected": { "at": { "phone": look } } } }),
        ] {
            refused(&on(styles), place);
        }
        for kind in [
            json!({ "kind": "heading", "id": "x", "level": 2, "text": [] }),
            json!({ "kind": "button", "id": "x", "text": "Go" }),
        ] {
            refused(
                &styled(kind, json!({ "styles": { "self": { "base": look } } })),
                place,
            );
        }
        let columns =
            json!({ "kind": "columns", "id": "x", "columns": [{ "parts": [] }, { "parts": [] }] });
        refused(
            &styled(columns, json!({ "styles": { "column": { "base": look } } })),
            place,
        );
        refused(
            &json!({ "parts": [], "design": { "version": 1, "page": { "styles": { "base": look } } } }),
            place,
        );
    }
    let two = json!([film[0], shows[0]]);
    refused(
        &on(json!({ "self": { "base": { "background": two } } })),
        "more than one film or slideshow",
    );
    for (start, end) in [(json!(9), 9), (json!(10), 9), (Value::Null, 0)] {
        let mut film = json!({ "file": FILE, "end": end });
        if !start.is_null() {
            film["start"] = start;
        }
        refused(
            &on(json!({ "self": { "base": { "background": [{ "film": film }] } } })),
            "background",
        );
    }
}

#[test]
fn a_malformed_design_is_located() {
    let separator = json!({ "kind": "separator", "id": "x" });
    for (entry, expected) in [
        (json!({ "class": "evil" }), "`design.parts.x` is not"),
        (json!({ "anchor": 1 }), "`design.parts.x.anchor` is not"),
        (
            json!({ "element": "script" }),
            "`design.parts.x.element` is not",
        ),
        (
            json!({ "conditions": { "country": "fr" } }),
            "`design.parts.x.conditions` is not",
        ),
        (
            json!({ "motion": { "name": "rise" } }),
            "`design.parts.x.motion` is not",
        ),
        (
            json!({ "styles": { "self": { "visited": {} } } }),
            "`design.parts.x.styles.self` is not",
        ),
        (
            json!({ "styles": { "self": { "hover": 1 } } }),
            "`design.parts.x.styles.self.hover` is not",
        ),
        (
            json!({ "styles": { "self": { "hover": { "at": 1 } } } }),
            "`design.parts.x.styles.self.hover.at` is not",
        ),
        (json!({ "styles": 1 }), "`design.parts.x.styles` is not"),
        (json!([]), "`design.parts.x` is not"),
    ] {
        let found = problems(&styled(separator.clone(), entry.clone()));
        assert!(found[0].contains(expected), "{entry}: {found:?}");
    }
    for (design, expected) in [
        (json!(1), "`design` is not"),
        (json!({}), "`design.version` is not"),
        (json!({ "version": 0 }), "`design.version` is not"),
        (json!({ "version": 1, "off": false }), "`design.off` is not"),
        (
            json!({ "version": 1, "follow": false }),
            "`design.follow` is not",
        ),
        (
            json!({ "version": 1, "follow": true, "parts": {} }),
            "`design.follow` is not",
        ),
        (
            json!({ "version": 1, "page": { "frame": "popup" } }),
            "`design.page.frame` is not",
        ),
        (
            json!({ "version": 1, "page": { "styles": { "base": 1 } } }),
            "`design.page.styles.base` is not",
        ),
        (
            json!({ "version": 1, "parts": [] }),
            "`design.parts` is not",
        ),
        (json!({ "version": 1, "css": "x" }), "`design` is not"),
        (json!({ "version": 2 }), "newer version of Corlith"),
    ] {
        let found = problems(&json!({ "parts": [], "design": design }));
        assert!(found[0].contains(expected), "{design}: {found:?}");
    }
    let orphan =
        json!({ "parts": [], "design": { "version": 1, "parts": { "gone": {}, "<b>": {} } } });
    let found = problems(&orphan);
    assert_eq!(found.len(), 2);
    assert!(
        found[0].contains("`?`") && found[1].contains("`gone`"),
        "{found:?}"
    );
}

#[test]
fn reserved_anchors_are_refused() {
    let anchors = |first: &str, second: &str| {
        json!({ "parts": [{ "kind": "separator", "id": "a" }, { "kind": "separator", "id": "b" }],
            "design": { "version": 1, "parts": { "a": { "anchor": first }, "b": { "anchor": second } } } })
    };
    valid(&anchors("opening", "opening-hours_2"));
    assert!(problems(&anchors("opening", "opening"))[0].contains("same anchor name"));
    for name in [
        "main",
        "app",
        "location",
        "document",
        "corlith-x",
        "step-up-form",
        "result-news-1",
    ] {
        assert!(
            problems(&anchors("opening", name))[0].contains("reserved"),
            "{name}"
        );
    }
    for name in ["", "Main", "1a", "a b", "a.b", "é", "a\n"] {
        assert!(
            problems(&anchors("opening", name))[0].contains("lower-case letter"),
            "{name}"
        );
    }
}

#[test]
fn conditions_and_other_values_say_something_that_can_be_decided() {
    let separator = json!({ "kind": "separator", "id": "x" });
    for entry in [
        json!({ "conditions": {} }),
        json!({ "conditions": { "roles": ["Not A Role"] } }),
        json!({ "conditions": { "roles": ["editor", "editor"] } }),
        json!({ "conditions": { "languages": ["french!"] } }),
        json!({ "conditions": { "from": "tomorrow" } }),
        json!({ "conditions": { "from": "2026-02-30T00:00:00Z" } }),
        json!({ "conditions": { "until": "2026-01-01" } }),
        json!({ "hide_on": ["phone", "phone"] }),
        json!({ "hide_on": ["phone;}"] }),
        json!({ "shared": ["a", "a"] }),
        json!({ "motion": { "name": "x;}", "when": "seen" } }),
        json!({ "name": "a\u{0}" }),
        json!({ "scroll": { "follows": "x;}" } }),
        json!({ "scroll": { "leaves": "grow" } }),
        json!({ "scroll": { "strength": 4 } }),
        json!({ "scroll": { "not_on": ["phone;}"] } }),
    ] {
        let found = problems(&styled(separator.clone(), entry.clone()));
        assert!(
            found[0].starts_with("part 2 (separator)"),
            "{entry}: {found:?}"
        );
    }
    for part in [
        json!({ "kind": "video", "id": "v", "source": { "outside": "youtube", "code": "a" }, "title": "T", "plays_itself": true }),
        json!({ "kind": "video", "id": "v", "source": { "outside": "youtube", "code": "../a" }, "title": "T" }),
        json!({ "kind": "video", "id": "v", "source": { "file": FILE, "code": "a" }, "title": "T" }),
        json!({ "kind": "video", "id": "v", "source": { "outside": "evil", "code": "a" }, "title": "T" }),
        json!({ "kind": "icon", "id": "i", "icon": { "name": "<svg>" } }),
        json!({ "kind": "icon", "id": "i", "icon": { "name": "star" }, "draws": { "when": "seen", "time": 99 } }),
        json!({ "kind": "slides", "id": "s", "label": "L", "items": [{ "id": "a", "title": "T", "parts": [] }], "across": 7 }),
        json!({ "kind": "slides", "id": "s", "label": "L", "items": [{ "id": "a", "title": "T", "parts": [] }], "across_on": { "phone;}": 1 } }),
        json!({ "kind": "slides", "id": "s", "label": "L", "items": [{ "id": "a", "title": "T", "parts": [] }], "across_on": { "phone": 0 } }),
        json!({ "kind": "listing", "id": "l", "listing": "news", "layout": "ticker", "pages": "more" }),
        json!({ "kind": "chart", "id": "c", "form": "pie", "title": "T", "rows": [{ "label": "L", "value": 1, "colour": "red" }] }),
        json!({ "kind": "piece", "id": "p", "plugin": "a", "name": "b", "settings": { "Not a key": 1 } }),
        json!({ "kind": "piece", "id": "p", "plugin": "a", "name": "b", "settings": { "x": [{ "y": "\u{0}" }] } }),
        json!({ "kind": "countdown", "id": "c", "until": "2026-01-01T00:00:00Z", "units": ["days"], "then": { "hide": false } }),
        json!({ "kind": "countdown", "id": "c", "until": "2026-01-01T00:00:00Z", "units": ["days"], "then": {} }),
        json!({ "kind": "tabs", "id": "t", "label": "T", "items": [{ "id": "t", "title": "Same id", "parts": [] }] }),
    ] {
        let found = problems(&document(part.clone()));
        assert!(
            found.iter().any(|problem| problem.starts_with("part 1")),
            "{part}: {found:?}"
        );
    }
}

#[test]
fn a_narrowed_designed_field_offers_only_its_kinds() {
    let settings = CompositionSettings::parse(
        &json!({ "design": true, "kinds": { "box": {}, "heading": { "levels": [2] } } }),
    )
    .expect("valid");
    let refused = |part: Value| check(&document(part), &settings, DesignedRules::all()).is_err();
    assert!(!refused(
        json!({ "kind": "box", "id": "b", "parts": [{ "kind": "heading", "id": "h", "level": 2, "text": [] }] })
    ));
    assert!(refused(
        json!({ "kind": "box", "id": "b", "parts": [{ "kind": "heading", "id": "h", "level": 1, "text": [] }] })
    ));
    assert!(refused(json!({ "kind": "spacer", "id": "s" })));
}
