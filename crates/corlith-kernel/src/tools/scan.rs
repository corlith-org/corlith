//! The tool bodies write only through their handle (thirty-eighth review AE4): a syntax-tree
//! scan of every function in `defs.rs` — signature and body — that fails on any name of the
//! site's raw context, its database or pool, the authority gate's module or lock, or an actor
//! (which a body could build to act as someone other than its bound invoker: the system, the
//! operator, an account). A body reads through [`super::Reads`] and writes through
//! [`super::Writes`], which act as the invoker the executor bound; nothing else reaches the
//! site. Before package tools exist this is also a property of the handles' types: a body is
//! given no context to name.

use syn::visit::{self, Visit};

/// Names no tool body may use, each with why.
const FORBIDDEN: &[(&str, &str)] = &[
    ("AppContext", "the site's raw context"),
    ("ctx", "the site's raw context"),
    ("Db", "the database"),
    ("db", "the database"),
    ("pool", "the database pool"),
    (
        "governance",
        "the authority gate, called with an actor of the body's choosing",
    ),
    ("GovernanceLock", "the authority gate's transaction"),
    ("Actor", "an actor other than the bound invoker's"),
    ("actor", "an actor other than the bound invoker's"),
    ("system", "the system's actor"),
    ("operator", "the operator's actor"),
    ("unattended", "an account's actor with no one present"),
];

/// Every forbidden name used in a function of `source`: (function, name, line).
fn offences(source: &str) -> Vec<(String, String, usize)> {
    struct Finder {
        function: Vec<String>,
        found: Vec<(String, String, usize)>,
    }
    impl Finder {
        fn check(&mut self, ident: &proc_macro2::Ident) {
            let Some(function) = self.function.last() else {
                return;
            };
            let name = ident.to_string();
            if FORBIDDEN.iter().any(|(forbidden, _)| *forbidden == name) {
                self.found
                    .push((function.clone(), name, ident.span().start().line));
            }
        }
    }
    impl<'ast> Visit<'ast> for Finder {
        fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
            self.function.push(item.sig.ident.to_string());
            visit::visit_item_fn(self, item);
            self.function.pop();
        }
        fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
            self.function.push(item.sig.ident.to_string());
            visit::visit_impl_item_fn(self, item);
            self.function.pop();
        }
        fn visit_ident(&mut self, ident: &'ast proc_macro2::Ident) {
            self.check(ident);
        }
        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            // A macro's tokens are not parsed as code: every identifier in them counts.
            fn idents(tokens: proc_macro2::TokenStream, out: &mut Vec<proc_macro2::Ident>) {
                for token in tokens {
                    match token {
                        proc_macro2::TokenTree::Ident(ident) => out.push(ident),
                        proc_macro2::TokenTree::Group(group) => idents(group.stream(), out),
                        _ => {}
                    }
                }
            }
            let mut found = Vec::new();
            idents(mac.tokens.clone(), &mut found);
            for ident in &found {
                self.check(ident);
            }
            visit::visit_macro(self, mac);
        }
    }
    let file = syn::parse_file(source).expect("defs.rs parses");
    let mut finder = Finder {
        function: Vec::new(),
        found: Vec::new(),
    };
    finder.visit_file(&file);
    finder.found
}

#[test]
fn no_tool_body_reaches_past_its_handle() {
    let found = offences(include_str!("defs.rs"));
    assert!(
        found.is_empty(),
        "tool bodies naming what they may not: {:#?}",
        found
            .iter()
            .map(|(function, name, line)| {
                let why = FORBIDDEN
                    .iter()
                    .find(|(forbidden, _)| forbidden == name)
                    .map_or("", |(_, why)| *why);
                format!("defs.rs:{line} `{function}` uses `{name}` ({why})")
            })
            .collect::<Vec<_>>()
    );
}

/// The scan finds what it looks for: a body that clears the cache through the context, one
/// that acts as the system or the operator through the gate, one that names the context in its
/// signature, and one that hides the context in a macro.
#[test]
fn the_scan_finds_a_body_that_writes_around_its_handle() {
    for (body, name) in [
        (
            "impl T for X { async fn commit(&self, w: &Writes<'_>, p: ()) -> Result<()> { w.ctx.cache.invalidate_all().await } }",
            "ctx",
        ),
        (
            "async fn plan(r: &Reads<'_>) -> Result<()> { governance::create_user(c, &Actor::system(), x).await }",
            "governance",
        ),
        (
            "async fn plan(r: &Reads<'_>) -> Result<()> { f(&Actor::operator(&k)).await }",
            "operator",
        ),
        (
            "async fn plan(c: &AppContext) -> Result<()> { Ok(()) }",
            "AppContext",
        ),
        ("fn f() { let _ = format!(\"{}\", ctx.db); }", "ctx"),
    ] {
        let found = offences(body);
        assert!(
            found.iter().any(|(_, found, _)| found == name),
            "{body}: {found:?}"
        );
    }
    assert!(offences("fn f(site: &Reads<'_>) -> u8 { site.declares(\"x\") as u8 }").is_empty());
}
