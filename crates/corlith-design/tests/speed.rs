//! The largest pages allowed, timed: 1,000 parts, no two alike, compiled, held to the limits and
//! checked. A release build must do it in under 50 ms (docs/design/page-designer.md, WP2):
//!
//! ```text
//! cargo test --release -p corlith-design --test speed -- --nocapture
//! ```

use std::time::{Duration, Instant};

use corlith_design::{Table, compile, compile_page, count_values, source_key};
use serde_json::{Value, json};

const TARGET: Duration = Duration::from_millis(50);

/// A thousand parts with `looks` looks between them. The sheet's limit of 256 KiB is reached long
/// before that of 20,000 values when no two parts are alike, so a page of the most values has
/// parts that share a look, as real pages do.
fn page(rich: bool, looks: i64) -> Value {
    let parts: serde_json::Map<String, Value> = (0..1_000)
        .map(|index: i64| {
            let unlike = json!([{ "length": 1_000 + index % looks, "unit": "px" }]);
            let mut styles = json!({
                "base": {
                    "layout": "column",
                    "padding": unlike,
                    "background": [{ "colour": { "token": "surface" } }],
                    "radius": [{ "size": "m" }]
                },
                "at": { "phone": { "padding": [{ "size": "m" }] } }
            });
            if rich {
                // Twenty values, as many as a page of a thousand parts may have on each.
                let more = json!({
                    "gap": [{ "size": "l" }],
                    "margin": [{ "length": index % looks, "unit": "px" }],
                    "width": { "length": 50_000, "unit": "%" },
                    "overflow": "hidden",
                    "border_style": "solid",
                    "border_colour": { "hex": "#112233" },
                    "text_align": "centre",
                    "text_colour": { "token": "text", "opacity": 800 },
                    "font_weight": 600,
                    "line_height": 1_500,
                    "order": 2,
                    "align": "centre"
                });
                for (name, value) in more.as_object().expect("a map") {
                    styles["base"][name] = value.clone();
                }
                styles["hover"] = json!({ "shadow": [{ "size": "m" }], "opacity": 900 });
                styles["at"]["tablet"] = json!({ "gap": [{ "size": "s" }] });
            }
            (format!("p{index}"), json!({ "styles": { "self": styles } }))
        })
        .collect();
    json!({ "version": 1, "parts": parts })
}

fn check(sheet: &str) -> Result<(), String> {
    corlith_theme::css::check_design(sheet).map_err(|problems| format!("{problems:?}"))
}

fn best(mut work: impl FnMut()) -> Duration {
    (0..10)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed()
        })
        .min()
        .expect("ten runs")
}

#[test]
fn a_thousand_parts_compile_in_time() {
    let table = Table::core();
    for (about, rich, looks) in [
        ("5 values a part, no two alike", false, 1_000),
        ("20 values a part", true, 300),
    ] {
        let design = page(rich, looks);
        let values = count_values(&design["parts"]["p1"]["styles"]["self"]);
        assert_eq!(values, if rich { 20 } else { 5 });
        let made = compile_page(table, &design, &table.devices, &check).expect("within the limits");
        assert_eq!(made.classes.len(), 1_000);
        let whole = best(|| {
            compile_page(table, &design, &table.devices, &check).expect("compiles");
        });
        let alone = best(|| {
            compile(table, &design, &table.devices).expect("compiles");
        });
        let key = best(|| {
            source_key(table, &design, &table.devices);
        });
        println!(
            "1,000 parts, {about}: {whole:?} ({alone:?} to compile), {} KiB; its key {key:?}",
            made.css.len() / 1024
        );
        assert!(
            cfg!(debug_assertions) || whole < TARGET,
            "{about}: {whole:?}"
        );
    }
}
