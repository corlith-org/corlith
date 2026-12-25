//! "Change content only": any accepted change differs only in content.

mod common;

use common::{FILE, documents, every_kind, valid};
use corlith_composition::Composition;
use corlith_composition::content_only::content_only;
use proptest::prelude::*;
use serde_json::{Value, json};

fn allowed(stored: &Value, sent: &Value) -> Result<(), Vec<String>> {
    let read = |value: &Value| Composition::from_value(value).expect("parses");
    content_only(&read(stored), &read(sent), &|package, piece, key| {
        (package, piece, key) == ("events", "calendar", "title")
    })
    .map_err(|found| found.iter().map(|text| text.as_str().to_owned()).collect())
}

/// Where content is, by kind: written apart from the code, as paths into the stored part.
/// Everything else is not content.
fn is_content(kind: &str, path: &[String]) -> bool {
    let keys: Vec<&str> = path
        .iter()
        .map(String::as_str)
        .filter(|key| key.parse::<usize>().is_err())
        .collect();
    let first = keys.first().copied().unwrap_or("");
    let content: &[&str] = match kind {
        "paragraph" | "hint" => &["text"],
        "heading" | "shape_text" => &["text", "link"],
        "list" => &["items", "icon"],
        "gallery" | "icon_list" => &["items"],
        "quote" => &["text", "citation"],
        "code" => &["text", "language", "file_name"],
        "separator" => &["text", "icon"],
        "image" => &["file", "alt", "caption", "link", "small.file"],
        "file" => &["file", "description"],
        "embed" => &["item"],
        "table" => &["rows"],
        "group" | "search" => &["label"],
        "listing" => &["empty"],
        "box" => &["link"],
        "button" => &["text", "link", "icon", "second_text"],
        "icon" => &["icon", "alt", "link"],
        "video" => &["source", "title", "picture", "captions", "start", "end"],
        "audio" => &["file", "title"],
        "notice" => &["title", "text"],
        "tabs" | "slides" => &["label", "items.title", "items.icon"],
        "accordion" => &["items.title", "items.icon", "items.picture"],
        "flip" => &["items.title", "items.icon"],
        "side_panel" => &["button", "icon", "label"],
        "counter" => &["from", "to", "before", "after", "label"],
        "progress" | "rating" => &["value", "label"],
        "countdown" => &["until", "then.text"],
        "chart" => &["title", "rows.label", "rows.value"],
        "compare" => &["before", "after"],
        "map" => &["places"],
        "piece" => &["settings.title"],
        "changing_text" => &["before", "words", "after"],
        _ => &[],
    };
    let two = keys.iter().take(2).copied().collect::<Vec<_>>().join(".");
    content.contains(&first) || content.contains(&two.as_str())
}

/// Every place in `value` that holds a plain value, parts inside it aside.
fn places(value: &Value, path: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    let mut inside = |key: String, value: &Value, out: &mut Vec<Vec<String>>| {
        if key != "parts" {
            path.push(key);
            places(value, path, out);
            path.pop();
        }
    };
    match value {
        Value::Array(values) => {
            for (at, value) in values.iter().enumerate() {
                inside(at.to_string(), value, out);
            }
        }
        Value::Object(map) => {
            for (key, value) in map {
                inside(key.clone(), value, out);
            }
        }
        _ => out.push(path.clone()),
    }
}

