//! The catalogues against the code that uses them:
//!
//! * every message id the Rust code names (`msg!("…"`, `Message::new("…"`) and the frontend
//!   names (`t("…")`, `.format("…")`, `messageId("…")`) is in the English catalogue;
//! * no other language has an id English lacks (a stale or misspelt translation);
//! * which ids each other language has not translated yet is printed (a report, not a failure).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use corlith_i18n::{ENGLISH, framework};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn files(dir: &Path, extensions: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !matches!(
                name.as_str(),
                "target" | "node_modules" | "tests" | "test" | "fuzz"
            ) {
                files(&path, extensions, out);
            }
        } else if extensions.iter().any(|extension| name.ends_with(extension))
            && !name.contains(".test.")
        {
            out.push(path);
        }
    }
}

/// The ids named after each of `markers` in `text` (a literal string right after the marker).
fn ids_after(text: &str, markers: &[&str]) -> Vec<String> {
    let mut ids = Vec::new();
    for marker in markers {
        let mut rest = text;
        while let Some(at) = rest.find(marker) {
            rest = &rest[at + marker.len()..];
            let trimmed = rest.trim_start();
            let Some(quote) = trimmed.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                continue;
            };
            let body = &trimmed[1..];
            let Some(end) = body.find(quote) else {
                continue;
            };
            let id = &body[..end];
            let well_formed = id.starts_with(|c: char| c.is_ascii_lowercase())
                && id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if well_formed && id.contains('-') {
                ids.push(id.to_owned());
            }
        }
    }
    ids
}

/// Rust code outside its tests: what comes before the first `#[cfg(test)]`.
fn without_tests(text: &str) -> &str {
    text.split("#[cfg(test)]").next().unwrap_or(text)
}

fn used() -> BTreeMap<String, Vec<String>> {
    let root = root();
    let mut used: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut rust = Vec::new();
    files(&root.join("crates"), &[".rs"], &mut rust);
    for file in rust {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        for id in ids_after(without_tests(&text), &["msg!(", "Message::new("]) {
            used.entry(id).or_default().push(file.display().to_string());
        }
    }
    let mut frontend = Vec::new();
    files(&root.join("frontend/src"), &[".ts", ".tsx"], &mut frontend);
    for file in frontend {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        for id in ids_after(&text, &["t(", ".format(", "messageId("]) {
            used.entry(id).or_default().push(file.display().to_string());
        }
    }
    used
}

#[test]
fn ids_used_in_code_are_in_english() {
    let english = framework().ids(ENGLISH);
    let missing: Vec<String> = used()
        .into_iter()
        .filter(|(id, _)| !english.contains_key(id))
        .map(|(id, files)| format!("{id} (used in {})", files.join(", ")))
        .collect();
    assert!(
        missing.is_empty(),
        "missing from English:\n{}",
        missing.join("\n")
    );
}

#[test]
fn other_languages_define_only_ids_english_has_and_report_what_they_lack() {
    let english: BTreeSet<String> = framework().ids(ENGLISH).into_keys().collect();
    let mut stale = Vec::new();
    for language in framework()
        .languages()
        .filter(|language| *language != ENGLISH)
    {
        let ids: BTreeSet<String> = framework().ids(language).into_keys().collect();
        stale.extend(
            ids.difference(&english)
                .map(|id| format!("{language}: {id}")),
        );
        let untranslated: Vec<&String> = english.difference(&ids).collect();
        println!(
            "{language}: {} of {} messages translated; untranslated: {:?}",
            english.len() - untranslated.len(),
            english.len(),
            untranslated
        );
    }
    assert!(
        stale.is_empty(),
        "ids English does not have:\n{}",
        stale.join("\n")
    );
}

#[test]
fn ids_are_found_after_their_markers() {
    assert_eq!(
        ids_after(
            r#"msg!("a-b", x = 1); t('c-d'); t(x); msg!("NotAnId"); messageId( "e-f")"#,
            &["msg!(", "t(", "messageId("]
        ),
        ["a-b", "c-d", "e-f"]
    );
    assert_eq!(without_tests("code\n#[cfg(test)]\nmod tests {}"), "code\n");
}

/// The page a mailed link leads to knows an unusable link by the server's words for it.
#[test]
fn the_browser_has_the_servers_words_for_an_unusable_link() {
    for language in ["en", "fr"] {
        let server = framework().source_of(language, "auth-token-invalid");
        assert!(server.is_some(), "{language}");
        assert_eq!(
            framework().source_of(language, "auth-link-invalid"),
            server,
            "{language}"
        );
    }
}
