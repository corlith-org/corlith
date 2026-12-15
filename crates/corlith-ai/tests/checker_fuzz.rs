//! Property tests of the draft source checker (fourth security review, F3): a forbidden
//! construct wrapped in any number of allowed-looking carriers — attributes, macro inputs,
//! modules, function bodies, const blocks, `cfg`/`cfg_attr` — is always refused, and the
//! carriers alone never are. No model is called.

use corlith_ai::{PluginDraft, Severity, verify_draft};
use proptest::prelude::*;

const MANIFEST: &str = "id = \"fuzz\"\nversion = \"0.1.0\"\ncapabilities = [\"log\"]\n";
const HEAD: &str = "use corlith_plugin_sdk::prelude::*;\n\
     use corlith_plugin_sdk::serde::{Deserialize, Serialize};\n";

/// Expressions the checker must refuse wherever they are.
const FORBIDDEN_EXPRESSIONS: &[&str] = &[
    "include_str!(\"/etc/passwd\")",
    "include_bytes!(\"/dev/zero\")",
    "include_str!(concat!(\"/etc\", \"/passwd\"))",
    "env!(\"HOME\")",
    "option_env!(\"HOME\")",
    "std::env::var(\"X\")",
    "unsafe { 0 }",
    "core::arch::asm!(\"nop\")",
    "r#include_str!(\"/etc/passwd\")",
    "evil_macro!(1)",
];

/// Items the checker must refuse wherever they are. `{carrier_key}` and friends are filled
/// with every code-bearing serde key.
const FORBIDDEN_ITEMS: &[&str] = &[
    "macro_rules! m { () => { 1 } }",
    "#[path = \"/etc/passwd\"] mod m;",
    "#[cfg_attr(all(), path = \"/etc/passwd\")] mod m;",
    "extern \"C\" { fn f(); }",
    "#[no_mangle] fn exported() {}",
    "#[export_name = \"x\"] fn exported() {}",
    "#[link_section = \".x\"] static X: u8 = 0;",
    "#[doc = include_str!(\"/etc/passwd\")] struct Documented;",
    "#[doc = concat!(\"a\", \"b\")] struct Documented;",
    "#[derive(evil::Backdoor)] struct Derived;",
    "use corlith_plugin_sdk::bindings::__export_corlith_plugin as vec;",
    "#[derive(Deserialize)] #[serde(crate = \"corlith_plugin_sdk::serde\", from = \"[u8; { include_str!(\\\"/etc/passwd\\\").len() }]\")] struct S;",
    "#[derive(Serialize)] #[serde(crate = \"corlith_plugin_sdk::serde\", into = \"Vec<[u8; { env!(\\\"HOME\\\").len() }]>\")] struct S;",
    "#[derive(Deserialize)] #[serde(crate = \"corlith_plugin_sdk::serde\", bound = \"T: Default\")] struct S;",
    "#[derive(Deserialize)] #[serde(crate = \"corlith_plugin_sdk::serde\", remote = \"Other\")] struct S;",
    "#[derive(Serialize)] #[serde(crate = \"corlith_plugin_sdk::serde\")] struct S { #[serde(serialize_with = \"f::<{ 1 }>\")] x: u8 }",
    "#[derive(Serialize)] #[serde(crate = \"corlith_plugin_sdk::serde\")] struct S { #[serde(with = \"m::<{ include_str!(\\\"/x\\\").len() }>\")] x: u8 }",
    "#[derive(Serialize)] #[serde(crate = \"corlith_plugin_sdk::serde\")] struct S { #[serde(skip_serializing_if = concat!(\"a\"))] x: u8 }",
    "#[derive(Deserialize)] #[serde(crate = \"corlith_plugin_sdk::serde\")] struct S { #[serde(default = \"f::<{ 0 }>\")] x: u8 }",
    "#[derive(Deserialize)] #[serde(crate = \"x::<{ 0 }>\")] struct S;",
    "#[derive(Deserialize)] #[r#serde(crate = \"corlith_plugin_sdk::serde\", try_from = \"&[u8; { 0 }]\")] struct S;",
    "#[cfg_attr(all(), serde(from = \"[u8; { 0 }]\"))] struct S;",
];

/// Carriers of an expression: each turns an expression into an expression.
const EXPRESSION_CARRIERS: &[&str] = &[
    "vec![{}]",
    "format!(\"{{}}\", {})",
    "json!({{ \"a\": {} }})",
    "assert!({} == {})",
    "matches!({}, _)",
    "{{ {} }}",
    "[{}]",
    "({},)",
    "if true {{ {} }} else {{ {} }}",
    "(|| {})()",
    "dbg!({})",
    "Some({}).map(|x| x)",
];

