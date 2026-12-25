//! Conversion both ways: nothing lost where nothing may be, and every loss listed where
//! something is.

mod common;

use std::collections::BTreeSet;

use common::{FILE, designed, document, documents, every_kind, ordinary, valid};
use corlith_composition::convert::{
    add_design, remove_design, show_design, show_without_design, simplify,
};
use corlith_composition::{Composition, InlineRules, OwnDesign, check, plain};
use proptest::prelude::*;
use serde_json::{Value, json};

fn bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).expect("json")
}

/// Whether `part` is as every field knows it.
fn is_ordinary(parts: &Value) {
    let value = json!({ "parts": parts });
    if let Err(found) = check(&value, &ordinary(), &InlineRules::all()) {
        panic!("{found:?}\n{value}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn switching_a_design_off_and_on_loses_nothing(stored in documents(true)) {
        valid(&stored);
        let on = show_design(&stored).expect("on");
        let off = show_without_design(&on).expect("off");
        valid(&off);
        prop_assert_eq!(&off["design"]["off"], &json!(true));
        prop_assert_eq!(bytes(&show_design(&off).expect("on again")), bytes(&on));
        // Switching to what it is already changes nothing.
        prop_assert_eq!(bytes(&show_without_design(&off).expect("off")), bytes(&off));
        prop_assert_eq!(bytes(&show_design(&on).expect("on")), bytes(&on));
        // The model holds all of it too.
        let read = Composition::from_value(&stored).expect("parses");
        prop_assert_eq!(serde_json::to_value(&read).expect("json"), stored);
    }

    #[test]
    fn a_design_added_and_removed_leaves_every_byte(stored in documents(false)) {
        // An ordinary composition: the plain form of a random one.
        let parts = plain::parts(&valid(&stored).parts);
        let ordinary = json!({ "parts": parts });
        let with = add_design(&ordinary).expect("added");
        prop_assert_eq!(&with["parts"], &ordinary["parts"]);
        prop_assert_eq!(bytes(&remove_design(&with).expect("removed")), bytes(&ordinary));
    }

    #[test]
    fn simplifying_lists_every_loss_and_leaves_an_ordinary_composition(stored in documents(false)) {
        let before = valid(&stored);
        let simplified = simplify(&before, &designed(), None).expect("simplifies");
        let losses = simplified.losses().to_vec();
        let after = simplified.accept();
        prop_assert!(after.design.is_none());
        let value = serde_json::to_value(&after).expect("json");
        is_ordinary(&value["parts"]);
        // A part that is not mentioned is still there, exactly as it was (what is inside a
        // container is compared by itself).
        let named: BTreeSet<&str> = losses.iter().filter_map(|loss| loss.part.as_deref()).collect();
        let kept: Vec<_> = after.walk().into_iter().map(|(part, _)| part).collect();
        for (part, _) in before.walk() {
            if named.contains(part.id()) {
                continue;
            }
            let same = kept.iter().find(|kept| kept.id() == part.id());
            prop_assert!(same.is_some(), "{} went without a word", part.id());
            if part.slots().is_empty() {
                prop_assert_eq!(same.copied(), Some(part));
            }
        }
        // And every entry that said something is mentioned.
        for (id, entry) in stored["design"]["parts"].as_object().expect("entries") {
            if entry.as_object().is_some_and(|entry| !entry.is_empty()) {
                prop_assert!(named.contains(id.as_str()), "the design of {} went", id);
            }
        }
    }
}

#[test]
fn every_kind_has_its_plain_form() {
    let text = |part: &Value| {
        let mut out = String::new();
        let mut stack = vec![part];
        while let Some(value) = stack.pop() {
            match value {
                Value::Array(values) => stack.extend(values.iter().rev()),
                Value::Object(map) => {
                    out.extend(map.get("text").and_then(Value::as_str));
                    stack.extend(map.values().rev());
                }
                _ => {}
            }
        }
        out
    };
    // Kind, the kinds it becomes, and words that must be among its own.
    let expected: &[(&str, &[&str], &str)] = &[
        ("paragraph", &["paragraph"], "words"),
        ("heading", &["paragraph"], "words"),
        ("list", &["list"], "words"),
        ("quote", &["quote"], "words"),
        ("image", &["image", "file"], "words"),
        ("file", &["file"], ""),
        ("embed", &["embed"], ""),
        ("table", &["table"], "words"),
        ("code", &["paragraph", "code"], "main.rs"),
        ("separator", &["separator", "paragraph"], "Our breads"),
        ("columns", &["columns"], "Inside"),
        ("group", &["group"], "Inside"),
        ("box", &["paragraph", "embed"], "Inside"),
        ("spacer", &[], ""),
        ("button", &["paragraph"], "See the shop"),
        ("icon", &["paragraph"], "Star"),
        ("video", &["paragraph"], "A film"),
        ("audio", &["file"], ""),
        ("shape_text", &["paragraph"], "Round and round"),
        ("notice", &["paragraph", "paragraph"], "Mind"),
        ("tabs", &["heading", "paragraph", "heading"], "Two"),
        ("accordion", &["heading", "paragraph"], "Why?"),
        ("slides", &["heading", "paragraph"], "First"),
        ("flip", &["heading", "paragraph", "heading"], "Back"),
        ("side_panel", &["heading", "paragraph"], "Site menu"),
        ("hint", &["paragraph", "paragraph"], "More about it"),
        ("counter", &["paragraph"], "> 1500.5 kg of flour"),
        ("progress", &["paragraph"], "Done: 62.5%"),
        ("rating", &["paragraph"], "Taste: 4.5 / 5"),
        ("countdown", &["paragraph"], "2026-12-24 17:00 UTC"),
        ("chart", &["paragraph", "table"], "Sales"),
        ("gallery", &["image", "image"], "words"),
        ("compare", &["image", "image"], "After"),
        ("map", &["list"], "Shop Open daily"),
        ("listing", &[], ""),
        ("menu", &[], ""),
        ("terms", &[], ""),
        ("search", &[], ""),
        ("trail", &[], ""),
        ("site", &[], ""),
        ("item", &[], ""),
        ("piece", &["paragraph"], "Inside"),
        ("changing_text", &["heading"], "Bread that is fresh, warm!"),
        ("icon_list", &["list"], "Rye"),
    ];
    let kinds = every_kind();
    let known: BTreeSet<&str> = kinds
        .iter()
        .filter_map(|part| part["kind"].as_str())
        .collect();
    let table: BTreeSet<&str> = corlith_design::Table::core()
        .kinds
        .keys()
        .map(String::as_str)
        .filter(|kind| *kind != "page")
        .collect();
    assert_eq!(known, table, "every kind of the table is here");
    assert_eq!(expected.len(), kinds.len());
    for (part, (kind, becomes, words)) in kinds.into_iter().zip(expected) {
        assert_eq!(part["kind"], *kind);
        let composition = valid(&document(part));
        let simplified = simplify(&composition, &designed(), None).expect("simplifies");
        let changed = !simplified.losses().is_empty();
        let after = serde_json::to_value(simplified.accept()).expect("json");
        let found: Vec<&str> = after["parts"]
            .as_array()
            .expect("parts")
            .iter()
            .filter_map(|part| part["kind"].as_str())
            .collect();
        assert_eq!(found, *becomes, "{kind}");
        assert!(text(&after).contains(words), "{kind}: {after}");
        assert_eq!(
            changed,
            serde_json::to_value(&composition).expect("json") != after,
            "{kind}"
        );
        is_ordinary(&after["parts"]);
    }
}

#[test]
fn links_find_a_place_in_the_plain_form() {
    let button = |link: Value| {
        let part = json!({ "kind": "button", "id": "b", "text": "Go", "link": link });
        let simplified = simplify(&valid(&document(part)), &designed(), None).expect("simplifies");
        serde_json::to_value(simplified.accept()).expect("json")["parts"].clone()
    };
    assert_eq!(button(json!({ "path": "/a" }))[0]["text"][0]["link"], "/a");
    assert_eq!(
        button(json!({ "email": "a@example.org" }))[0]["text"][0]["link"],
        "mailto:a@example.org"
    );
    assert_eq!(button(json!({ "file": FILE }))[1]["file"], FILE);
    let item = json!({ "item": { "entity_type": "content", "id": FILE } });
    assert_eq!(button(item)[1]["kind"], "embed");
    // A type this field does not embed: the words stay.
    let item = json!({ "item": { "entity_type": "user", "id": FILE } });
    assert_eq!(button(item).as_array().map(Vec::len), Some(1));
    assert_eq!(
        button(json!({ "phone": "+33 1 23" }))[1]["text"][0]["text"],
        "+33 1 23"
    );
}

#[test]
fn own_videos_and_nameless_icons_have_a_plain_form_too() {
    let video = json!({ "kind": "video", "id": "v", "source": { "file": FILE }, "title": "T", "plays_itself": true });
    let icon = json!({ "kind": "icon", "id": "i", "icon": { "name": "star" } });
    let composition = valid(&json!({ "parts": [video, icon] }));
    let simplified = simplify(&composition, &designed(), None).expect("simplifies");
    assert_eq!(simplified.losses().len(), 2);
    assert_eq!(
        serde_json::to_value(simplified.accept()).expect("json"),
        json!({ "parts": [{ "kind": "file", "id": "v", "file": FILE, "description": "T" }] })
    );
}

#[test]
fn containers_too_deep_for_an_ordinary_field_are_opened() {
    let mut part = json!({ "kind": "paragraph", "id": "p", "text": [{ "text": "deep" }] });
    for level in (1..=7).rev() {
        part = json!({ "kind": "group", "id": format!("g{level}"), "label": format!("L{level}"), "parts": [part] });
    }
    let simplified = simplify(&valid(&document(part)), &designed(), None).expect("simplifies");
    let named: Vec<_> = simplified
        .losses()
        .iter()
        .filter_map(|loss| loss.part.as_deref())
        .collect();
    assert_eq!(named, ["g4", "g5", "g6", "g7"]);
    let after = simplified.accept();
    assert_eq!(after.walk().iter().map(|(_, depth)| *depth).max(), Some(4));
    let text = serde_json::to_string(&after).expect("json");
    assert!(text.contains("L7") && text.contains("deep"));
    is_ordinary(&serde_json::to_value(&after.parts).expect("json"));
}

#[test]
fn simplifying_is_refused_while_a_part_has_conditions() {
    let mut value = json!({
        "parts": [{ "kind": "separator", "id": "a" }, { "kind": "separator", "id": "b" }],
        "design": { "version": 1, "off": true, "parts": { "b": { "conditions": { "signed_in": true } } } }
    });
    let refused = simplify(&valid(&value), &designed(), None).expect_err("refused");
    assert_eq!(refused.len(), 1);
    assert!(refused[0].starts_with("part 2 (separator)"), "{refused:?}");

    // A translation that follows is refused without the original's design, and with one that has
    // conditions.
    let original: OwnDesign = serde_json::from_value(value["design"].clone()).expect("a design");
    value["design"] = json!({ "version": 1, "follow": true });
    let follows = valid(&value);
    assert!(simplify(&follows, &designed(), None).is_err());
    assert!(simplify(&follows, &designed(), Some(&original)).is_err());
    let simplified = simplify(&follows, &designed(), Some(&OwnDesign::empty())).expect("fine");
    assert_eq!(simplified.losses().len(), 1);
}

#[test]
fn a_result_beyond_a_limit_is_refused() {
    let items: Vec<Value> = (0..50)
        .map(|at| json!({ "id": format!("i{at}"), "title": "T", "parts": [] }))
        .collect();
    let parts: Vec<Value> = (0..21)
        .map(|at| {
            let mut items = items.clone();
            for item in &mut items {
                item["id"] = json!(format!("{}-{at}", item["id"].as_str().expect("id")));
            }
            json!({ "kind": "accordion", "id": format!("a{at}"), "level": null, "items": items })
        })
        .collect();
    let refused = simplify(&valid(&json!({ "parts": parts })), &designed(), None);
    assert_eq!(refused.expect_err("refused"), ["has more than 1,000 parts"]);
}

#[test]
fn lossless_conversions_refuse_what_they_would_lose() {
    let plain = json!({ "parts": [{ "kind": "separator", "id": "s" }] });
    let with = add_design(&plain).expect("added");
    assert!(add_design(&with).is_err(), "has one already");
    assert!(add_design(&json!({ "parts": 1 })).is_err());
    assert!(add_design(&json!([])).is_err());
    assert_eq!(remove_design(&plain), Ok(plain.clone()));
    for design in [
        json!({ "version": 1, "off": true }),
        json!({ "version": 1, "page": {} }),
        json!({ "version": 1, "follow": true }),
        json!({ "version": 2 }),
    ] {
        let mut value = plain.clone();
        value["design"] = design;
        assert!(remove_design(&value).is_err(), "{value}");
    }
    let mut spacer = with.clone();
    spacer["parts"] = json!([{ "kind": "spacer", "id": "s" }]);
    assert!(remove_design(&spacer).is_err(), "the part would be unknown");
    for design in [
        json!({ "version": 1, "follow": true }),
        json!({ "version": 2 }),
    ] {
        let mut value = plain.clone();
        value["design"] = design;
        assert!(show_without_design(&value).is_err() && show_design(&value).is_err());
    }
    assert!(show_without_design(&plain).is_err());
}

#[test]
fn a_translation_follows_the_original_by_part_id() {
    let original: OwnDesign = serde_json::from_value(json!({
        "version": 1, "parts": { "a": { "anchor": "x" }, "gone": { "anchor": "y" } }
    }))
    .expect("a design");
    let mut value = json!({
        "parts": [{ "kind": "separator", "id": "a" }, { "kind": "separator", "id": "new" }],
        "design": { "version": 1, "follow": true }
    });
    let mut followed = valid(&value);
    followed.follow(&original);
    value["design"] = json!({ "version": 1, "parts": { "a": { "anchor": "x" } } });
    assert_eq!(serde_json::to_value(&followed).expect("json"), value);
    valid(&value);
    // Its own design is not touched.
    let own = followed.clone();
    followed.follow(&OwnDesign::empty());
    assert_eq!(followed, own);
}
