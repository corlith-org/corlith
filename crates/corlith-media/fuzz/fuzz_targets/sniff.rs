//! Type sniffing: never panics; a result of "plain text" never contains markup a browser
//! could render; a known type is always one of the supported types.
#![no_main]

use corlith_media::sniff::{SUPPORTED, Sniffed, sniff};
use libfuzzer_sys::fuzz_target;

const MARKUP: &[&[u8]] = &[
    b"<script",
    b"<html",
    b"<svg",
    b"<iframe",
    b"<?xml",
    b"javascript:",
];

fn contains_ignore_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

fuzz_target!(|data: &[u8]| {
    match sniff(data) {
        Sniffed::Known(file_type) => {
            assert!(SUPPORTED.iter().any(|t| t.mime == file_type.mime));
            if file_type.mime == "text/plain" {
                let head = &data[..data.len().min(corlith_media::sniff::SNIFF_BYTES)];
                for marker in MARKUP {
                    assert!(
                        !contains_ignore_case(head, marker),
                        "markup sniffed as text"
                    );
                }
            }
        }
        Sniffed::Dangerous(what) => assert!(!what.is_empty()),
        Sniffed::Unknown => {}
    }
});
