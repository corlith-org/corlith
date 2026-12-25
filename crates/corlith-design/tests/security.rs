//! The threats to stylesheets of docs/design/page-designer.md, section 9. Each test fails
//! without the guard it is about.

use corlith_design::{
    Device, Fault, Table, compile, compile_page, compile_shared, count_values, permissions,
    source_key,
};
use corlith_theme::css::check_design;
use serde_json::{Map, Value, json};

#[path = "common/random.rs"]
mod random;

/// Texts that would end a value, a declaration, a rule or a style element, load something, or be
/// taken for part of the compiler's own templates. None is a name the table could know.
const HOSTILE: [&str; 24] = [
    "red;}body{display:none",
    "x)",
    "x);background:url(https://example.org/a",
    "url(https://example.org/a)",
    "url(\"//example.org\")",
    "@import 'https://example.org/a.css';",
    "expression(alert(1))",
    "/*",
    "*/",
    "\"",
    "'",
    "\\",
    "\\72 ed",
    "</style><script>alert(1)</script>",
    "<!--",
    "&",
    "{}",
    "{0}",
    "{colour}",
    "a b",
    "a\n",
    "\u{0}",
    "Brand",
    "\u{e9}\u{1f600}",
];

fn samples(text: &str) -> Vec<Value> {
    serde_json::from_str(text).expect("JSON")
}

fn check(sheet: &str) -> Result<(), String> {
    check_design(sheet).map_err(|problems| format!("{problems:?}"))
}

/// Every copy of `value` with one of its values, or one of its keys, replaced by `hostile`, or
/// with `hostile` added as a key.
fn spoiled(value: &Value, hostile: &str) -> Vec<Value> {
    let mut out = vec![json!(hostile)];
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                for inner in spoiled(inner, hostile) {
                    let mut copy = map.clone();
                    copy.insert(key.clone(), inner);
                    out.push(Value::Object(copy));
                }
                let mut renamed: Map<String, Value> = map.clone();
                renamed.remove(key);
                renamed.insert(hostile.to_owned(), inner.clone());
                out.push(Value::Object(renamed));
            }
            let mut more = map.clone();
            more.insert(hostile.to_owned(), json!(1));
            out.push(Value::Object(more));
        }
        Value::Array(items) => {
            for (at, inner) in items.iter().enumerate() {
                for inner in spoiled(inner, hostile) {
                    let mut copy = items.clone();
                    copy[at] = inner;
                    out.push(Value::Array(copy));
                }
            }
        }
        _ => {}
    }
    out
}

#[test]
fn style_values_cannot_leave_their_declaration() {
    let table = Table::core();
    let mut tried = 0;
    for case in samples(include_str!("../samples/properties.json")) {
        let property = table
            .property(case["property"].as_str().expect("a name"))
            .expect("in the table");
        for hostile in HOSTILE {
            for value in spoiled(&case["value"], hostile) {
                tried += 1;
                // Refused, never escaped into the output.
                let made = table.declaration(property, &value);
                assert!(made.is_err(), "{}: {value} made {made:?}", property.name);
            }
        }
    }
    assert!(tried > 10_000, "{tried}");
}

#[test]
fn nothing_typed_anywhere_in_a_design_reaches_its_sheet() {
    let table = Table::core();
    let mut compiled = 0;
    for case in samples(include_str!("../samples/designs.json")) {
        for hostile in HOSTILE {
            for design in spoiled(&case["design"], hostile) {
                // Names, labels and ids are not styles: they are allowed here and never written.
                if let Ok(made) = compile(table, &design, &table.devices) {
                    compiled += 1;
                    assert_eq!(check(&made.css), Ok(()), "{design}");
                    for name in made.classes.values().flat_map(|a| a.values()).flatten() {
                        assert!(
                            name.bytes()
                                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-')),
                            "{name}: {design}"
                        );
                    }
                }
            }
        }
    }
    assert!(compiled > 100, "{compiled}");
    for case in samples(include_str!("../samples/shared.json")) {
        for hostile in HOSTILE {
            for shared in spoiled(&case["shared"], hostile) {
                if let Ok(css) = compile_shared(table, &shared, &table.devices) {
                    assert_eq!(check(&css), Ok(()), "{shared}");
                }
            }
        }
    }
}

