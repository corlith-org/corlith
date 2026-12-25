//! The golden cases (`samples/`), which the canvas's compiler passes too
//! (`frontend/src/design/compile/compile.test.ts`). The expected CSS is written by hand: a
//! change of the output changes it here, where a person reads it.

use std::path::Path;

use corlith_design::{Device, Table, compile, compile_shared};
use serde_json::{Value, json};

fn read(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("samples")
        .join(name);
    let text = std::fs::read_to_string(&path).expect("a sample file");
    serde_json::from_str(&text).expect("JSON")
}

fn list(value: &Value) -> &Vec<Value> {
    value.as_array().expect("a list")
}

fn devices(case: &Value) -> Vec<Device> {
    case.get("devices").map_or_else(
        || Table::core().devices.clone(),
        |devices| serde_json::from_value(devices.clone()).expect("devices"),
    )
}

/// `css` as one text (samples break it into lines to be readable).
fn joined(css: &Value) -> String {
    list(css)
        .iter()
        .map(|l| l.as_str().expect("text"))
        .collect()
}

#[test]
fn every_property_compiles_as_written_in_the_samples() {
    let table = Table::core();
    let cases = read("properties.json");
    for case in list(&cases) {
        let name = case["property"].as_str().expect("a name");
        let property = table.property(name).expect("in the table");
        assert_eq!(
            table.declaration(property, &case["value"]).as_deref(),
            Ok(case["css"].as_str().expect("css")),
            "{case}"
        );
    }
    for property in &table.properties {
        assert!(
            list(&cases)
                .iter()
                .any(|c| c["property"] == property.name.as_str()),
            "{} has a sample",
            property.name
        );
    }
}

#[test]
fn values_the_table_does_not_allow_are_refused() {
    let table = Table::core();
    for case in list(&read("refused.json")) {
        let property = table
            .property(case["property"].as_str().expect("a name"))
            .expect("in the table");
        assert!(
            table.declaration(property, &case["value"]).is_err(),
            "{case}"
        );
    }
}

#[test]
fn whole_designs_compile_as_written_in_the_samples() {
    for case in list(&read("designs.json")) {
        let about = &case["about"];
        let compiled = compile(Table::core(), &case["design"], &devices(case));
        if case["refused"] == true {
            assert!(compiled.is_err(), "{about}");
            continue;
        }
        let compiled = compiled.expect("compiles");
        assert_eq!(compiled.css, joined(&case["css"]), "{about}");
        assert_eq!(json!(compiled.classes), case["classes"], "{about}");
        assert_eq!(json!(compiled.page), case["page"], "{about}");
        assert_eq!(compiled.fingerprint, case["fingerprint"], "{about}");
    }
}

#[test]
fn shared_styles_compile_as_written_in_the_samples() {
    for case in list(&read("shared.json")) {
        assert_eq!(
            compile_shared(Table::core(), &case["shared"], &devices(case)),
            Ok(joined(&case["css"])),
            "{}",
            case["about"]
        );
    }
}
