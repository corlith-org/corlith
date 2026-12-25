//! Designed compositions for the tests: one of every kind, and random valid ones.
#![allow(dead_code)]

use corlith_composition::{Composition, CompositionSettings, DesignedRules, check, model::Part};
use proptest::option;
use proptest::prelude::*;
use serde_json::{Map, Value, json};

pub const FILE: &str = "0190a000-0000-7000-8000-000000000001";
pub const ITEM: &str = "0190a000-0000-7000-8000-000000000002";

pub fn designed() -> CompositionSettings {
    CompositionSettings::parse(&json!({ "design": true })).expect("valid settings")
}

pub fn ordinary() -> CompositionSettings {
    CompositionSettings::parse(&json!({
        "max_parts": 1000, "max_depth": 4, "max_bytes": 512 * 1024,
        "kinds": {
            "paragraph": {}, "heading": { "levels": [1, 2, 3, 4, 5, 6] }, "list": {}, "quote": {},
            "image": {}, "file": {}, "embed": {}, "table": {}, "code": {}, "separator": {},
            "columns": { "max": 4 }, "group": {}
        }
    }))
    .expect("valid settings")
}

pub fn problems(value: &Value) -> Vec<String> {
    match check(value, &designed(), DesignedRules::all()) {
        Ok(_) => Vec::new(),
        Err(found) => found.iter().map(|text| text.as_str().to_owned()).collect(),
    }
}

pub fn valid(value: &Value) -> Composition {
    check(value, &designed(), DesignedRules::all())
        .unwrap_or_else(|found| panic!("{found:?}\n{value}"))
}

pub fn document(part: Value) -> Value {
    json!({ "parts": [part] })
}

