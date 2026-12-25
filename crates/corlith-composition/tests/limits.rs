//! Every limit, just inside and just outside.

mod common;

use common::{FILE, designed, document, problems, valid};
use corlith_composition::check_kinds::KindLimits;
use corlith_composition::{
    CompositionSettings, DesignedRules, InlineRules, Limits, MAX_BYTES, MAX_DEPTH,
    MAX_DESIGNED_BYTES, MAX_DESIGNED_DEPTH, MAX_PARTS, check,
};
use serde_json::{Map, Value, json};

/// `inside` is valid and `outside` is refused by a message holding `needle`.
fn bounds(what: &str, inside: &Value, outside: &Value, needle: &str) {
    let found = problems(inside);
    assert!(found.is_empty(), "{what}, inside: {found:?}");
    let found = problems(outside);
    assert!(
        found.iter().any(|problem| problem.contains(needle)),
        "{what}, outside: {found:?}"
    );
}

fn separators(count: usize) -> Vec<Value> {
    (0..count)
        .map(|at| json!({ "kind": "separator", "id": format!("s{at}") }))
        .collect()
}

fn nested(depth: usize) -> Value {
    let mut part = json!({ "kind": "separator", "id": "s" });
    for level in 1..depth {
        part = json!({ "kind": "box", "id": format!("b{level}"), "parts": [part] });
    }
    document(part)
}

/// One part with an entry.
fn entry(kind: Value, entry: Value) -> Value {
    let id = kind["id"].as_str().expect("an id").to_owned();
    json!({ "parts": [kind], "design": { "version": 1, "parts": { id: entry } } })
}

fn separator(design: Value) -> Value {
    entry(json!({ "kind": "separator", "id": "s" }), design)
}

fn limit(name: &str) -> usize {
    corlith_design::Table::core().limit(name) as usize
}

#[test]
fn the_limits_are_those_of_the_design_document() {
    // Section 3.3. Those of parts and depth are in the crate too, for fields without a design.
    let table = serde_json::to_value(&corlith_design::Table::core().limits).expect("json");
    assert_eq!(
        table,
        json!({
            "parts": MAX_PARTS, "depth": MAX_DESIGNED_DEPTH,
            "declarations_page": 20_000, "declarations_part": 200, "sheet_bytes": 256 * 1024,
            "devices": 7, "items": 50, "areas": 20, "shared": 10,
            "piece_settings_bytes": 64 * 1024, "motion_ms": 10_000, "motion_each_ms": 2_000,
            "slide_ms_min": 2_000, "slide_ms_max": 60_000, "zoom_min": 1, "zoom_max": 20,
            "pattern_height_min": 4, "pattern_height_max": 64, "pattern_weight_max": 12
        })
    );
}

#[test]
fn parts_and_depth() {
    bounds(
        "parts",
        &json!({ "parts": separators(1000) }),
        &json!({ "parts": separators(1001) }),
        "more than 1,000 parts",
    );
    bounds("depth", &nested(8), &nested(9), "deeper than 8 levels");
    // Eight levels of the container that nests deepest are well within the JSON limit.
    let mut part =
        json!({ "kind": "table", "id": "t", "rows": [[[{ "text": "a", "marks": ["strong"] }]]] });
    for level in 1..8 {
        part = json!({ "kind": "tabs", "id": format!("t{level}"), "label": "T",
            "items": [{ "id": format!("i{level}"), "title": "T", "parts": [part] }] });
    }
    valid(&document(part));
}

/// A document of exactly `bytes` bytes.
fn sized(bytes: usize) -> Value {
    let mut parts: Vec<Value> = (0..bytes / 9_000)
        .map(|at| json!({ "kind": "paragraph", "id": format!("p{at}"), "text": [{ "text": "x".repeat(8_900) }] }))
        .collect();
    parts.push(json!({ "kind": "code", "id": "rest", "text": "" }));
    let mut value = json!({ "parts": parts });
    let rest = bytes - serde_json::to_vec(&value).expect("json").len();
    let last = value["parts"].as_array().map_or(0, Vec::len) - 1;
    value["parts"][last]["text"] = json!("x".repeat(rest));
    assert_eq!(serde_json::to_vec(&value).expect("json").len(), bytes);
    value
}