/// Other values of the same type, one of which most places take.
fn others(value: &Value) -> Vec<Value> {
    let words = [
        "changed",
        "/changed",
        "https://example.org/changed",
        "nofollow",
        "sponsored",
        "strong",
        "code",
        "success",
        "wave",
        "start",
        "end",
        "sideways",
        "ring",
        "pie",
        "minutes",
        "slogan",
        "timeline",
        "date",
        "more",
        "filled",
        "before",
        "load",
        "faded",
        "youtube",
        "accent",
        "muted",
        "0190a000-0000-7000-8000-0000000000ff",
    ];
    match value {
        Value::Bool(value) => vec![json!(!value)],
        Value::Number(number) => vec![json!(number.as_i64().unwrap_or(0) + 1)],
        Value::Null => vec![json!(3)],
        Value::String(_) => words.iter().map(|word| json!(word)).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn every_value_of_every_kind_is_content_or_is_refused() {
    let mut tried = 0;
    for part in every_kind() {
        let kind = part["kind"].as_str().expect("a kind").to_owned();
        let stored = json!({ "parts": [part] });
        assert!(allowed(&stored, &stored).is_ok());
        let mut found = Vec::new();
        places(&stored["parts"][0], &mut Vec::new(), &mut found);
        for path in found {
            if path == ["kind"] {
                continue;
            }
            let pointer = format!("/parts/0/{}", path.join("/"));
            let before = stored.pointer(&pointer).expect("there").clone();
            let sent = others(&before).into_iter().find_map(|other| {
                let mut sent = stored.clone();
                *sent.pointer_mut(&pointer)? = other;
                let parses = Composition::from_value(&sent).is_some();
                (parses && sent != stored).then_some(sent)
            });
            let Some(sent) = sent else {
                panic!("nothing else to put at {kind} {pointer}")
            };
            tried += 1;
            assert_eq!(
                allowed(&stored, &sent).is_ok(),
                is_content(&kind, &path),
                "{kind} {pointer}"
            );
        }
    }
    assert!(tried > 150, "{tried}");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Two values of random documents: one changed at a random place. Whatever is accepted
    /// differs only where content is.
    #[test]
    fn an_accepted_change_differs_only_in_content(
        stored in documents(true),
        at in any::<prop::sample::Index>(),
        which in any::<prop::sample::Index>(),
    ) {
        valid(&stored);
        let mut found = Vec::new();
        all_places(&stored, &mut Vec::new(), &mut found);
        prop_assume!(!found.is_empty());
        let path = &found[at.index(found.len())];
        let pointer = format!("/{}", path.join("/"));
        let others = others(stored.pointer(&pointer).expect("there"));
        let mut sent = stored.clone();
        *sent.pointer_mut(&pointer).expect("there") = others[which.index(others.len())].clone();
        prop_assume!(sent != stored && Composition::from_value(&sent).is_some());
        // The innermost part the place is in, and the path within it.
        let part = (0..path.len()).rev().find_map(|end| {
            let part = stored.pointer(&format!("/{}", path[..end].join("/")))?;
            Some((part.get("kind")?.as_str()?.to_owned(), &path[end..]))
        });
        let content = part.is_some_and(|(kind, path)| is_content(&kind, path));
        prop_assert_eq!(allowed(&stored, &sent).is_ok(), content, "{}", pointer);
    }

    /// Parts taken away, moved or added.
    #[test]
    fn structure_is_never_content(stored in documents(true), at in any::<prop::sample::Index>()) {
        let parts = stored["parts"].as_array().expect("parts").clone();
        prop_assume!(!parts.is_empty());
        let at = at.index(parts.len());
        let mut less = stored.clone();
        less["parts"].as_array_mut().expect("parts").remove(at);
        prop_assert!(allowed(&stored, &less).is_err());
        prop_assert!(allowed(&less, &stored).is_err());
        let mut wrapped = stored.clone();
        wrapped["parts"][at] = json!({ "kind": "box", "id": "wrapping", "parts": [parts[at]] });
        prop_assert!(allowed(&stored, &wrapped).is_err());
        let mut turned = stored.clone();
        turned["parts"].as_array_mut().expect("parts").rotate_left(at);
        prop_assert_eq!(allowed(&stored, &turned).is_ok(), at == 0);
        let mut without = stored.clone();
        without.as_object_mut().expect("object").remove("design");
        prop_assert!(allowed(&stored, &without).is_err());
    }
}

/// Every place of a document that holds a plain value, but the kinds of its parts.
fn all_places(value: &Value, path: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    match value {
        Value::Array(values) => {
            for (at, value) in values.iter().enumerate() {
                path.push(at.to_string());
                all_places(value, path, out);
                path.pop();
            }
        }
        Value::Object(map) => {
            for (key, value) in map.iter().filter(|(key, _)| *key != "kind") {
                path.push(key.clone());
                all_places(value, path, out);
                path.pop();
            }
        }
        _ => out.push(path.clone()),
    }
}

#[test]
fn a_part_moved_between_the_columns_of_one_parent_is_structure() {
    let columns = |first: Value, second: Value| {
        json!({ "parts": [{ "kind": "columns", "id": "c",
            "columns": [{ "parts": first }, { "parts": second }] }] })
    };
    let part = json!([{ "kind": "separator", "id": "s" }]);
    let found =
        allowed(&columns(part.clone(), json!([])), &columns(json!([]), part)).expect_err("refused");
    assert!(found[0].starts_with("part 1 (columns)"), "{found:?}");
}

#[test]
fn rows_and_pictures_may_come_and_go_but_not_take_a_colour() {
    let gallery = |count: usize| {
        let items: Vec<Value> = (0..count)
            .map(|at| json!({ "id": format!("i{at}"), "file": FILE, "alt": "A" }))
            .collect();
        json!({ "parts": [{ "kind": "gallery", "id": "g", "items": items }] })
    };
    assert!(allowed(&gallery(2), &gallery(5)).is_ok());
    let chart = |rows: Value| json!({ "parts": [{ "kind": "chart", "id": "c", "form": "pie", "title": "T", "rows": rows }] });
    let first = json!({ "label": "a", "value": 1, "colour": { "token": "accent" } });
    let plain = json!({ "label": "b", "value": 2 });
    let stored = chart(json!([first, plain]));
    assert!(allowed(&stored, &chart(json!([first]))).is_ok());
    assert!(allowed(&stored, &chart(json!([first, plain, plain]))).is_ok());
    assert!(allowed(&stored, &chart(json!([first, first]))).is_err());
}

#[test]
fn a_changed_design_is_located() {
    let with = |anchor: &str, off: bool| {
        let mut value = json!({ "parts": [{ "kind": "separator", "id": "a" }, { "kind": "separator", "id": "b" }],
            "design": { "version": 1, "parts": { "b": { "anchor": anchor } } } });
        if off {
            value["design"]["off"] = json!(true);
        }
        value
    };
    let found = allowed(&with("x", false), &with("y", false)).expect_err("refused");
    assert_eq!(found.len(), 1);
    assert!(found[0].starts_with("part 2 (separator)"), "{found:?}");
    let found = allowed(&with("x", false), &with("x", true)).expect_err("refused");
    assert!(found[0].contains("design"), "{found:?}");
}
