//! Tripwire (sixth review, answer (a)): `Scope::begin` has exactly one caller, the authority
//! gate. `Scope::begin_within` (the same, its waits bounded: twenty-sixth review S2) counts as
//! `Scope::begin`, so the gate opens its scope in one place, either way.
//!
//! The rule "a nested entity transaction leaves the commit marker (the cache epoch bump) to
//! the gate" holds because the only shared-transaction scope that exists is the gate's own
//! (`Governance::lock`), and every gate release moves the epoch. Another caller of
//! `Scope::begin` (or of `Transaction::into_scope`, the other way to make a scope) would
//! open a scope the gate does not own, and entity writes nested in it would skip their
//! marker with nobody to bump it. Parses every Rust source compiled into a running application
//! with `syn` (not `tests/`, not `#[cfg(test)]` items) and fails on any other call.

use std::path::{Path, PathBuf};

use proc_macro2::TokenTree;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

/// The only file that may open a scope.
const GATE_FILE: &str = "crates/corlith-kernel/src/governance/mod.rs";
/// Where scopes are defined (the database layer itself).
const DEFINITION: &str = "crates/corlith-db/src/";

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the workspace root")
        .to_path_buf()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !matches!(
                name.as_str(),
                "target" | "tests" | "node_modules" | "fuzz" | ".git" | "benches"
            ) {
                rust_files(&path, out);
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

fn test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("test")
            || (attr.path().is_ident("cfg")
                && attr.meta.require_list().is_ok_and(|list| {
                    let tokens = list.tokens.to_string();
                    tokens == "test" || (tokens.contains("test") && !tokens.contains("not"))
                }))
    })
}

#[derive(Default)]
struct Calls(Vec<(usize, &'static str)>);

impl Calls {
    fn tokens(&mut self, stream: proc_macro2::TokenStream) {
        let tokens: Vec<TokenTree> = stream.into_iter().collect();
        for (index, token) in tokens.iter().enumerate() {
            match token {
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Ident(ident) if ident == "into_scope" => {
                    self.0.push((ident.span().start().line, "into_scope"));
                }
                TokenTree::Ident(ident) if ident == "begin" || ident == "begin_within" => {
                    let after_scope = index >= 3
                        && matches!(&tokens[index - 1], TokenTree::Punct(p) if p.as_char() == ':')
                        && matches!(&tokens[index - 2], TokenTree::Punct(p) if p.as_char() == ':')
                        && matches!(&tokens[index - 3], TokenTree::Ident(i) if i == "Scope");
                    if after_scope {
                        self.0.push((ident.span().start().line, "Scope::begin"));
                    }
                }
                _ => {}
            }
        }
    }
}

macro_rules! skip_test_items {
    ($($method:ident: $node:ty),* $(,)?) => {
        $(fn $method(&mut self, node: &'ast $node) {
            if !test_only(&node.attrs) {
                visit::$method(self, node);
            }
        })*
    };
}

impl<'ast> Visit<'ast> for Calls {
    skip_test_items!(
        visit_item_fn: syn::ItemFn,
        visit_item_mod: syn::ItemMod,
        visit_item_impl: syn::ItemImpl,
        visit_impl_item_fn: syn::ImplItemFn,
    );

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = &*call.func {
            let segments: Vec<String> = path
                .path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect();
            if segments.ends_with(&["Scope".to_owned(), "begin".to_owned()])
                || segments.ends_with(&["Scope".to_owned(), "begin_within".to_owned()])
            {
                self.0.push((call.span().start().line, "Scope::begin"));
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if call.method == "into_scope" {
            self.0.push((call.span().start().line, "into_scope"));
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.tokens(mac.tokens.clone());
        visit::visit_macro(self, mac);
    }
}

fn scope_calls(source: &str) -> Vec<(usize, &'static str)> {
    let file = syn::parse_file(source).expect("parses");
    let mut calls = Calls::default();
    calls.visit_file(&file);
    calls.0
}

#[test]
fn scope_begin_has_exactly_one_caller_the_authority_gate() {
    let root = workspace();
    let mut files = Vec::new();
    for dir in ["crates", "xtask", "sdk", "examples"] {
        rust_files(&root.join(dir), &mut files);
    }
    assert!(files.len() > 50, "the scan must see the workspace");
    let mut outside = Vec::new();
    let mut gate = 0;
    for path in &files {
        let name = path
            .strip_prefix(&root)
            .expect("inside")
            .to_string_lossy()
            .replace('\\', "/");
        let source = std::fs::read_to_string(path).expect("readable");
        let found = scope_calls(&source);
        if name == GATE_FILE {
            gate += found
                .iter()
                .filter(|(_, what)| *what == "Scope::begin")
                .count();
            let other: Vec<_> = found
                .iter()
                .filter(|(_, what)| *what != "Scope::begin")
                .collect();
            assert!(other.is_empty(), "{name}: {other:?}");
        } else if !name.starts_with(DEFINITION) {
            outside.extend(
                found
                    .into_iter()
                    .map(|(line, what)| format!("{name}:{line} {what}")),
            );
        }
    }
    assert!(
        outside.is_empty(),
        "a shared-transaction scope is opened outside the authority gate (the nested commit \
         marker rule depends on the gate being the only caller):\n{}",
        outside.join("\n")
    );
    assert_eq!(
        gate, 1,
        "Scope::begin must have exactly one caller: the gate"
    );
}

#[test]
fn the_scope_scanner_sees_every_call_shape() {
    for (source, expected) in [
        ("fn a(db: &Db) { let s = Scope::begin(db); }", 1),
        ("fn a(db: &Db) { let s = corlith_db::Scope::begin(db); }", 1),
        (
            "fn a(db: &Db) { db.begin_locked().await?.into_scope(db); }",
            1,
        ),
        ("fn a(db: &Db) { run!(Scope::begin(db)); }", 1),
        (
            "fn a(db: &Db) { let s = Scope::begin_within(db, None); }",
            1,
        ),
        ("fn a(db: &Db) { run!(Scope::begin_within(db, None)); }", 1),
        ("// Scope::begin(db)\nfn a() {}", 0),
        (
            "#[cfg(test)]\nmod tests { fn a(db: &Db) { Scope::begin(db); } }",
            0,
        ),
        ("#[test]\nfn a(db: &Db) { Scope::begin(db); }", 0),
        ("fn a() { Other::begin(); scope.begin(); }", 0),
    ] {
        assert_eq!(scope_calls(source).len(), expected, "{source}");
    }
}
