//! Stored values: old ones keep their bytes, and the documents of each version open for ever.

mod common;

use std::path::Path;

use common::{FILE, ITEM, designed, documents, every_kind, valid};
use corlith_composition::{Composition, CompositionField, CompositionPresenter, Design, versions};
use corlith_core::Identifier;
use corlith_display::registry::{Presented, Presenter};
use corlith_entity::{FieldDefinition, FieldType};
use proptest::prelude::*;
use serde_json::{Value, json};
use uuid::Uuid;

/// As Corlith wrote it before designs existed: the text itself, in the order of its keys.
const OLD: &str = r#"{"parts":[{"kind":"heading","id":"h","level":2,"text":[{"text":"Title"}]},{"kind":"paragraph","id":"p","text":[{"text":"Hello "},{"text":"world","marks":["strong","emphasis","code"],"link":"/about"}]},{"kind":"list","id":"l","ordered":false,"items":[[{"text":"one"}],[]]},{"kind":"quote","id":"q","text":[],"citation":"Someone"},{"kind":"code","id":"c","text":"a","language":"rust"},{"kind":"separator","id":"s"},{"kind":"image","id":"i","file":"0190a000-0000-7000-8000-000000000001","alt":"A","caption":[{"text":"b"}]},{"kind":"image","id":"i2","file":"0190a000-0000-7000-8000-000000000001","alt":"A"},{"kind":"file","id":"f","file":"0190a000-0000-7000-8000-000000000001","description":"d"},{"kind":"embed","id":"e","entity_type":"content","item":"0190a000-0000-7000-8000-000000000002"},{"kind":"table","id":"t","header":true,"rows":[[[{"text":"a"}]]]},{"kind":"columns","id":"co","columns":[{"parts":[{"kind":"group","id":"g","label":"L","parts":[]}]},{"parts":[]}]}]}"#;

#[test]
fn old_values_keep_their_exact_bytes() {
    let read: Composition = serde_json::from_str(OLD).expect("parses");
    assert_eq!(serde_json::to_string(&read).expect("json"), OLD);
    let value: Value = serde_json::from_str(OLD).expect("json");
    let read = Composition::from_value(&value).expect("parses");
    assert!(read.design.is_none());
    assert_eq!(serde_json::to_string(&read).expect("json"), OLD);
    assert_eq!(
        CompositionField.normalize(value.clone(), &Value::Null),
        value
    );
    assert!(
        CompositionField
            .validate_value(&value, &Value::Null)
            .is_empty()
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn what_is_read_is_written_again_exactly(stored in documents(true)) {
        let read = valid(&stored);
        prop_assert_eq!(&serde_json::to_value(&read).expect("json"), &stored);
        prop_assert_eq!(CompositionField.normalize(stored.clone(), &json!({ "design": true })), stored);
    }
}

#[test]
fn the_documents_of_every_version_open() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
    for version in 1..=versions::CURRENT {
        let folder = samples.join(format!("design-v{version}"));
        let mut count = 0;
        for file in std::fs::read_dir(&folder).expect("a folder for each version") {
            let path = file.expect("a file").path();
            let text = std::fs::read_to_string(&path).expect("readable");
            let value: Value = serde_json::from_str(&text).expect("json");
            assert_eq!(value["design"]["version"], version, "{}", path.display());
            let opened = Composition::from_value(&value)
                .unwrap_or_else(|| panic!("{} does not open", path.display()));
            valid(&serde_json::to_value(&opened).expect("json"));
            if let Some(Design::Own(own)) = &opened.design {
                assert_eq!(own.version, versions::CURRENT);
                let table = corlith_design::Table::core();
                let design = serde_json::to_value(own).expect("json");
                corlith_design::compile(table, &design, &table.devices).expect("compiles");
            }
            count += 1;
        }
        assert!(count > 0, "{}", folder.display());
    }
}

#[test]
fn the_sample_of_every_kind_is_the_one_the_tests_use() {
    let text = include_str!("../samples/design-v1/every-kind.json");
    let sample: Value = serde_json::from_str(text).expect("json");
    assert_eq!(sample["parts"], Value::Array(every_kind()));
}

