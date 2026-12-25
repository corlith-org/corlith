//! Eighth review Y4: `SafeHtml` is safe only as element content. These tests pin down that
//! it cannot reach an attribute, a `<title>` or a script by accident: a template engine given
//! it renders an escaped object (never the markup), and only the files reviewed for it may
//! name the type at all.

mod common;

use corlith_text::{SafeHtml, TextFormat};

/// A body whose markup would break out of an attribute if it were placed there unescaped.
fn hostile() -> SafeHtml {
    let format = common::compiled(TextFormat::rich().expect("built in"));
    let html = format
        .render("<p title=\" onmouseover=alert(1) x\">a</p>")
        .expect("rendered");
    // The sanitised markup really does carry a quote: in an attribute it would end it.
    assert!(html.as_str().contains('"'));
    html
}

#[test]
fn a_template_cannot_place_it_in_an_attribute_or_title() {
    let mut env = minijinja::Environment::new();
    env.add_template(
        "page.html",
        "<div title=\"{{ body }}\"><title>{{ body }}</title><meta content=\"{{ body }}\"></div>",
    )
    .expect("template");
    let rendered = env
        .get_template("page.html")
        .expect("template")
        .render(minijinja::context! { body => minijinja::Value::from(minijinja::value::Serde(hostile())) })
        .expect("rendered");
    // The only way to get unescaped markup out of the engine is to mark a string safe; a
    // `SafeHtml` is an object to it, auto-escaped like everything else.
    let parsed = common::parse(&rendered);
    let divs = parsed.root.children.borrow().clone();
    assert_eq!(divs.len(), 1, "{rendered}");
    let markup5ever_rcdom::NodeData::Element { attrs, .. } = &divs[0].data else {
        panic!("not an element: {rendered}");
    };
    let names: Vec<String> = attrs
        .borrow()
        .iter()
        .map(|a| a.name.local.to_string())
        .collect();
    assert_eq!(names, ["title"], "{rendered}");
    assert!(!rendered.contains("<p title"), "{rendered}");
}

#[test]
fn it_serializes_as_an_object_never_a_string() {
    let value = serde_json::to_value(hostile()).expect("json");
    assert!(value.is_object());
    assert_eq!(
        value
            .as_object()
            .map(|o| o.keys().cloned().collect::<Vec<_>>()),
        Some(vec![corlith_text::SAFE_HTML_KEY.to_owned()])
    );
}

/// Files outside this crate that may name `SafeHtml`: each was reviewed to place it only as
/// element content (through the page prop the frontend's one `FormattedText` component
/// renders). A new use must be reviewed the same way and added here.
const REVIEWED: &[&str] = &[
    "corlith-kernel/src/text.rs",
    "corlith-admin/src/text_formats.rs",
    // Names the `SafeHtml` schema in the OpenAPI document; builds no markup.
    "corlith-api/src/openapi.rs",
    // Mentions `SafeHtml` in documentation only; the tree carries markup by key.
    "corlith-display/src/tree.rs",
    // Both carry it from the text formats to the page's `markup` prop, by way of
    // `Anchors::place`; neither reads it as text nor builds markup.
    "corlith-kernel/src/display.rs",
    "corlith-kernel/src/presented.rs",
];

fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("readable directory") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if !matches!(name, "target" | "tests" | "fuzz" | "benches") {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn only_reviewed_files_handle_it() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates directory")
        .to_path_buf();
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    let mut found = Vec::new();
    for file in files {
        let relative = file
            .strip_prefix(&crates)
            .expect("below crates")
            .to_string_lossy()
            .replace('\\', "/");
        if relative.starts_with("corlith-text/") {
            continue;
        }
        let source = std::fs::read_to_string(&file).expect("readable source");
        if source.contains("SafeHtml") && !REVIEWED.contains(&relative.as_str()) {
            found.push(relative);
        }
    }
    assert!(
        found.is_empty(),
        "these files use SafeHtml without review (see REVIEWED): {found:?}"
    );
}
