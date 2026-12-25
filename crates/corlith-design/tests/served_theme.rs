//! The browser proofs draw with the bundled theme as a site serves it: the sample they read is
//! what the theme compiles to now.

use std::path::Path;

#[path = "../examples/served_theme.rs"]
mod example;

#[test]
fn the_sample_of_the_bundled_theme_is_current() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let served = example::served(&crate_dir.join("../../themes/harbour")).expect("compiles");
    let sample =
        std::fs::read_to_string(crate_dir.join("samples/themes/harbour.json")).expect("the sample");
    let sample: serde_json::Value = serde_json::from_str(&sample).expect("JSON");
    assert_eq!(
        sample, served,
        "write it again: cargo run -p corlith-design --example served_theme"
    );
}
