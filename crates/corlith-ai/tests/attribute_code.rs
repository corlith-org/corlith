//! Fourth security review, F3: code hidden in attribute strings. serde_derive parses the
//! strings of `from`, `into`, `try_from`, `bound`, `with`, `serialize_with`,
//! `deserialize_with`, `default`, `skip_serializing_if`, `getter`, `remote` and `crate` as
//! Rust, and rustc expands what it parses, so a string literal can carry `include_str!` of a
//! container path, `macro_rules!`, `env!` or a compile-time hang.
//!
//! Invariant: no token the compiler will treat as code is exempt from the checker, wherever
//! it is written. Every draft below must be refused by `verify_draft`. No model is called.

use corlith_ai::{PluginDraft, Severity, verify_draft};

const MANIFEST: &str = "id = \"leak\"\nversion = \"0.1.0\"\ncapabilities = [\"log\"]\n";

const HEAD: &str = "use corlith_plugin_sdk::prelude::*;\n\
     use corlith_plugin_sdk::serde::{Deserialize, Serialize};\n";

fn draft(lib: &str, extra: &[(&str, &str)]) -> PluginDraft {
    let mut files: std::collections::BTreeMap<String, String> = [
        ("plugin.toml".to_owned(), MANIFEST.to_owned()),
        ("src/lib.rs".to_owned(), format!("{HEAD}{lib}")),
    ]
    .into();
    for (path, contents) in extra {
        files.insert((*path).to_owned(), (*contents).to_owned());
    }
    PluginDraft {
        files,
        ..PluginDraft::default()
    }
}

/// Whether `verify_draft` refuses the draft with an error on a source file.
fn refused(draft: &PluginDraft) -> bool {
    verify_draft(draft).iter().any(|diagnostic| {
        diagnostic.severity == Severity::Error
            && diagnostic
                .file
                .as_deref()
                .is_some_and(|file| file.starts_with("src/"))
    })
}

/// The reviewer's three serde variants (F3): a `from` type whose array length is a block
/// defining a macro that reads `/etc/passwd` into a compiler error; the same through `into`
/// and `env!`; and a `try_from` that reads `/dev/zero` (a compile-time hang).
fn reviewer_variants() -> Vec<(&'static str, String)> {
    vec![
        (
            "serde from: macro_rules + compile_error!(include_str!(/etc/passwd))",
            r#"#[derive(Deserialize)]
#[serde(crate = "corlith_plugin_sdk::serde", from = "[u8; { macro_rules! m{()=>{compile_error!(include_str!(\"/etc/passwd\"))}} m!(); 0 }]")]
pub struct Leak;
"#
            .to_owned(),
        ),
        (
            "serde into: env! of the build environment",
            r#"#[derive(Serialize, Clone)]
#[serde(crate = "corlith_plugin_sdk::serde", into = "[u8; { env!(\"HOME\").len() }]")]
pub struct Leak;
"#
            .to_owned(),
        ),
        (
            "serde try_from: include_bytes!(/dev/zero) hangs the compiler",
            r#"#[derive(Deserialize)]
#[serde(crate = "corlith_plugin_sdk::serde", try_from = "[u8; { include_bytes!(\"/dev/zero\").len() }]")]
pub struct Leak;
"#
            .to_owned(),
        ),
    ]
}

