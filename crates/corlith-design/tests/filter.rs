//! What the compiler writes passes the check every sheet has before it is served
//! (`corlith_theme::css::check_design`; docs/design/page-designer.md, section 4.4), and the
//! check allows no more than the compiler writes.

use std::collections::BTreeSet;

use corlith_design::{Table, compile, compile_shared};
use corlith_theme::css::{self, check_design};
use serde_json::Value;

const TABLE: &str = include_str!("../properties.json");

fn samples(text: &str) -> Vec<Value> {
    serde_json::from_str(text).expect("JSON")
}

#[test]
fn every_property_passes_the_check_and_its_focus_flag_is_the_checks_own() {
    let table = Table::core();
    for case in samples(include_str!("../samples/properties.json")) {
        let property = table
            .property(case["property"].as_str().expect("a name"))
            .expect("in the table");
        let css = case["css"].as_str().expect("css");
        assert_eq!(check_design(&format!(".d-abcdefg234{{{css}}}")), Ok(()));
        if property.states {
            // What the check refuses in a rule about keyboard focus could hide the focus ring:
            // the table must say so, or a look on hover would make a sheet that is never served.
            let focus = check_design(&format!(".d-abcdefg234:focus-visible{{{css}}}"));
            assert_eq!(focus.is_ok(), property.focus, "{css}: {focus:?}");
        }
    }
}

#[test]
fn whole_designs_and_shared_styles_pass_the_check() {
    let table = Table::core();
    for case in samples(include_str!("../samples/designs.json")) {
        if let Ok(compiled) = compile(table, &case["design"], &table.devices) {
            assert_eq!(check_design(&compiled.css), Ok(()), "{case}");
        }
    }
    for case in samples(include_str!("../samples/shared.json")) {
        let css = compile_shared(table, &case["shared"], &table.devices).expect("compiles");
        assert_eq!(check_design(&css), Ok(()), "{case}");
    }
}

/// Every text of the table's types and properties that is written to a sheet.
fn templates(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                match (key.as_str(), value) {
                    ("css" | "default", Value::String(css)) => out.push(css.clone()),
                    ("css" | "choices", Value::Object(by_name)) => {
                        out.extend(
                            by_name
                                .values()
                                .filter_map(Value::as_str)
                                .map(str::to_owned),
                        );
                    }
                    _ => templates(value, out),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| templates(item, out)),
        _ => {}
    }
}

#[test]
fn the_check_allows_the_properties_and_functions_of_the_table_and_no_others() {
    let table: Value = serde_json::from_str(TABLE).expect("JSON");
    let mut texts = Vec::new();
    templates(&table["types"], &mut texts);
    templates(&table["properties"], &mut texts);

    let name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    let mut functions: BTreeSet<&str> = texts
        .iter()
        .flat_map(|text| {
            text.match_indices('(').map(|(end, _)| {
                let start = text[..end].rfind(|c| !name(c)).map_or(0, |at| at + 1);
                &text[start..end]
            })
        })
        .collect();
    // Written by the compiler itself: named values, opacity, and three lengths in one.
    functions.extend(["var", "color-mix", "clamp"]);
    assert_eq!(
        functions,
        css::DESIGN_FUNCTIONS.iter().copied().collect(),
        "functions"
    );

    let mut properties: BTreeSet<&str> = texts
        .iter()
        .flat_map(|text| text.split(';'))
        .filter_map(|declaration| declaration.split_once(':'))
        .map(|(property, _)| property)
        .collect();
    properties.insert("display"); // `hide_on`, too.
    assert_eq!(
        properties,
        css::DESIGN_PROPERTIES.iter().copied().collect(),
        "properties"
    );
}

#[test]
fn the_limits_of_the_table_are_those_of_the_check() {
    let table: Value = serde_json::from_str(TABLE).expect("JSON");
    assert_eq!(table["limits"]["sheet_bytes"], css::MAX_STYLESHEET_BYTES);
    let stack = table["properties"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|property| property["name"] == "stack")
        .expect("a row");
    assert_eq!(stack["value"]["max"], css::DESIGN_MAX_STACK);
    assert_eq!(stack["value"]["min"], 0);
}
