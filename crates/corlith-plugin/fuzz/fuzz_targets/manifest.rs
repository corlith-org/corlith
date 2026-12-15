//! `plugin.toml` parsing: never panics; anything accepted round-trips through TOML.
#![no_main]

use corlith_plugin::Manifest;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(manifest) = Manifest::parse(data) {
        let text = toml::to_string(&manifest).expect("an accepted manifest serializes");
        let again = Manifest::parse(text.as_bytes()).expect("a serialized manifest parses");
        assert_eq!(again, manifest);
    }
});
