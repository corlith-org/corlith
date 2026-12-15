//! Every built-in format: never panics; a failure is an input error; rendered output is a
//! fixed point of the format (restoring it returns it unchanged), holds no script element,
//! event handler or script URL in any spelling a browser accepts, and its summary, plain
//! text and headings can be read without error.
#![no_main]

use std::sync::OnceLock;

use corlith_text::{CompiledFormat, FilterRegistry, TextFormat};
use libfuzzer_sys::fuzz_target;

fn formats() -> &'static [CompiledFormat] {
    static FORMATS: OnceLock<Vec<CompiledFormat>> = OnceLock::new();
    FORMATS.get_or_init(|| {
        TextFormat::built_in()
            .expect("built-in formats")
            .iter()
            .map(|format| format.compile(&FilterRegistry::new()).expect("compiles"))
            .collect()
    })
}

/// The attributes of each start tag in serialized output (the serializer always writes
/// values in double quotes, with `"` escaped), lower-cased.
fn attributes(html: &str) -> Vec<(String, String)> {
    let lower = html.to_ascii_lowercase();
    let mut found = Vec::new();
    for tag in lower.split('<').skip(1) {
        let mut rest = tag.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '/');
        loop {
            rest = rest.trim_start();
            if rest.is_empty() || rest.starts_with('>') {
                break;
            }
            let name_end = rest.find(['=', ' ', '>']).unwrap_or(rest.len());
            let name = rest[..name_end].to_owned();
            rest = &rest[name_end..];
            let mut value = String::new();
            if let Some(after) = rest.strip_prefix("=\"") {
                let close = after.find('"').unwrap_or(after.len());
                value = after[..close].to_owned();
                rest = after.get(close + 1..).unwrap_or_default();
            }
            found.push((name, value));
        }
    }
    found
}

/// A URL as a browser reads it: without whitespace and control characters.
fn squeezed(url: &str) -> String {
    url.chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect()
}

fuzz_target!(|data: &[u8]| {
    let input = String::from_utf8_lossy(data);
    for format in formats() {
        match format.render(&input) {
            Ok(html) => {
                assert_eq!(format.restore(html.as_str()).expect("restores"), html);
                let lower = html.as_str().to_ascii_lowercase();
                assert!(!lower.contains("<script"), "script element");
                assert!(
                    !lower.contains("<svg") && !lower.contains("<math"),
                    "foreign element"
                );
                assert!(
                    !lower.contains("<style") && !lower.contains("<iframe"),
                    "embed"
                );
                for (name, value) in attributes(html.as_str()) {
                    assert!(!name.starts_with("on"), "event handler {name}");
                    assert!(name != "style" && name != "name", "attribute {name}");
                    if matches!(name.as_str(), "href" | "src" | "cite" | "srcset") {
                        for url in value.split(',') {
                            let url = squeezed(url);
                            for bad in ["javascript:", "vbscript:", "data:"] {
                                assert!(!url.starts_with(bad), "script URL {value}");
                            }
                        }
                    }
                }
                let summary = format.summary(&html, 40).expect("summary");
                assert_eq!(format.restore(summary.as_str()).expect("restores"), summary);
                html.plain_text().expect("plain text");
                html.toc().expect("headings");
            }
            Err(error) => assert!(error.is_input_error(), "{error}"),
        }
    }
});
