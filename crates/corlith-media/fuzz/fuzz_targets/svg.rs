//! The SVG check: never panics, and an accepted document re-read by an independent,
//! namespace-unaware reader holds only allow-listed element names, no document type, no
//! processing instruction and no CDATA, and no attribute whose name starts with `on`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use quick_xml::Reader;
use quick_xml::events::Event;

const ELEMENTS: &[&[u8]] = &[
    b"svg",
    b"g",
    b"defs",
    b"symbol",
    b"use",
    b"title",
    b"desc",
    b"path",
    b"rect",
    b"circle",
    b"ellipse",
    b"line",
    b"polyline",
    b"polygon",
    b"text",
    b"tspan",
    b"textPath",
    b"linearGradient",
    b"radialGradient",
    b"stop",
    b"pattern",
    b"clipPath",
    b"mask",
    b"marker",
];

fuzz_target!(|data: &[u8]| {
    if corlith_media::svg::problem(data).is_some() {
        return;
    }
    let text = std::str::from_utf8(data).expect("accepted documents are UTF-8");
    let mut reader = Reader::from_str(text);
    loop {
        match reader
            .read_event()
            .expect("accepted documents are well-formed")
        {
            Event::Start(element) | Event::Empty(element) => {
                let local = element.local_name();
                assert!(ELEMENTS.contains(&local.as_ref()), "element not allowed");
                for attribute in element.attributes() {
                    let attribute = attribute.expect("well-formed attributes");
                    let name = attribute.key.local_name();
                    assert!(
                        !name.as_ref().to_ascii_lowercase().starts_with(b"on"),
                        "event attribute accepted"
                    );
                }
            }
            Event::DocType(_) | Event::PI(_) | Event::CData(_) => {
                panic!("a document type, instruction or CDATA was accepted")
            }
            Event::Eof => break,
            _ => {}
        }
    }
});