#[test]
fn files_and_items_are_found_everywhere() {
    let background = |file: &Value| json!({ "background": [{ "picture": { "file": file } }] });
    let ids: Vec<Value> = (0..5).map(|_| json!(Uuid::now_v7())).collect();
    let value = json!({
        "parts": [{ "kind": "box", "id": "b", "parts": [], "link": { "file": FILE } }],
        "design": { "version": 1, "off": true,
            "page": { "styles": { "base": background(&ids[0]) } },
            "parts": { "b": { "styles": { "self": {
                "base": background(&ids[1]), "at": { "phone": background(&ids[2]) },
                "hover": { "background": background(&ids[3])["background"], "at": { "phone": background(&ids[4]) } } } } } } }
    });
    let files = valid(&value).files();
    assert_eq!(files[0], (Uuid::parse_str(FILE).expect("id"), false));
    let pictures: Vec<Value> = files[1..]
        .iter()
        .map(|(file, image)| {
            assert!(image);
            json!(file)
        })
        .collect();
    assert_eq!(pictures, ids);
    assert_eq!(
        CompositionField.embedded(&value, &Value::Null).files.len(),
        6
    );

    // What moves behind a part: a film is no image, the picture in its place is one.
    let moving = json!({ "version": 1, "parts": { "b": { "styles": { "self": { "base": { "background": [
        { "film": { "file": ids[0], "picture": ids[1], "end": 9 } }, { "slideshow": { "files": [ids[2], ids[3]], "every": 5000 } }, { "picture": { "file": ids[4] } }
    ] } } } } } });
    let mut newer = moving.clone();
    newer["version"] = json!(9);
    for design in [moving, newer] {
        let design: corlith_composition::Design = serde_json::from_value(design).expect("a design");
        let found = design
            .files()
            .into_iter()
            .map(|(file, image)| (json!(file), image));
        let wanted = ids.iter().enumerate().map(|(at, id)| (id.clone(), at != 0));
        assert_eq!(found.collect::<Vec<_>>(), wanted.collect::<Vec<_>>());
    }

    // Every file of every kind: 14 named in the sample, the pictures of links included.
    let all = valid(&json!({ "parts": every_kind() }));
    assert_eq!(all.files().len(), 12);
    let item = Uuid::parse_str(ITEM).expect("id");
    assert_eq!(all.embeds().iter().filter(|(_, id)| *id == item).count(), 2);
}

#[test]
fn an_item_a_viewer_may_not_see_leaves_neither_part_nor_link_nor_entry() {
    let target = json!({ "item": { "entity_type": "content", "id": ITEM } });
    let mut composition = valid(&json!({
        "parts": [{ "kind": "box", "id": "b", "link": target, "parts": [
            { "kind": "embed", "id": "e", "entity_type": "content", "item": ITEM },
            { "kind": "countdown", "id": "c", "until": "2026-01-01T00:00:00Z", "units": ["days"], "then": { "link": target } }
        ] }],
        "design": { "version": 1, "parts": { "b": { "anchor": "x" }, "e": { "name": "Secret" } } }
    }));
    composition.retain_embeds(&|_| false);
    let left = serde_json::to_value(&composition).expect("json");
    assert!(
        !left.to_string().contains(ITEM) && !left.to_string().contains("Secret"),
        "{left}"
    );
    assert_eq!(left["design"]["parts"], json!({ "b": { "anchor": "x" } }));
    valid(&left);
}

#[test]
fn an_empty_composition_with_a_design_is_kept() {
    let empty = json!({ "parts": [], "design": { "version": 1, "page": { "frame": "blank" } } });
    let settings = json!({ "design": true });
    assert_eq!(CompositionField.normalize(empty.clone(), &settings), empty);
    assert_eq!(
        CompositionField.normalize(json!({ "parts": [] }), &settings),
        Value::Null
    );
    assert!(
        CompositionField
            .validate_value(&empty, &settings)
            .is_empty()
    );
    assert!(
        !CompositionField
            .validate_value(&empty, &Value::Null)
            .is_empty()
    );
    assert!(designed().design);
}

fn shown(value: &Value) -> String {
    let field = FieldDefinition::new(
        Identifier::new("body").expect("name"),
        "Body",
        Identifier::new("composition").expect("name"),
    );
    let nodes = CompositionPresenter.present(
        Presented {
            id: Uuid::now_v7(),
            field: &field,
            value,
            index: 0,
        },
        &Value::Null,
    );
    serde_json::to_string(&nodes).expect("json")
}

#[test]
fn every_kind_is_shown_plainly_and_conditions_keep_words_back() {
    let all = shown(&json!({ "parts": every_kind(), "design": { "version": 1 } }));
    for words in ["See the shop", "Inside", "1500.5", "Open daily"] {
        assert!(all.contains(words), "{words}: {all}");
    }
    assert!(!all.contains("underline"));

    let secret = |design: Value| {
        shown(&json!({
            "parts": [{ "kind": "box", "id": "b", "parts": [{ "kind": "paragraph", "id": "p", "text": [{ "text": "Secret" }] }] }],
            "design": design
        }))
    };
    let conditions = json!({ "b": { "conditions": { "signed_in": true } } });
    assert!(secret(json!({ "version": 1 })).contains("Secret"));
    for design in [
        json!({ "version": 1, "parts": conditions }),
        json!({ "version": 1, "off": true, "parts": conditions }),
        json!({ "version": 9, "parts": conditions }),
        json!({ "version": 1, "follow": true }),
    ] {
        assert!(!secret(design.clone()).contains("Secret"), "{design}");
    }
}
