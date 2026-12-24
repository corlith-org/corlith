//! A catalogue as a file for whoever translates it: the wording of messages by id, read from and
//! written as Fluent syntax. What is read here is only text by id: whether a site may use it is
//! decided message by message ([`check_override`](crate::check_override)).

use std::collections::BTreeMap;

use fluent_bundle::FluentResource;
use fluent_syntax::ast;

use crate::catalogue::{self, Ids, Limits, Problems, Scope};

/// The bounds of a file of wording: every message of a site may be in one.
const LIMITS: Limits = Limits {
    max_bytes: 4 * 1024 * 1024,
    max_entries: 20_000,
    ..Limits::FRAMEWORK
};

/// How far the serialiser indents the lines of a text that has several.
const INDENT: &str = "    ";

/// The wording of every message of `resource` that has one, by id, as Fluent writes it: two
/// resources that say the same give the same text.
pub fn texts(resource: &FluentResource) -> BTreeMap<String, String> {
    resource
        .entries()
        .filter_map(|entry| match entry {
            ast::Entry::Message(message) if message.value.is_some() => Some(message),
            _ => None,
        })
        .map(|message| {
            let single = ast::Resource {
                body: vec![ast::Entry::Message(ast::Message {
                    comment: None,
                    attributes: Vec::new(),
                    ..message.clone()
                })],
            };
            let written = fluent_syntax::serializer::serialize(&single);
            let value = written
                .split_once('=')
                .map_or(written.as_str(), |(_, value)| value)
                .trim_end_matches('\n');
            let lines: Vec<&str> = value
                .trim_start_matches(' ')
                .trim_start_matches('\n')
                .lines()
                .map(|line| line.strip_prefix(INDENT).unwrap_or(line))
                .collect();
            (message.id.name.to_owned(), lines.join("\n"))
        })
        .collect()
}

/// The wording in file `source`, by id.
pub fn parse(source: &str) -> Result<BTreeMap<String, String>, Problems> {
    let checked = catalogue::check_one(source, Scope::Server, &LIMITS, Ids::Any)?;
    Ok(texts(&checked.resource))
}

/// `text`, a wording as someone typed it, as [`texts`] writes it (as it is, if it cannot be read).
pub fn canonical(text: &str) -> String {
    FluentResource::try_new(entry("text", text))
        .ok()
        .and_then(|resource| texts(&resource).remove("text"))
        .unwrap_or_else(|| text.to_owned())
}

/// The entry that gives message `id` the wording `text`, as a file holds it.
pub fn entry(id: &str, text: &str) -> String {
    let text = text.trim();
    if !text.contains('\n') {
        return format!("{id} = {text}\n");
    }
    let mut entry = format!("{id} =\n");
    for line in text.lines() {
        if !line.trim().is_empty() {
            entry.push_str(INDENT);
            entry.push_str(line);
        }
        entry.push('\n');
    }
    entry
}

/// `text` as lines of a comment.
pub fn comment(text: &str) -> String {
    text.lines()
        .map(|line| {
            if line.trim().is_empty() {
                "#\n".to_owned()
            } else {
                format!("# {line}\n")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{canonical, comment, entry, parse};
    use crate::{ENGLISH, framework};

    /// Every message of the framework, in every language it has, is the same after it was written
    /// to a file and read again.
    #[test]
    fn a_catalogue_survives_a_round_through_a_file() {
        for language in framework().languages() {
            for checked in framework().catalogues(language) {
                let texts = super::texts(&checked.resource);
                let file: String = texts
                    .iter()
                    .map(|(id, text)| format!("{}{}\n", comment(text), entry(id, text)))
                    .collect();
                assert_eq!(parse(&file).expect("a file"), texts, "{language}");
            }
        }
        assert!(framework().languages().any(|language| language == ENGLISH));
    }

    #[test]
    fn a_text_of_several_lines_keeps_them() {
        let text = "{ $count ->\n    [one] one\n   *[other] { $count }\n}";
        let once = canonical(text);
        assert_eq!(canonical(&once), once);
        assert_eq!(canonical("first\n  second"), "first\n  second");
        let read = parse(&entry("a-b", &once)).expect("a file");
        assert_eq!(read["a-b"], once);
        assert!(parse("a-b = { $open").is_err());
    }
}