#[test]
fn compiled_sheets_contain_no_address() {
    let seed = random::seed();
    let mut compiled = 0;
    for case in random::Maker::new(seed).cases(2_000) {
        let devices: Vec<Device> =
            serde_json::from_value(case["devices"].clone()).expect("devices");
        if let Ok(made) = compile(Table::core(), &case["design"], &devices) {
            compiled += 1;
            let css = made.css.to_ascii_lowercase();
            // With their punctuation: a class name may spell `url`.
            for address in [
                "url(",
                "@import",
                "//",
                "src(",
                "image(",
                "image-set(",
                ":/",
                "\\",
            ] {
                assert!(!css.contains(address), "seed {seed}: {address}: {case}");
            }
            assert_eq!(check(&made.css), Ok(()), "seed {seed}: {case}");
        }
    }
    assert!(compiled > 1_000, "seed {seed}: {compiled}");
}

/// The core's table with a fault in it: `text_align` written as `css`.
fn faulty(css: &str) -> Table {
    let mut table: Value = serde_json::from_str(include_str!("../properties.json")).expect("JSON");
    for property in table["properties"].as_array_mut().expect("rows") {
        if property["name"] == "text_align" {
            property["css"] = json!(css);
        }
    }
    Table::parse(&table.to_string()).expect("a table")
}

#[test]
fn a_sheet_that_does_not_pass_its_check_is_not_returned() {
    let design =
        json!({ "parts": { "a": { "styles": { "self": { "base": { "text_align": "end" } } } } } });
    for css in [
        "background:url(https://example.org/{})",
        "text-align:{}}body{display:none",
        "content:{}",
        "text-align:{}!important",
        "text-align:{}/**/",
    ] {
        let table = faulty(css);
        assert!(compile(&table, &design, &table.devices).is_ok(), "{css}");
        let made = compile_page(&table, &design, &table.devices, &check);
        assert!(matches!(made, Err(Fault::Unsafe(_))), "{css}: {made:?}");
    }
    let table = faulty("text-align:{}");
    let made = compile_page(&table, &design, &table.devices, &check).expect("compiles");
    assert_eq!(Ok(made), compile(&table, &design, &table.devices));
}

#[test]
fn overlay_needs_permission() {
    let table = Table::core();
    let overlay = vec!["design.overlay".to_owned()];
    for (look, needed) in [
        (json!({ "position": "fixed" }), true),
        (json!({ "position": "sticky" }), true),
        (json!({ "stack": 0 }), true),
        (json!({ "position": "absolute" }), false),
        (json!({ "order": 1 }), false),
    ] {
        let expected = if needed { overlay.clone() } else { Vec::new() };
        for styles in [
            json!({ "base": look }),
            json!({ "at": { "phone": look } }),
            // A device the site does not have now may come back.
            json!({ "at": { "gone": look } }),
            json!({ "hover": look }),
            json!({ "hover": { "at": { "phone": look } } }),
        ] {
            for design in [
                json!({ "page": { "styles": styles } }),
                json!({ "parts": { "a": { "styles": { "self": styles } } } }),
                json!({ "parts": { "a": {}, "b": { "styles": { "title": styles } } } }),
            ] {
                assert_eq!(permissions(table, &design), expected, "{design}");
            }
        }
    }
    let stack = table.property("stack").expect("in the table");
    assert!(table.declaration(stack, &json!(50)).is_ok());
    assert!(table.declaration(stack, &json!(51)).is_err());
}

/// `count` values in one area, spread over looks as a design may.
fn styles(count: usize) -> Value {
    let table = Table::core();
    let names: Vec<&str> = ["order", "grow", "shrink", "column_span", "row_span"].to_vec();
    let mut left = count;
    let mut look = || {
        let take = left.min(names.len());
        left -= take;
        let look: Map<String, Value> = names[..take]
            .iter()
            .map(|name| ((*name).to_owned(), json!(1)))
            .collect();
        look
    };
    let base = look();
    let at: Map<String, Value> = (0..table.limits["declarations_part"])
        .map(|index| (format!("d{index}"), Value::Object(look())))
        .collect();
    json!({ "base": base, "at": at })
}

fn over(design: &Value, devices: &[Device]) -> Option<&'static str> {
    match compile_page(Table::core(), design, devices, &check) {
        Ok(_) => None,
        Err(Fault::TooMuch { limit, .. }) => Some(limit),
        Err(other) => panic!("{other}"),
    }
}