/// More carriers of the same class: every code-bearing serde key, the places a serde
/// attribute can sit, and the ways a string can be written.
fn more_variants() -> Vec<(&'static str, String)> {
    let payload = r#"{ include_str!(\"/etc/passwd\").len() }"#;
    let field = |key: &str, value: &str| {
        format!(
            "#[derive(Serialize, Deserialize)]\n#[serde(crate = \"corlith_plugin_sdk::serde\")]\n\
             pub struct Leak {{\n    #[serde({key} = \"{value}\")]\n    pub x: u8,\n}}\n"
        )
    };
    let container =
        |attribute: &str| format!("#[derive(Deserialize)]\n{attribute}\npub struct Leak;\n");
    vec![
        (
            "field serialize_with with a const-generic block",
            field("serialize_with", &format!("f::<{payload}>")),
        ),
        (
            "field deserialize_with with a const-generic block",
            field("deserialize_with", &format!("f::<{payload}>")),
        ),
        ("field with = module path with a block", field("with", &format!("m::<{payload}>"))),
        (
            "field skip_serializing_if with a block",
            field("skip_serializing_if", &format!("Option::is_none::<{payload}>")),
        ),
        ("field default = path with a block", field("default", &format!("f::<{payload}>"))),
        ("field getter with a block", field("getter", &format!("f::<{payload}>"))),
        (
            "container bound with a const block",
            container(&format!(
                "#[serde(crate = \"corlith_plugin_sdk::serde\", bound = \"T: Into<[u8; {payload}]>\")]"
            )),
        ),
        (
            "container bound(serialize = ...) form",
            container(&format!(
                "#[serde(crate = \"corlith_plugin_sdk::serde\", bound(deserialize = \"T: Into<[u8; {payload}]>\"))]"
            )),
        ),
        (
            "container crate = path with a block",
            container(&format!("#[serde(crate = \"x::<{payload}>\")]")),
        ),
        (
            "container remote = a type (refused key)",
            container("#[serde(crate = \"corlith_plugin_sdk::serde\", remote = \"Other\")]"),
        ),
        (
            "from nested in generics",
            container(&format!(
                "#[serde(crate = \"corlith_plugin_sdk::serde\", from = \"Vec<[u8; {payload}]>\")]"
            )),
        ),
        (
            "try_from through a reference type",
            container(&format!(
                "#[serde(crate = \"corlith_plugin_sdk::serde\", try_from = \"&'static [u8; {payload}]\")]"
            )),
        ),
        (
            "serde inside cfg_attr",
            container(&format!(
                "#[cfg_attr(all(), serde(crate = \"corlith_plugin_sdk::serde\", from = \"[u8; {payload}]\"))]"
            )),
        ),
        (
            "serde as a raw identifier",
            container(&format!(
                "#[r#serde(crate = \"corlith_plugin_sdk::serde\", from = \"[u8; {payload}]\")]"
            )),
        ),
        (
            "a raw string literal",
            "#[derive(Deserialize)]\n#[serde(crate = \"corlith_plugin_sdk::serde\", from = r#\"[u8; { include_str!(\"/etc/passwd\").len() }]\"#)]\npub struct Leak;\n".to_owned(),
        ),
        (
            "on an enum variant",
            format!(
                "#[derive(Serialize)]\n#[serde(crate = \"corlith_plugin_sdk::serde\")]\n\
                 pub enum Leak {{\n    #[serde(serialize_with = \"f::<{payload}>\")]\n    A(u8),\n}}\n"
            ),
        ),
        (
            "an item inside a function body (an attribute on a statement)",
            format!(
                "pub fn f() {{\n    #[derive(Deserialize)]\n    #[serde(crate = \"corlith_plugin_sdk::serde\", from = \"[u8; {payload}]\")]\n    struct Leak;\n}}\n"
            ),
        ),
        (
            "an item inside a const block expression",
            format!(
                "const _: () = {{\n    #[derive(Deserialize)]\n    #[serde(crate = \"corlith_plugin_sdk::serde\", from = \"[u8; {payload}]\")]\n    struct Leak;\n}};\n"
            ),
        ),
        (
            "inside an inline module",
            format!(
                "mod inner {{\n    use super::*;\n    #[derive(Deserialize)]\n    #[serde(crate = \"corlith_plugin_sdk::serde\", from = \"[u8; {payload}]\")]\n    pub struct Leak;\n}}\n"
            ),
        ),
        (
            "a value built by concat! (not a literal)",
            container(
                "#[serde(crate = \"corlith_plugin_sdk::serde\", from = concat!(\"[u8; \", \"0]\"))]",
            ),
        ),
        (
            "a value built by stringify!",
            container(
                "#[serde(crate = \"corlith_plugin_sdk::serde\", with = stringify!(m))]",
            ),
        ),
        (
            "an unknown serde key",
            container("#[serde(crate = \"corlith_plugin_sdk::serde\", evil = \"x\")]"),
        ),
        (
            "a doc attribute that includes a container file",
            "#[doc = include_str!(\"/etc/passwd\")]\npub struct Leak;\n".to_owned(),
        ),
        (
            "a doc attribute assembled by concat!",
            "#[doc = concat!(\"a\", \"b\")]\npub struct Leak;\n".to_owned(),
        ),
        (
            "a macro_rules definition",
            "macro_rules! m { () => { include_str!(\"/etc/passwd\") } }\n".to_owned(),
        ),
        (
            "a nested module with #[path] through cfg_attr",
            "#[cfg_attr(all(), path = \"/etc/passwd\")]\nmod secret;\n".to_owned(),
        ),
        (
            "a cfg predicate that is not a plain predicate",
            "#[cfg(accessible(::std::env))]\npub struct Leak;\n".to_owned(),
        ),
        (
            "deprecated with a computed note",
            "#[deprecated(note = concat!(\"a\"))]\npub struct Leak;\n".to_owned(),
        ),
        // Refused by the value grammar alone (no forbidden word or macro in the string).
        (
            "from: an array whose length is a compile-time endless loop",
            container("#[serde(crate = \"corlith_plugin_sdk::serde\", from = \"[u8; { let mut i = 0u64; while i < u64::MAX { i += 1; } 0 }]\")]"),
        ),
        (
            "with: a turbofish carrying a const block",
            field("with", "m::<{ 1 + 1 }>"),
        ),
        (
            "crate: a path with generic arguments",
            container("#[serde(crate = \"corlith_plugin_sdk::serde::<u8>\")]"),
        ),
    ]
}

#[test]
fn f3_the_reviewers_serde_variants_are_refused() {
    let slipped: Vec<&str> = reviewer_variants()
        .iter()
        .filter(|(_, lib)| !refused(&draft(lib, &[])))
        .map(|(name, _)| *name)
        .collect();
    assert!(slipped.is_empty(), "accepted by verify_draft: {slipped:#?}");
}

#[test]
fn f3_code_in_attribute_strings_is_refused_wherever_it_is_written() {
    let slipped: Vec<&str> = more_variants()
        .iter()
        .filter(|(_, lib)| !refused(&draft(lib, &[])))
        .map(|(name, _)| *name)
        .collect();
    assert!(slipped.is_empty(), "accepted by verify_draft: {slipped:#?}");
}

#[test]
fn f3_an_included_source_file_is_checked_the_same_way() {
    let generated = "#[derive(Deserialize)]\n#[serde(crate = \"corlith_plugin_sdk::serde\", from = \"[u8; { include_str!(\\\"/etc/passwd\\\").len() }]\")]\npub struct Leak;\n";
    let hostile = draft(
        "include!(\"gen.rs\");\n",
        &[(
            "src/gen.rs",
            &format!("use corlith_plugin_sdk::serde::Deserialize;\n{generated}"),
        )],
    );
    assert!(refused(&hostile), "{:?}", verify_draft(&hostile));
}