#[test]
fn bytes() {
    let most = MAX_DESIGNED_BYTES as usize;
    bounds(
        "bytes",
        &sized(most),
        &sized(most + 1),
        "larger than 786432 bytes",
    );
    // The design counts.
    let mut value = sized(most - 10);
    value["design"] = json!({ "version": 1 });
    assert_eq!(problems(&value), ["is larger than 786432 bytes"]);
}

#[test]
fn json_nesting() {
    let piece = |depth: usize| {
        let mut value = json!(1);
        for _ in 0..depth {
            value = json!([value]);
        }
        document(
            json!({ "kind": "piece", "id": "p", "plugin": "a", "name": "b", "settings": { "x": value } }),
        )
    };
    // The composition, its parts, the part, its settings and the setting are five.
    bounds("nesting", &piece(43), &piece(44), "nested too deeply");
}

#[test]
fn ordinary_fields_keep_their_own_limits() {
    let settings = CompositionSettings::parse(
        &json!({ "max_parts": MAX_PARTS, "max_depth": MAX_DEPTH, "max_bytes": MAX_BYTES }),
    )
    .expect("valid");
    let refused = |value: &Value| check(value, &settings, DesignedRules::all()).err();
    let groups = |depth: usize| {
        let mut part = json!({ "kind": "separator", "id": "s" });
        for level in 1..depth {
            part = json!({ "kind": "group", "id": format!("g{level}"), "parts": [part] });
        }
        document(part)
    };
    assert_eq!(refused(&groups(4)), None);
    assert!(refused(&groups(5)).is_some());
    assert_eq!(refused(&sized(MAX_BYTES as usize)), None);
    assert!(refused(&sized(MAX_BYTES as usize + 1)).is_some());
}

#[test]
fn values_of_a_part_and_of_a_page() {
    // Four areas of 50 values: each in the base and on devices, 10 at a time.
    let look = json!({ "order": 1, "grow": 1, "shrink": 1, "width": { "auto": true }, "height": { "auto": true },
        "column_span": 1, "row_span": 1, "opacity": 500, "align_self": "end", "spread_self": "end" });
    let area = json!({ "base": look, "at": { "a": look, "b": look, "c": look, "d": look } });
    let part = |id: &str| json!({ "kind": "accordion", "id": id, "level": null, "items": [{ "id": format!("{id}-i"), "title": "T", "parts": [] }] });
    let full = json!({ "styles": { "self": area, "entry": area, "title": area, "panel": area } });
    let mut over = full.clone();
    over["styles"]["self"]["at"]["e"] = json!({ "order": 1 });
    bounds(
        "a part",
        &entry(part("a"), full.clone()),
        &entry(part("a"), over),
        "more than 200 values",
    );

    let page = |parts: usize, more: Option<Value>| {
        let ids: Vec<String> = (0..parts).map(|at| format!("a{at}")).collect();
        let mut design = json!({ "version": 1, "parts": ids.iter().map(|id| (id.clone(), full.clone())).collect::<Map<_, _>>() });
        if let Some(styles) = more {
            design["page"] = json!({ "styles": styles });
        }
        json!({ "parts": ids.iter().map(|id| part(id)).collect::<Vec<_>>(), "design": design })
    };
    bounds(
        "a page",
        &page(100, None),
        &page(100, Some(json!({ "base": { "order": 1 } }))),
        "more than 20000 values",
    );
}

