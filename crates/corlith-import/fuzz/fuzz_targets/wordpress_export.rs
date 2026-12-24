//! The bytes of an export file, read within small limits, and every body in it converted.
#![no_main]

#[path = "../invariants.rs"]
mod invariants;

use std::ops::ControlFlow;

use corlith_composition::CompositionSettings;
use corlith_composition::check::InlineRules;
use corlith_import::{
    Body, FoundFile, ImageRef, Item, Limits, Shape, Site, Source, WordPressExport, foreign_key,
    plain_line,
};
use libfuzzer_sys::fuzz_target;

struct Old;

impl Site for Old {
    fn host(&self) -> &str {
        "old.example"
    }
    fn brought(&self, file: &ImageRef) -> Option<FoundFile> {
        file.address.ends_with("/cat.jpg").then(FoundFile::default)
    }
    fn is_file(&self, address: &str) -> bool {
        address.contains("/uploads/")
    }
}

fn shown(text: &str) {
    let line = plain_line(text, 80);
    assert!(line.chars().count() <= 80 && !line.contains(char::is_control));
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        items: 200,
        per_item: 50,
        ..Limits::DEFAULT
    };
    let mut seen = 0_usize;
    let mut input = data;
    let _ = WordPressExport.read(&mut input, &limits, &mut |item| {
        assert_eq!(seen == 0, matches!(item, Item::Site(_)));
        seen += 1;
        if let Item::Entry(entry) = item {
            assert!(foreign_key(&entry.id).bytes().all(|b| b.is_ascii_graphic()));
            shown(&entry.title);
            if let Ok(body) = Body::read(&entry.body) {
                let shape = Shape {
                    settings: CompositionSettings::parse(&serde_json::Value::Null)
                        .expect("the defaults"),
                    rules: InlineRules::all(),
                };
                let made = body.parts(&Old, &shape).value;
                invariants::parts(&serde_json::to_value(made).expect("json"));
                invariants::markup(&body.markup(&Old).value);
                invariants::text(&entry.body, &body.text());
            }
        }
        ControlFlow::Continue(())
    });
});