/// One part of every kind the table of properties knows, most of their keys set.
pub fn every_kind() -> Vec<Value> {
    let runs = json!([{ "text": "Some " }, { "text": "words", "marks": ["strong", "underline"], "colour": "accent" }]);
    let inner =
        |id: &str| json!([{ "kind": "paragraph", "id": id, "text": [{ "text": "Inside" }] }]);
    let icon = json!({ "set": "extra", "name": "arrow-right" });
    let path = json!({ "path": "/shop", "new_tab": true, "rel": ["nofollow"] });
    vec![
        json!({ "kind": "paragraph", "id": "k1", "text": runs }),
        json!({ "kind": "heading", "id": "k2", "level": 0, "text": runs, "link": { "path": "/a" } }),
        json!({ "kind": "list", "id": "k3", "ordered": true, "items": [runs, []], "icon": icon }),
        json!({ "kind": "quote", "id": "k4", "text": runs, "citation": "Someone" }),
        json!({ "kind": "image", "id": "k5", "file": FILE, "alt": "A", "caption": runs, "link": { "file": FILE }, "opens_large": true, "small": { "file": FILE, "on": "phone" } }),
        json!({ "kind": "file", "id": "k6", "file": FILE, "description": "A file" }),
        json!({ "kind": "embed", "id": "k7", "entity_type": "content", "item": ITEM }),
        json!({ "kind": "table", "id": "k8", "header": true, "rows": [[runs, []]] }),
        json!({ "kind": "code", "id": "k9", "text": "let a = 1;", "language": "rust", "file_name": "main.rs", "numbers": true, "copies": true }),
        json!({ "kind": "separator", "id": "k10", "text": "Our breads", "icon": icon }),
        json!({ "kind": "columns", "id": "k11", "columns": [{ "parts": inner("k11a") }, { "parts": [] }] }),
        json!({ "kind": "group", "id": "k12", "label": "Aside", "parts": inner("k12a") }),
        json!({ "kind": "box", "id": "k13", "parts": inner("k13a"), "link": { "item": { "entity_type": "content", "id": ITEM } } }),
        json!({ "kind": "spacer", "id": "k14" }),
        json!({ "kind": "button", "id": "k15", "text": "See the shop", "link": path, "icon": icon, "icon_after": false, "second_text": "Now" }),
        json!({ "kind": "icon", "id": "k16", "icon": { "name": "star" }, "alt": "Star", "link": { "anchor": "opening" }, "draws": { "when": "seen", "time": 1200, "again": true, "filled": "after" } }),
        json!({ "kind": "video", "id": "k17", "source": { "outside": "vimeo", "code": "76979871" }, "title": "A film", "picture": FILE, "captions": FILE, "loop": true, "muted": true, "opens_large": true, "start": 5, "end": 60 }),
        json!({ "kind": "audio", "id": "k18", "file": FILE, "title": "A song" }),
        json!({ "kind": "shape_text", "id": "k19", "text": "Round and round", "line": "circle", "start": 25000, "reversed": true, "link": { "web": "https://example.org/" } }),
        json!({ "kind": "notice", "id": "k20", "tone": "warning", "title": "Mind", "text": runs, "closes": true }),
        json!({ "kind": "tabs", "id": "k21", "label": "Views", "items": [{ "id": "k21a", "title": "One", "icon": icon, "parts": inner("k21b") }, { "id": "k21c", "title": "Two", "parts": [] }], "at_side": true, "folds_on": "phone" }),
        json!({ "kind": "accordion", "id": "k22", "items": [{ "id": "k22a", "title": "Why?", "open": true, "picture": FILE, "parts": inner("k22b") }], "level": null, "one_open": true, "questions": true, "strips": true }),
        json!({ "kind": "slides", "id": "k23", "label": "Pictures", "items": [{ "id": "k23a", "title": "First", "parts": inner("k23b") }], "arrows": true, "dots": true, "loop": false, "plays_every": 5000, "across": 3, "across_on": { "phone": 1 } }),
        json!({ "kind": "flip", "id": "k24", "items": [{ "id": "k24a", "title": "Front", "parts": inner("k24b") }, { "id": "k24c", "title": "Back", "parts": [] }], "turns": "upwards" }),
        json!({ "kind": "side_panel", "id": "k25", "button": "Menu", "icon": icon, "side": "end", "label": "Site menu", "parts": inner("k25a") }),
        json!({ "kind": "hint", "id": "k26", "text": "More about it", "parts": inner("k26a") }),
        json!({ "kind": "counter", "id": "k27", "from": 0, "to": 1500500, "decimals": 1, "before": "> ", "after": " kg", "label": "of flour", "time": 2000 }),
        json!({ "kind": "progress", "id": "k28", "value": 62500, "label": "Done", "form": "half_ring" }),
        json!({ "kind": "rating", "id": "k29", "value": 4500, "of": 5000, "icon": { "name": "star" }, "label": "Taste" }),
        json!({ "kind": "countdown", "id": "k30", "until": "2026-12-24T18:00:00+01:00", "units": ["days", "hours"], "then": { "text": runs } }),
        json!({ "kind": "chart", "id": "k31", "form": "bars", "title": "Sales", "rows": [{ "label": "Bread", "value": 1500, "colour": { "token": "accent" } }, { "label": "Cake", "value": 0 }] }),
        json!({ "kind": "gallery", "id": "k32", "items": [{ "id": "k32a", "file": FILE, "alt": "One", "caption": runs, "groups": ["Summer"] }, { "id": "k32b", "file": FILE, "alt": "Two" }], "opens_large": true, "at_first": 6 }),
        json!({ "kind": "compare", "id": "k33", "before": { "file": FILE, "alt": "Old", "label": "Before" }, "after": { "file": FILE, "alt": "New", "label": "After" }, "start": 50000 }),
        json!({ "kind": "map", "id": "k34", "places": [{ "name": "Shop", "latitude": 48856600, "longitude": -2352200, "text": "Open daily" }], "zoom": 12 }),
        json!({ "kind": "listing", "id": "k35", "listing": "news", "limit": 5, "layout": "cards", "across": 3, "shows": ["picture", "title", "date", "author", "text", "more"], "pages": "numbered", "empty": "Nothing yet" }),
        json!({ "kind": "menu", "id": "k36", "menu": "main", "down": true, "button_on": "phone", "marked": "line" }),
        json!({ "kind": "terms", "id": "k37", "vocabulary": "tags", "counts": true }),
        json!({ "kind": "search", "id": "k38", "label": "Find", "behind_icon": true }),
        json!({ "kind": "trail", "id": "k39", "between": { "name": "chevron-right" }, "icon": { "name": "home" } }),
        json!({ "kind": "site", "id": "k40", "shows": "logo", "links_home": true }),
        json!({ "kind": "item", "id": "k41", "field": "title", "level": 1 }),
        json!({ "kind": "piece", "id": "k42", "plugin": "events", "name": "calendar", "settings": { "title": "Soon", "view": { "is": ["list", 3, null] } }, "parts": inner("k42a") }),
        json!({ "kind": "changing_text", "id": "k43", "before": "Bread that is ", "words": ["fresh", "warm"], "after": "!", "how": "typed", "level": 2, "loop": true }),
        json!({ "kind": "icon_list", "id": "k44", "items": [{ "id": "k44a", "icon": icon, "text": runs }, { "id": "k44b", "text": [{ "text": "Rye" }] }] }),
    ]
}