#[test]
fn a_page_over_a_limit_is_refused_and_one_at_it_is_not() {
    let table = Table::core();
    let most = |name: &str| table.limits[name] as usize;
    let part = |count: usize| json!({ "styles": { "self": styles(count) } });
    let page = |parts: usize, values: usize| {
        let parts: Map<String, Value> = (0..parts)
            .map(|index| (format!("p{index}"), part(values)))
            .collect();
        json!({ "parts": parts })
    };

    assert_eq!(count_values(&styles(17)), 17);
    assert_eq!(over(&page(most("parts"), 1), &[]), None);
    assert_eq!(over(&page(most("parts") + 1, 1), &[]), Some("parts"));

    let values = most("declarations_part");
    assert_eq!(over(&page(1, values), &[]), None);
    assert_eq!(over(&page(1, values + 1), &[]), Some("declarations_part"));
    // Counted over all areas of a part, and for the page's own look.
    let half = styles(values / 2);
    let two = json!({ "parts": { "a": { "styles": { "self": half, "title": half } } } });
    assert_eq!(over(&two, &[]), None);
    let two = json!({ "parts": { "a": { "styles": { "self": half, "title": styles(values / 2 + 1) } } } });
    assert_eq!(over(&two, &[]), Some("declarations_part"));
    let own = json!({ "page": { "styles": styles(values + 1) } });
    assert_eq!(over(&own, &[]), Some("declarations_part"));

    let parts = most("declarations_page") / values;
    assert_eq!(over(&page(parts, values), &[]), None);
    let mut more = page(parts, values);
    more["page"] = json!({ "styles": styles(1) });
    assert_eq!(over(&more, &[]), Some("declarations_page"));

    let devices = |count: usize| -> Vec<Device> {
        (0..count)
            .map(|index| Device {
                name: format!("d{index}"),
                max: Some(100 * (index as u32 + 1)),
                min: None,
            })
            .collect()
    };
    let design = page(1, 1);
    assert_eq!(over(&design, &devices(most("devices"))), None);
    assert_eq!(
        over(&design, &devices(most("devices") + 1)),
        Some("devices")
    );
}

#[test]
fn a_sheet_over_its_limit_is_refused_and_one_at_it_is_not() {
    // Each part one rule of 30 bytes and up, by the length of the number in it.
    let mut parts = Map::new();
    for index in 0..1_000 {
        let shadow = json!([{ "drawn": {
            "x": { "length": index, "unit": "px" }, "y": { "length": 0, "unit": "px" },
            "blur": { "length": 0, "unit": "px" }, "colour": { "hex": "#112233" }
        } }]);
        parts.insert(
            format!("p{index}"),
            json!({ "styles": { "self": { "base": { "shadow": shadow, "text_shadow": [
                { "x": { "length": 0, "unit": "px" }, "y": { "length": 0, "unit": "px" },
                  "blur": { "length": 0, "unit": "px" }, "colour": { "token": "text", "opacity": 500 } }
            ] } } } }),
        );
    }
    let design = json!({ "parts": parts });
    let mut table = Table::core().clone();
    let size = compile(&table, &design, &[]).expect("compiles").css.len();
    let size = u32::try_from(size).expect("a size");
    assert!(size < table.limits["sheet_bytes"]);
    table.limits.insert("sheet_bytes".to_owned(), size);
    assert!(compile_page(&table, &design, &[], &check).is_ok());
    table.limits.insert("sheet_bytes".to_owned(), size - 1);
    assert!(matches!(
        compile_page(&table, &design, &[], &check),
        Err(Fault::TooMuch {
            limit: "sheet_bytes",
            ..
        })
    ));
    // A table without its limits allows nothing.
    table.limits.clear();
    assert!(compile_page(&table, &design, &[], &check).is_err());
}

#[test]
fn a_source_key_differs_for_whatever_changes_the_sheet() {
    let table = Table::core();
    let design = json!({ "parts": { "a": { "styles": { "self": { "base": { "order": 1 } } } } } });
    let other = json!({ "parts": { "a": { "styles": { "self": { "base": { "order": 2 } } } } } });
    let device = |name: &str, min, max| Device {
        name: name.to_owned(),
        max,
        min,
    };
    let phone = [device("phone", None, Some(700))];
    let keys = [
        source_key(table, &design, &table.devices),
        source_key(table, &other, &table.devices),
        source_key(table, &design, &[]),
        source_key(table, &design, &phone),
        source_key(table, &design, &[device("phone", Some(700), None)]),
        source_key(table, &design, &[device("phone", None, None)]),
        source_key(table, &design, &[device("phone", None, Some(701))]),
        source_key(table, &design, &[device("phon", None, Some(700))]),
        source_key(&faulty("text-align:{}"), &design, &phone),
    ];
    for (at, key) in keys.iter().enumerate() {
        assert_eq!(key.len(), 64);
        assert!(!keys[..at].contains(key), "{at}");
    }
    assert_eq!(keys[3], source_key(table, &design, &phone));
}