#[test]
fn the_page_itself_has_a_parts_limit() {
    let page = |more: usize| {
        let text: Map<String, Value> = [
            ("order", json!(1)),
            ("grow", json!(1)),
            ("shrink", json!(1)),
            ("column_span", json!(1)),
            ("row_span", json!(1)),
            ("opacity", json!(1)),
            ("stack", json!(1)),
            ("text_columns", json!(1)),
            ("font_weight", json!(400)),
            ("line_height", json!(1000)),
            ("width", json!({ "auto": true })),
            ("height", json!({ "auto": true })),
            ("min_width", json!({ "auto": true })),
            ("min_height", json!({ "auto": true })),
            ("basis", json!({ "auto": true })),
            ("wrap", json!("yes")),
            ("align", json!("end")),
            ("cells", json!("end")),
            ("lines", json!("end")),
            ("spread", json!("end")),
            ("layout", json!("row")),
            ("overflow", json!("hidden")),
            ("position", json!("relative")),
            ("align_self", json!("end")),
            ("spread_self", json!("end")),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
        assert_eq!(text.len(), 25);
        let devices: Map<String, Value> =
            (0..7).map(|at| (format!("d{at}"), json!(text))).collect();
        let hover: Map<String, Value> = [("opacity", json!(2)), ("font_weight", json!(500))]
            .into_iter()
            .take(more)
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        json!({ "parts": [], "design": { "version": 1, "page": { "styles": { "base": text, "at": devices, "hover": hover } } } })
    };
    bounds(
        "the page",
        &page(0),
        &page(1),
        "the page: sets more than 200 values",
    );
}

/// Parts whose looks differ, `count` of them, each making a rule of a few hundred bytes.
fn sheet(count: usize) -> Value {
    let ids: Vec<String> = (0..count).map(|at| format!("s{at}")).collect();
    let entries: Map<String, Value> = ids
        .iter()
        .enumerate()
        .map(|(at, id)| {
            let stop = |at: usize| json!({ "colour": { "token": "surface", "opacity": 500 }, "at": at });
            let linear = json!({ "linear": { "angle": at, "stops": [stop(at), stop(at + 1), stop(at + 2), stop(at + 3)] } });
            (id.clone(), json!({ "styles": { "self": { "base": { "background": [linear] } } } }))
        })
        .collect();
    let parts: Vec<Value> = ids
        .iter()
        .map(|id| json!({ "kind": "separator", "id": id }))
        .collect();
    json!({ "parts": parts, "design": { "version": 1, "parts": entries } })
}

#[test]
fn the_compiled_sheet() {
    let table = corlith_design::Table::core();
    let size = |count: usize| {
        corlith_design::compile(table, &sheet(count)["design"], &table.devices)
            .expect("compiles")
            .css
            .len()
    };
    // The most parts whose sheet is within the limit.
    let (mut least, mut most) = (1, 1000);
    assert!(size(most) > limit("sheet_bytes"));
    while most - least > 1 {
        let middle = usize::midpoint(least, most);
        if size(middle) <= limit("sheet_bytes") {
            least = middle;
        } else {
            most = middle;
        }
    }
    bounds(
        "the sheet",
        &sheet(least),
        &sheet(least + 1),
        "larger than 256 KiB",
    );
}

#[test]
fn an_entry_of_the_design() {
    let devices = |count: usize| {
        let at: Map<String, Value> = (0..count).map(|at| (format!("d{at}"), json!({}))).collect();
        separator(json!({ "styles": { "self": { "at": at } } }))
    };
    bounds("devices", &devices(7), &devices(8), "more than 7 devices");
    let names = |count: usize| (0..count).map(|at| format!("n{at}")).collect::<Vec<_>>();
    let long = |count: usize| "x".repeat(count);
    let motion = |key: &str, value: i64| {
        let mut motion = json!({ "name": "rise", "when": "load" });
        motion[key] = json!(value);
        json!({ "motion": motion })
    };
    for (what, inside, outside, needle) in [
        (
            "hide_on",
            json!({ "hide_on": names(8) }),
            json!({ "hide_on": names(9) }),
            "0 to 8",
        ),
        (
            "shared",
            json!({ "shared": names(10) }),
            json!({ "shared": names(11) }),
            "0 to 10",
        ),
        (
            "roles",
            json!({ "conditions": { "roles": names(50) } }),
            json!({ "conditions": { "roles": names(51) } }),
            "1 to 50",
        ),
        (
            "no roles",
            json!({ "conditions": { "roles": names(1) } }),
            json!({ "conditions": { "roles": [] } }),
            "1 to 50",
        ),
        (
            "no languages",
            json!({ "conditions": { "languages": ["fr"] } }),
            json!({ "conditions": { "languages": [] } }),
            "1 to 50",
        ),
        (
            "name",
            json!({ "name": long(128) }),
            json!({ "name": long(129) }),
            "128 characters",
        ),
        (
            "label",
            json!({ "label": long(512) }),
            json!({ "label": long(513) }),
            "512 characters",
        ),
        (
            "anchor",
            json!({ "anchor": long(64) }),
            json!({ "anchor": long(65) }),
            "64 characters",
        ),
        (
            "a shared name",
            json!({ "shared": [long(32)] }),
            json!({ "shared": [long(33)] }),
            "not a valid name",
        ),
        (
            "time",
            motion("time", 10_000),
            motion("time", 10_001),
            "0 to 10000",
        ),
        (
            "no time",
            motion("time", 0),
            motion("time", -1),
            "0 to 10000",
        ),
        (
            "delay",
            motion("delay", 10_000),
            motion("delay", 10_001),
            "0 to 10000",
        ),
        (
            "each",
            motion("each", 2_000),
            motion("each", 2_001),
            "0 to 2000",
        ),
        (
            "until",
            json!({ "conditions": { "from": "2026-01-01T00:00:00Z", "until": "2026-01-01T00:00:01Z" } }),
            json!({ "conditions": { "from": "2026-01-01T00:00:00Z", "until": "2026-01-01T01:00:00+01:00" } }),
            "after the start",
        ),
    ] {
        bounds(what, &separator(inside), &separator(outside), needle);
    }
    let pattern = |key: &str, value: Value| {
        let mut pattern = json!({ "name": "wave", "height": 12, "weight": 2 });
        pattern[key] = value;
        json!({ "pattern": pattern })
    };
    for (key, inside, outside, needle) in [
        ("height", json!(4), json!(3), "4 to 64"),
        ("height", json!(64), json!(65), "4 to 64"),
        ("weight", json!(1), json!(0), "1 to 12"),
        ("weight", json!(12), json!(13), "1 to 12"),
        ("name", json!("dots"), json!("url(x)"), "not a valid name"),
    ] {
        bounds(
            key,
            &separator(pattern(key, inside)),
            &separator(pattern(key, outside)),
            needle,
        );
    }
    let spacer = json!({ "kind": "spacer", "id": "s" });
    bounds(
        "only a divider has a pattern",
        &separator(pattern("height", json!(8))),
        &entry(spacer, pattern("height", json!(8))),
        "cannot be set",
    );
    let edges = |shape: &str| json!({ "edges": { "top": { "shape": shape, "turned": true }, "bottom": { "shape": "wave", "inverted": true, "in_front": true } } });
    let holder = |kind: &str| json!({ "kind": kind, "id": "b", "parts": [] });
    for kind in ["box", "group"] {
        let edged = |shape: &str| entry(holder(kind), edges(shape));
        bounds(
            "an edge",
            &edged("steps"),
            &edged("M0 0"),
            "not a valid name",
        );
    }
    bounds(
        "only boxes and groups have edges",
        &entry(holder("box"), edges("slope")),
        &separator(edges("slope")),
        "cannot be set",
    );
    let image = |small: &str| json!({ "kind": "image", "id": "i", "file": FILE, "alt": "A", "small": { "file": FILE, "on": small } });
    for wrong in ["wide", "Phone", "phone){}", ""] {
        bounds(
            "the screens of a second picture",
            &entry(image("phone"), json!({ "loads": "first" })),
            &entry(image(wrong), json!({ "loads": "late" })),
            "not a valid name",
        );
    }
    bounds(
        "only a picture is loaded first or late",
        &entry(image("tablet"), json!({ "loads": "late" })),
        &entry(holder("box"), json!({ "loads": "late" })),
        "cannot be set",
    );
    let soon = json!({ "loads": "soon" });
    assert!(!problems(&entry(image("phone"), soon)).is_empty());
    let flag = json!({ "edges": { "top": { "shape": "wave", "turned": false } } });
    assert!(!problems(&entry(holder("box"), flag)).is_empty());
    // A piece names its own areas.
    let areas = |count: usize| {
        let styles: Map<String, Value> =
            (0..count).map(|at| (format!("a{at}"), json!({}))).collect();
        entry(
            json!({ "kind": "piece", "id": "p", "plugin": "a", "name": "b", "settings": {} }),
            json!({ "styles": styles }),
        )
    };
    bounds("areas", &areas(20), &areas(21), "0 to 20");
}

/// `part` with `key` (a JSON pointer) set to each value.
fn at(what: &str, part: Value, pointer: &str, inside: Value, outside: Value, needle: &str) {
    let with = |value: Value| {
        let mut part = part.clone();
        let (parent, key) = pointer.rsplit_once('/').expect("a pointer");
        part.pointer_mut(parent).expect("there")[key] = value;
        document(part)
    };
    bounds(
        &format!("{what} {pointer}"),
        &with(inside),
        &with(outside),
        needle,
    );
}

#[test]
fn numbers_of_every_kind() {
    let part = |kind: &str| {
        common::every_kind()
            .into_iter()
            .find(|part| part["kind"] == kind)
            .expect("a kind")
    };
    let number = KindLimits::NUMBER;
    for (kind, pointer, min, max) in [
        ("video", "/start", 0, 59),
        ("video", "/end", 6, 86_400),
        ("shape_text", "/start", 0, 100_000),
        ("slides", "/plays_every", 2_000, 60_000),
        ("counter", "/from", -number, number),
        ("counter", "/to", -number, number),
        ("counter", "/decimals", 0, 3),
        ("counter", "/time", 0, 10_000),
        ("progress", "/value", 0, 100_000),
        ("rating", "/value", 0, 5_000),
        ("rating", "/of", 4_500, 10_000),
        ("chart", "/rows/0/value", 0, number),
        ("gallery", "/at_first", 1, 50),
        ("compare", "/start", 0, 100_000),
        ("map", "/zoom", 1, 20),
        ("map", "/places/0/latitude", -90_000_000, 90_000_000),
        ("map", "/places/0/longitude", -180_000_000, 180_000_000),
        ("listing", "/limit", 1, 50),
        ("listing", "/across", 1, 6),
        ("item", "/level", 1, 6),
        ("accordion", "/level", 1, 6),
        ("changing_text", "/level", 1, 6),
        ("heading", "/level", 0, 6),
    ] {
        at(
            kind,
            part(kind),
            pointer,
            json!(min),
            json!(min - 1),
            "part",
        );
        at(
            kind,
            part(kind),
            pointer,
            json!(max),
            json!(max + 1),
            "part 1",
        );
    }
    let mut rating = part("rating");
    rating["value"] = json!(0);
    at(
        "the least rating",
        rating,
        "/of",
        json!(1_000),
        json!(999),
        "1000 to 10000",
    );
    let mut video = part("video");
    video["start"] = json!(86_399);
    video["end"] = json!(86_400);
    valid(&document(video));
}

#[test]
fn titles_on_a_ring_and_films_in_a_corner() {
    let tabs = |count: usize, more: Value| {
        let items: Vec<Value> = (0..count)
            .map(|at| json!({ "id": format!("i{at}"), "title": "T", "parts": [] }))
            .collect();
        let mut part =
            json!({ "kind": "tabs", "id": "t", "label": "L", "ring": true, "items": items });
        part.as_object_mut()
            .expect("a part")
            .extend(more.as_object().expect("keys").clone());
        document(part)
    };
    valid(&tabs(8, json!({})));
    for bad in [
        tabs(9, json!({})),
        tabs(3, json!({ "at_side": true })),
        tabs(3, json!({ "folds_on": "phone" })),
    ] {
        assert_eq!(problems(&bad).len(), 1, "{bad}");
    }
    let film = |more: Value| {
        let mut part = json!({ "kind": "video", "id": "v", "source": { "file": FILE }, "title": "T", "corner": true });
        part.as_object_mut()
            .expect("a part")
            .extend(more.as_object().expect("keys").clone());
        document(part)
    };
    valid(&film(json!({})));
    for bad in [
        film(json!({ "opens_large": true })),
        film(json!({ "source": { "outside": "vimeo", "code": "1" } })),
    ] {
        assert_eq!(problems(&bad).len(), 1, "{bad}");
    }
}

#[test]
fn counts_and_lengths_of_every_kind() {
    let part = |kind: &str| {
        common::every_kind()
            .into_iter()
            .find(|part| part["kind"] == kind)
            .expect("a kind")
    };
    let many =
        |count: usize, make: &dyn Fn(usize) -> Value| Value::Array((0..count).map(make).collect());
    let item = |at: usize| json!({ "id": format!("i{at}"), "title": "T", "parts": [] });
    let picture = |at: usize| json!({ "id": format!("i{at}"), "file": FILE, "alt": "A" });
    let entry = |at: usize| json!({ "id": format!("i{at}"), "text": [] });
    let row = |_: usize| json!({ "label": "L", "value": 1 });
    let place = |_: usize| json!({ "name": "N", "latitude": 0, "longitude": 0 });
    let word = |at: usize| json!(format!("w{at}"));
    type Make<'a> = &'a dyn Fn(usize) -> Value;
    let lists: [(&str, &str, Make<'_>); 8] = [
        ("icon_list", "/items", &entry),
        ("tabs", "/items", &item),
        ("accordion", "/items", &item),
        ("slides", "/items", &item),
        ("gallery", "/items", &picture),
        ("chart", "/rows", &row),
        ("map", "/places", &place),
        ("changing_text", "/words", &word),
    ];
    for (kind, pointer, make) in lists {
        at(
            kind,
            part(kind),
            pointer,
            many(50, make),
            many(51, make),
            "1 to 50",
        );
        at(
            kind,
            part(kind),
            pointer,
            many(1, make),
            many(0, make),
            "1 to 50",
        );
    }
    at(
        "flip",
        part("flip"),
        "/items",
        many(2, &item),
        many(3, &item),
        "2 to 2",
    );
    at(
        "flip",
        part("flip"),
        "/items",
        many(2, &item),
        many(1, &item),
        "2 to 2",
    );
    at(
        "gallery",
        part("gallery"),
        "/items/0/groups",
        many(20, &word),
        many(21, &word),
        "0 to 20",
    );
    at(
        "countdown",
        part("countdown"),
        "/units",
        json!(["days"]),
        json!([]),
        "1 to 4",
    );
    let units = json!(["days", "hours", "minutes", "seconds"]);
    at(
        "countdown",
        part("countdown"),
        "/units",
        units,
        json!(["days", "days"]),
        "twice",
    );

    // Text that must be there: 1 to 512 characters.
    for (kind, pointer) in [
        ("button", "/text"),
        ("video", "/title"),
        ("audio", "/title"),
        ("shape_text", "/text"),
        ("tabs", "/label"),
        ("tabs", "/items/0/title"),
        ("accordion", "/items/0/title"),
        ("slides", "/label"),
        ("slides", "/items/0/title"),
        ("flip", "/items/1/title"),
        ("side_panel", "/button"),
        ("side_panel", "/label"),
        ("hint", "/text"),
        ("progress", "/label"),
        ("chart", "/title"),
        ("chart", "/rows/1/label"),
        ("gallery", "/items/1/alt"),
        ("gallery", "/items/0/groups/0"),
        ("compare", "/before/alt"),
        ("compare", "/after/label"),
        ("map", "/places/0/name"),
        ("changing_text", "/words/1"),
    ] {
        // `at` sets a key; an element of a list is set through its parent.
        let with = |text: String| {
            let mut part = part(kind);
            *part.pointer_mut(pointer).expect("there") = json!(text);
            document(part)
        };
        let needle = if pointer.ends_with("/alt") {
            "what the picture shows (at most 512"
        } else {
            "needs text of 1 to 512"
        };
        bounds(
            &format!("{kind} {pointer}"),
            &with("é".repeat(512)),
            &with("é".repeat(513)),
            needle,
        );
        bounds(
            &format!("{kind} {pointer}"),
            &with("x".to_owned()),
            &with(" ".to_owned()),
            needle,
        );
    }
    // Text that may be left out.
    for (kind, pointer) in [
        ("button", "/second_text"),
        ("separator", "/text"),
        ("code", "/file_name"),
        ("icon", "/alt"),
        ("notice", "/title"),
        ("counter", "/before"),
        ("counter", "/after"),
        ("counter", "/label"),
        ("rating", "/label"),
        ("map", "/places/0/text"),
        ("listing", "/empty"),
        ("search", "/label"),
        ("changing_text", "/before"),
        ("changing_text", "/after"),
    ] {
        at(
            kind,
            part(kind),
            pointer,
            json!("x".repeat(512)),
            json!("x".repeat(513)),
            "longer than 512",
        );
    }
    let code = |count: usize| json!("a".repeat(count));
    at(
        "video",
        part("video"),
        "/source/code",
        code(64),
        code(65),
        "not a valid name",
    );
    at(
        "video",
        part("video"),
        "/source/code",
        code(1),
        code(0),
        "not a valid name",
    );
    at(
        "icon",
        part("icon"),
        "/icon/name",
        code(64),
        code(65),
        "not a valid name",
    );
    at(
        "tabs",
        part("tabs"),
        "/folds_on",
        code(32),
        code(33),
        "not a valid name",
    );
    at(
        "menu",
        part("menu"),
        "/button_on",
        code(32),
        code(33),
        "not a valid name",
    );
    at(
        "tabs",
        part("tabs"),
        "/items/1/id",
        code(32),
        code(33),
        "has an id",
    );
    // `{"x":""}` is eight bytes.
    let text = |bytes: usize| json!({ "x": "a".repeat(bytes - 8) });
    let most = limit("piece_settings_bytes");
    at(
        "piece",
        part("piece"),
        "/settings",
        text(most),
        text(most + 1),
        "larger than 65536 bytes",
    );
}

#[test]
fn text_limits_hold_in_the_new_kinds() {
    let notice = |runs: Value| {
        document(json!({ "kind": "notice", "id": "n", "tone": "error", "text": runs }))
    };
    let runs = |count: usize| Value::Array(vec![json!({ "text": "x" }); count]);
    bounds(
        "runs",
        &notice(runs(Limits::RUNS)),
        &notice(runs(Limits::RUNS + 1)),
        "too many pieces",
    );
    let run = |count: usize| json!([{ "text": "x".repeat(count) }]);
    bounds(
        "a run",
        &notice(run(Limits::RUN_CHARS)),
        &notice(run(Limits::RUN_CHARS + 1)),
        "too long",
    );
    let link = |count: usize| {
        document(
            json!({ "kind": "button", "id": "b", "text": "T", "link": { "path": format!("/{}", "x".repeat(count - 1)) } }),
        )
    };
    bounds(
        "a link",
        &link(Limits::LINK_CHARS),
        &link(Limits::LINK_CHARS + 1),
        "not a valid address",
    );
    let phone = |digits: usize| {
        document(
            json!({ "kind": "button", "id": "b", "text": "T", "link": { "phone": "1".repeat(digits) } }),
        )
    };
    bounds("a number", &phone(20), &phone(21), "not a valid address");
    bounds("a number", &phone(3), &phone(2), "not a valid address");
}

#[test]
fn old_and_new_marks_and_links_follow_the_rules() {
    let runs = |run: Value| document(json!({ "kind": "paragraph", "id": "p", "text": [run] }));
    let designs = [
        runs(json!({ "text": "a", "marks": ["underline", "strike", "raised", "lowered"] })),
        runs(json!({ "text": "a", "link": "#opening" })),
        runs(json!({ "text": "a", "link": "tel:+33(1)23-45.67" })),
        runs(json!({ "text": "a", "colour": "accent_text" })),
    ];
    for value in &designs {
        valid(value);
        // The rules of a text format alone never allow them, and neither does a field without
        // a design, whatever the rules say.
        assert!(
            check(value, &designed(), &InlineRules::all()).is_err(),
            "{value}"
        );
        let ordinary = CompositionSettings::parse(&Value::Null).expect("defaults");
        assert!(
            check(value, &ordinary, DesignedRules::all()).is_err(),
            "{value}"
        );
    }
}

#[test]
fn words_take_the_colours_of_the_theme_and_no_other() {
    let runs = |colour: &Value| {
        document(
            json!({ "kind": "paragraph", "id": "p", "text": [{ "text": "a", "colour": colour }] }),
        )
    };
    let colours = &corlith_design::Table::core().colours;
    assert_eq!(colours.len(), 7);
    for colour in colours.keys() {
        valid(&runs(&json!(colour)));
    }
    for colour in [
        json!("red"),
        json!("#ff0000"),
        json!("accent;}"),
        json!({ "token": "accent" }),
        json!({ "hex": "#ff0000" }),
    ] {
        assert!(!problems(&runs(&colour)).is_empty(), "{colour}");
    }
    let rules = DesignedRules {
        colours: false,
        ..DesignedRules::all()
    };
    let found = check(&runs(&json!("accent")), &designed(), rules).expect_err("refused");
    assert!(found[0].contains("text colour"), "{found:?}");
}

#[test]
fn the_page_takes_what_the_table_says() {
    let page = |look: Value| json!({ "parts": [], "design": { "version": 1, "page": { "styles": { "base": look } } } });
    let areas = &corlith_design::Table::core().kinds["page"];
    assert_eq!(areas.keys().collect::<Vec<_>>(), ["self"]);
    bounds(
        "the page",
        &page(json!({ "layout": "column", "text_align": "centre", "order": 1 })),
        &page(json!({ "picture_fit": "cover" })),
        "cannot be set on this area",
    );
    // It is no kind of part.
    assert!(!problems(&document(json!({ "kind": "page", "id": "p" }))).is_empty());
}