/// The golden values of every property.
fn property_values() -> Vec<(String, Value)> {
    let samples: Vec<Value> = serde_json::from_str(include_str!(
        "../../../corlith-design/samples/properties.json"
    ))
    .expect("samples");
    samples
        .into_iter()
        .map(|sample| {
            let name = sample["property"].as_str().expect("a name").to_owned();
            (name, sample["value"].clone())
        })
        .collect()
}

/// `moves`: it may have a film or a slideshow behind it.
fn look(
    kind: String,
    area: String,
    state: Option<&'static str>,
    moves: bool,
) -> BoxedStrategy<Value> {
    let table = corlith_design::Table::core();
    let sets = table.kinds[&kind][&area].clone();
    let fitting: Vec<(String, Value)> = property_values()
        .into_iter()
        .filter(|(name, value)| {
            let layers = value.as_array().filter(|_| name == "background");
            let still = layers
                .into_iter()
                .flatten()
                .all(|layer| layer.get("film").is_none() && layer.get("slideshow").is_none());
            let property = table.property(name).expect("known");
            (moves || still)
                && property.takers.iter().any(|taker| sets.contains(taker))
                && (state.is_none() || property.states)
                && (state != Some("focus") || property.focus)
        })
        .collect();
    prop::collection::vec(prop::sample::select(fitting), 0..4)
        .prop_map(|values| Value::Object(values.into_iter().collect()))
        .boxed()
}

fn area_styles(kind: &str, area: &str) -> BoxedStrategy<Value> {
    let moves = area == "self" && matches!(kind, "box" | "group" | "columns");
    let base = look(kind.to_owned(), area.to_owned(), None, moves);
    let look = |state| look(kind.to_owned(), area.to_owned(), state, false);
    (
        option::of(base),
        option::of(look(None)),
        option::of((look(Some("hover")), look(Some("hover")))),
        option::of(look(Some("focus"))),
        option::of(look(Some("selected"))),
    )
        .prop_map(|(base, phone, hover, focus, selected)| {
            let mut out = Map::new();
            let mut set = |key: &str, value: Option<Value>| {
                if let Some(value) = value {
                    out.insert(key.to_owned(), value);
                }
            };
            set("base", base);
            set("at", phone.map(|look| json!({ "phone": look })));
            set(
                "hover",
                hover.map(|(mut look, tablet)| {
                    look["at"] = json!({ "tablet": tablet });
                    look
                }),
            );
            set("focus", focus);
            set("selected", selected);
            Value::Object(out)
        })
        .boxed()
}