/// Carriers of an item: each turns an item into an item.
const ITEM_CARRIERS: &[&str] = &[
    "mod inner {{ use super::*; {} }}",
    "fn carrier() {{ {} }}",
    "const _: () = {{ {} }};",
    "#[cfg(test)] mod tests {{ use super::*; {} }}",
    "#[cfg_attr(all(), allow(dead_code))] mod inner {{ use super::*; {} }}",
    "#[cfg(any())] mod never {{ {} }}",
    "impl Carrier {{ fn carried() {{ {} }} }}",
    "fn carrier() {{ let _ = || {{ {} }}; }}",
    "#[allow(unused)] fn carrier() {{ #[allow(unused)] {{ {} }} }}",
];

/// An expression turned into an item.
fn as_item(expression: &str) -> String {
    format!("#[allow(unused)] fn holder() {{ let _x = {expression}; }}")
}

fn fill(carrier: &str, inner: &str) -> String {
    carrier
        .replace("{{", "\u{1}")
        .replace("}}", "\u{2}")
        .replace("{}", inner)
        .replace('\u{1}', "{")
        .replace('\u{2}', "}")
}

fn draft(lib: &str) -> PluginDraft {
    PluginDraft {
        files: [
            ("plugin.toml".to_owned(), MANIFEST.to_owned()),
            (
                "src/lib.rs".to_owned(),
                format!("{HEAD}#[derive(Default)] struct Carrier;\n{lib}\n"),
            ),
        ]
        .into(),
        ..PluginDraft::default()
    }
}

fn errors(draft: &PluginDraft) -> Vec<String> {
    verify_draft(draft)
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect()
}

/// A draft: a forbidden construct (or, with `harmless`, a harmless one) inside random
/// expression carriers, then random item carriers.
fn wrapped(
    construct: usize,
    expression: bool,
    expression_carriers: &[usize],
    item_carriers: &[usize],
    harmless: bool,
) -> String {
    let mut item = if expression {
        let mut text = if harmless {
            "1".to_owned()
        } else {
            FORBIDDEN_EXPRESSIONS[construct % FORBIDDEN_EXPRESSIONS.len()].to_owned()
        };
        for &carrier in expression_carriers {
            text = fill(
                EXPRESSION_CARRIERS[carrier % EXPRESSION_CARRIERS.len()],
                &text,
            );
        }
        as_item(&text)
    } else if harmless {
        "#[derive(Serialize)] #[serde(crate = \"corlith_plugin_sdk::serde\")] struct S { #[serde(with = \"codec\")] x: u8 }".to_owned()
    } else {
        FORBIDDEN_ITEMS[construct % FORBIDDEN_ITEMS.len()].to_owned()
    };
    for &carrier in item_carriers {
        item = fill(ITEM_CARRIERS[carrier % ITEM_CARRIERS.len()], &item);
    }
    item
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn a_forbidden_construct_is_refused_in_any_carrier(
        construct in 0usize..64,
        expression in any::<bool>(),
        expression_carriers in proptest::collection::vec(0usize..64, 0..4),
        item_carriers in proptest::collection::vec(0usize..64, 0..4),
    ) {
        let lib = wrapped(construct, expression, &expression_carriers, &item_carriers, false);
        let found = errors(&draft(&lib));
        prop_assert!(!found.is_empty(), "accepted:\n{}", lib);
    }

    #[test]
    fn the_carriers_alone_are_accepted(
        expression in any::<bool>(),
        expression_carriers in proptest::collection::vec(0usize..64, 0..4),
        item_carriers in proptest::collection::vec(0usize..64, 0..4),
    ) {
        let lib = wrapped(0, expression, &expression_carriers, &item_carriers, true);
        let found = errors(&draft(&lib));
        prop_assert!(found.is_empty(), "refused:\n{}\n{:?}", lib, found);
    }
}

/// Every forbidden construct, unwrapped and wrapped once in every carrier (the exhaustive
/// base the random cases build on).
#[test]
fn every_construct_in_every_single_carrier_is_refused() {
    for construct in 0..FORBIDDEN_EXPRESSIONS.len() {
        for carrier in 0..EXPRESSION_CARRIERS.len() {
            let lib = wrapped(construct, true, &[carrier], &[], false);
            assert!(!errors(&draft(&lib)).is_empty(), "accepted:\n{lib}");
        }
    }
    for (construct, item) in FORBIDDEN_ITEMS.iter().enumerate() {
        assert!(!errors(&draft(item)).is_empty(), "accepted:\n{item}");
        for carrier in 0..ITEM_CARRIERS.len() {
            let lib = wrapped(construct, false, &[], &[carrier], false);
            assert!(!errors(&draft(&lib)).is_empty(), "accepted:\n{lib}");
        }
    }
}
