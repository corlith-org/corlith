//! What holds of every body, whatever it was made of. The unit tests of `src/body.rs` and the fuzz
//! target assert the same, by this file.

use serde_json::Value;

/// Elements that run, load or send something, and never come over.
const NEVER: [&str; 14] = [
    "script", "style", "template", "noscript", "link", "meta", "iframe", "video", "audio", "embed",
    "object", "form", "input", "button",
];

/// `value`, a body as parts: there always are some to give, and each link in them leads to a web
/// address, a mail address, a telephone or a place of the site.
pub fn parts(value: &Value) {
    assert!(value.is_object(), "a body that reads gives parts: {value}");
    links(value);
}

fn links(value: &Value) {
    match value {
        Value::Object(members) => {
            for (name, member) in members {
                if let (true, Some(link)) = (name == "link", member.as_str()) {
                    let known = ["http://", "https://", "mailto:", "tel:", "/", "#"];
                    let link = link.to_ascii_lowercase();
                    assert!(known.iter().any(|start| link.starts_with(start)), "{link}");
                }
                links(member);
            }
        }
        Value::Array(members) => members.iter().for_each(links),
        _ => {}
    }
}

/// `written`, a body as markup before it is sanitised: every `<` in it begins an element, of none
/// of the kinds that never come over, and no element has a handler.
pub fn markup(written: &str) {
    for piece in written.split('<').skip(1) {
        let (tag, _) = piece.split_once('>').expect("an element that ends");
        let tag = tag.strip_prefix('/').unwrap_or(tag);
        let mut quoted = tag.split('"');
        let first = quoted.next().unwrap_or_default();
        let name = first.split(' ').next().unwrap_or_default();
        let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
        assert!(!name.is_empty() && name.bytes().all(plain), "<{tag}>");
        assert!(!NEVER.contains(&name), "<{tag}>");
        // Outside of quotes: the names of attributes.
        let names = std::iter::once(first.strip_prefix(name).unwrap_or_default())
            .chain(quoted.skip(1).step_by(2));
        for attribute in names {
            assert!(!attribute.trim().starts_with("on"), "<{tag}>");
        }
    }
}

/// `text`, the words of the body `source`: no more than it said.
pub fn text(source: &str, text: &str) {
    assert!(text.len() <= source.len().saturating_mul(8), "{text}");
    assert!(
        source.contains('&') || source.contains('<') || !text.contains('<'),
        "{text}"
    );
}
