//! Any JSON as a design, and as a site's shared styles: compiling never panics, and whatever
//! compiles within the limits passes the check a sheet has before it is served. `samples/`
//! makes a good first corpus: see `docs/design/page-designer.md`, section 9.
//!
//! ```text
//! cd crates/corlith-design/fuzz
//! cargo +nightly fuzz run design_document -- -max_total_time=300 -max_len=65536
//! ```
#![no_main]

use corlith_design::{Fault, Table, compile_page, compile_shared, permissions, source_key};
use corlith_theme::css::check_design;
use libfuzzer_sys::fuzz_target;
use serde_json::Value;

fn check(sheet: &str) -> Result<(), String> {
    check_design(sheet).map_err(|problems| format!("{problems:?}"))
}

fuzz_target!(|data: &[u8]| {
    let Ok(value) = serde_json::from_slice::<Value>(data) else {
        return;
    };
    let table = Table::core();
    match compile_page(table, &value, &table.devices, &check) {
        Err(Fault::Unsafe(problem)) => panic!("{problem}: {value}"),
        Err(_) => {}
        Ok(made) => {
            for class in made
                .classes
                .values()
                .flat_map(|areas| areas.values())
                .flatten()
            {
                assert!(
                    class
                        .bytes()
                        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-')),
                    "{class}"
                );
            }
        }
    }
    permissions(table, &value);
    source_key(table, &value, &table.devices);
    if let Ok(sheet) = compile_shared(table, &value, &table.devices) {
        // The site's sheet has no limit of its own here; its caller sets one.
        if sheet.len() <= table.limits["sheet_bytes"] as usize {
            assert_eq!(check(&sheet), Ok(()), "{value}");
        }
    }
});