fn entry(id: String, kind: String, conditions: bool) -> BoxedStrategy<Value> {
    let areas: Vec<String> = corlith_design::Table::core().kinds[&kind]
        .keys()
        .cloned()
        .collect();
    let styles = prop::sample::select(areas).prop_flat_map(move |area| {
        area_styles(&kind, &area).prop_map(move |styles| json!({ area.clone(): styles }))
    });
    (
        option::of(styles),
        option::of("[A-Za-z <>&é]{0,12}"),
        any::<bool>(),
        option::of(Just(json!(["phone", "wide"]))),
        option::of(Just(
            json!({ "name": "rise", "when": "seen", "time": 400, "not_on": ["phone"] }),
        )),
        option::of(Just(json!(["main_button"]))),
        option::of(prop::sample::select(vec![
            json!({ "signed_in": true }),
            json!({ "roles": ["editor"], "languages": ["fr", "pt-BR"] }),
            json!({ "from": "2026-01-01T00:00:00Z", "until": "2026-02-01T00:00:00Z" }),
        ])),
    )
        .prop_map(move |(styles, name, anchor, hide, motion, shared, when)| {
            let mut out = Map::new();
            let mut set = |key: &str, value: Option<Value>| {
                if let Some(value) = value {
                    out.insert(key.to_owned(), value);
                }
            };
            set("styles", styles);
            set("name", name.map(Value::from));
            set("anchor", anchor.then(|| json!(format!("a-{id}"))));
            set("hide_on", hide);
            set("motion", motion);
            set("shared", shared);
            set("conditions", when.filter(|_| conditions));
            Value::Object(out)
        })
        .boxed()
}

/// Random trees of parts: any kind, containers in containers. Ids are given afterwards.
fn tree() -> impl Strategy<Value = Vec<Value>> {
    let text = "[a-zA-Z0-9 <>&;{}é\n]{0,16}";
    let leaf = (prop::sample::select(every_kind()), text).prop_map(|(mut part, text)| {
        for key in ["text", "caption"] {
            if let Some(Value::Array(runs)) = part.get_mut(key) {
                runs.push(json!({ "text": text }));
            }
        }
        part
    });
    let part = leaf.prop_recursive(4, 24, 4, |inner| {
        let parts = prop::collection::vec(inner, 0..4);
        (parts, 0..6_u8).prop_map(|(parts, holder)| match holder {
            0 => json!({ "kind": "group", "id": "", "parts": parts }),
            1 => json!({ "kind": "columns", "id": "", "columns": [{ "parts": [] }, { "parts": parts }] }),
            2 => json!({ "kind": "tabs", "id": "", "label": "T", "items": [{ "id": "", "title": "One", "parts": parts }] }),
            3 => json!({ "kind": "accordion", "id": "", "level": 4, "items": [{ "id": "", "title": "One", "parts": parts }] }),
            4 => json!({ "kind": "hint", "id": "", "text": "Hint", "parts": parts }),
            _ => json!({ "kind": "box", "id": "", "parts": parts }),
        })
    });
    prop::collection::vec(part, 0..5)
}

/// Give every part and item an id of its own.
fn number(value: &mut Value, next: &mut usize) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(|value| number(value, next)),
        Value::Object(map) => {
            // An item a link names has an id too, which is not a part's.
            if map.contains_key("id") && !map.contains_key("entity_type")
                || map.contains_key("kind")
            {
                *next += 1;
                map.insert("id".to_owned(), json!(format!("p{next}")));
            }
            for (key, value) in map.iter_mut() {
                if key != "settings" {
                    number(value, next);
                }
            }
        }
        _ => {}
    }
}

/// Valid designed compositions, conditions included when asked for.
pub fn documents(conditions: bool) -> impl Strategy<Value = Value> {
    tree().prop_flat_map(move |parts| {
        let mut parts = Value::Array(parts);
        number(&mut parts, &mut 0);
        let composition = Composition::from_value(&json!({ "parts": parts })).expect("parses");
        let entries: Vec<_> = composition
            .walk()
            .into_iter()
            .map(|(part, _): (&Part, u8)| {
                let id = part.id().to_owned();
                let entry = entry(id.clone(), part.kind().to_owned(), conditions);
                (Just(id), option::of(entry))
            })
            .collect();
        let page = option::of(area_styles("page", "self"));
        (Just(parts), entries, page, any::<bool>()).prop_map(|(parts, entries, page, off)| {
            let entries: Map<String, Value> = entries
                .into_iter()
                .filter_map(|(id, entry)| Some((id, entry?)))
                .collect();
            let mut design = json!({ "version": 1, "parts": entries });
            if let Some(styles) = page {
                design["page"] = json!({ "frame": "blank", "hide_title": false, "styles": styles });
            }
            if off {
                design["off"] = json!(true);
            }
            json!({ "parts": parts, "design": design })
        })
    })
}
