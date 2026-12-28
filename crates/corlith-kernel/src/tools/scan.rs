//! Two scans over the tools module's sources (thirty-eighth review AE4, thirty-ninth review
//! AF6). They are a second line behind the handles' types — a body is given no context to name —
//! and say what they cover:
//!
//! * **The bodies.** Every file of the module's tree, subdirectories included, but the three
//!   trusted ones of its own directory (`mod.rs`, the invoker each front builds; `site.rs`, the
//!   handles; this file) is scanned whole — functions, and
//!   also constants, statics and closures in them, at any depth — for any name of the site's
//!   raw context, its database or pool, the authority gate's module or lock, or an actor (which
//!   a body could build to act as someone other than its bound invoker: the system, the
//!   operator, an account). An import may not rename anything (an alias would pass every name),
//!   may not glob through a forbidden module, and may bring in through one only constants and
//!   the gate's table of audit actions. A file added to the module is scanned without being
//!   listed, and a module the tree declares that the walk does not reach (a `#[path]`, a file
//!   outside the tree) fails (forty-first review AH10).
//! * **The read view.** `site.rs` is what decides that a plan changes nothing: every method of
//!   `Reads` is listed in [`READS`] with what it touches, so a method added there fails until
//!   review has said what it reads, and no method of `Reads` may name a call that writes, locks,
//!   records, enqueues, warms or touches the disk.

use std::path::Path;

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
    ("detached", "an account's actor with no request"),
    (
        "acting_for_request",
        "the request's actor, replaced by a body",
    ),
];

/// What may be imported through a forbidden module (beside constants): the gate's table of
/// audit actions (constants only), the description of an account change, which documents a
/// configuration import changes, an agent, its limits and the description of a change of one, a
/// request that waits for a person and the description of an undo
/// — plain values, no capability: a body can only hand them to its handle.
const IMPORTABLE: &[&str] = &[
    "actions",
    "UserChange",
    "ImportScope",
    "Agent",
    "AgentChange",
    "Budgets",
    "Changed",
    "NewAgent",
    "NewAgentToken",
    // What a token asked for and how a record is undone: descriptions, decided by the gate.
    "Asked",
    "Request",
    "Shown",
    "Undo",
];

/// The files of the tools module that are trusted, not scanned as bodies: the invoker
/// (`mod.rs`), the handles (`site.rs`, held by [`READS`]) and the scans.
const TRUSTED: &[&str] = &["mod.rs", "site.rs", "scan.rs"];

fn forbidden(name: &str) -> bool {
    FORBIDDEN.iter().any(|(forbidden, _)| *forbidden == name)
}

/// Every forbidden name used in `source`: (where, name, line).
fn offences(source: &str) -> Vec<(String, String, usize)> {
    struct Finder {
        place: Vec<String>,
        found: Vec<(String, String, usize)>,
    }
    impl Finder {
        fn here(&self) -> String {
            self.place
                .last()
                .cloned()
                .unwrap_or_else(|| "module level".to_owned())
        }
        fn offence(&mut self, name: String, line: usize) {
            let place = self.here();
            self.found.push((place, name, line));
        }
        fn check(&mut self, ident: &proc_macro2::Ident) {
            let name = ident.to_string();
            if forbidden(&name) {
                self.offence(name, ident.span().start().line);
            }
        }
        /// An import: no renaming, no glob through a forbidden module, and through one only
        /// constants and [`IMPORTABLE`]; the context's type alone from its own module, for the
        /// tools' implementations to name it as their site.
        fn import(&mut self, tree: &syn::UseTree, path: &[String]) {
            let through = path.iter().any(|segment| forbidden(segment));
            match tree {
                syn::UseTree::Path(next) => {
                    let mut path = path.to_vec();
                    path.push(next.ident.to_string());
                    self.import(&next.tree, &path);
                }
                syn::UseTree::Group(group) => {
                    for tree in &group.items {
                        self.import(tree, path);
                    }
                }
                syn::UseTree::Rename(rename) => {
                    self.offence(
                        format!("{} renamed to {}", rename.ident, rename.rename),
                        rename.ident.span().start().line,
                    );
                }
                syn::UseTree::Glob(glob) => {
                    if through {
                        self.offence(
                            format!("{}::*", path.join("::")),
                            glob.star_token.spans[0].start().line,
                        );
                    }
                }
                syn::UseTree::Name(leaf) => {
                    let name = leaf.ident.to_string();
                    let line = leaf.ident.span().start().line;
                    let context = name == "AppContext" && path == ["crate", "context"];
                    let constant = name
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
                    if (forbidden(&name) && !context)
                        || (through && !constant && !IMPORTABLE.contains(&name.as_str()))
                    {
                        self.offence(format!("{}::{name}", path.join("::")), line);
                    }
                }
            }
        }
    }
    impl<'ast> Visit<'ast> for Finder {
        fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
            self.place.push(format!("fn {}", item.sig.ident));
            visit::visit_item_fn(self, item);
            self.place.pop();
        }
        fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
            self.place.push(format!("fn {}", item.sig.ident));
            visit::visit_impl_item_fn(self, item);
            self.place.pop();
        }
        fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
            self.place.push(format!("const {}", item.ident));
            visit::visit_item_const(self, item);
            self.place.pop();
        }
        fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
            self.place.push(format!("static {}", item.ident));
            visit::visit_item_static(self, item);
            self.place.pop();
        }
        fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
            self.import(&item.tree, &[]);
        }
        /// An implementation names the site it is for (`Tool<AppContext, Invoker>`): that one
        /// generic argument of the trait is its declaration, not a use; everything else in it
        /// is scanned.
        fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
            if let Some((path, _)) = &item.trait_ {
                for segment in &path.segments {
                    self.check(&segment.ident);
                    if let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments {
                        for argument in &arguments.args {
                            let site = matches!(
                                argument,
                                syn::GenericArgument::Type(syn::Type::Path(ty))
                                    if ty.qself.is_none() && ty.path.is_ident("AppContext")
                            );
                            if !site {
                                self.visit_generic_argument(argument);
                            }
                        }
                    }
                }
            }
            self.visit_generics(&item.generics);
            self.visit_type(&item.self_ty);
            for inner in &item.items {
                self.visit_impl_item(inner);
            }
        }
        fn visit_ident(&mut self, ident: &'ast proc_macro2::Ident) {
            self.check(ident);
        }
        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            // A file brought in by a macro is a body the walk never reads (forty-second review
            // AI14): none may be.
            if let Some(last) = mac.path.segments.last()
                && matches!(
                    last.ident.to_string().as_str(),
                    "include" | "include_str" | "include_bytes"
                )
            {
                self.offence(format!("{}!", last.ident), last.ident.span().start().line);
            }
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
    let file = syn::parse_file(source).expect("a tools source parses");
    let mut finder = Finder {
        place: Vec::new(),
        found: Vec::new(),
    };
    finder.visit_file(&file);
    finder.found
}

/// Every source file of the tools module but the trusted ones: (file name, text).
fn tool_bodies() -> Vec<(String, String)> {
    tool_bodies_in(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tools"),
    )
}

/// Every source file of the module in `dir`, at any depth (forty-first review AH10), but the
/// trusted ones — which are the three files of the module's own directory, never a file of the
/// same name in a subdirectory: (path from `dir`, with `/`; text).
fn tool_bodies_in(dir: &Path) -> Vec<(String, String)> {
    sources_in(dir, Path::new(""))
        .into_iter()
        .filter(|(path, _)| !TRUSTED.contains(&path.as_str()))
        .collect()
}

/// The modules the tree in `dir` declares (`mod name;`, in any of its files, trusted ones
/// included) that the walk does not reach: one declared with a path of its own, or whose file
/// (`name.rs` or `name/mod.rs` beside the declaring module) is not in the tree.
fn unreached_modules(dir: &Path) -> Vec<String> {
    let mut unreached = Vec::new();
    for (file, source) in sources_in(dir, Path::new("")) {
        let Ok(parsed) = syn::parse_file(&source) else {
            unreached.push(format!("{file}: does not parse"));
            continue;
        };
        // The directory a module declared in `file` lives in.
        let path = Path::new(&file);
        let base = match path.file_name().and_then(|name| name.to_str()) {
            Some("mod.rs") => path.parent().map(Path::to_path_buf).unwrap_or_default(),
            _ => path.with_extension(""),
        };
        declared(dir, &file, &base, &parsed.items, &mut unreached);
    }
    unreached
}

/// The modules `items` (of `file`, whose modules live in `base` under `dir`) declare that the walk
/// does not reach, noted in `unreached`: inline modules are looked into, their declarations
/// living one directory deeper (forty-second review AI14), and any attribute of a declaration
/// that mentions `path` — `#[path]`, or one given through `cfg_attr` — names a path of its own.
fn declared(dir: &Path, file: &str, base: &Path, items: &[syn::Item], unreached: &mut Vec<String>) {
    use quote::ToTokens;
    for item in items {
        let syn::Item::Mod(module) = item else {
            continue;
        };
        let name = module.ident.to_string();
        if let Some((_, inner)) = &module.content {
            declared(dir, file, &base.join(&name), inner, unreached);
            continue;
        }
        let pathed = module.attrs.iter().any(|attr| {
            attr.path().is_ident("path")
                || attr
                    .to_token_stream()
                    .into_iter()
                    .any(|token| mentions_path(&token))
        });
        if pathed {
            unreached.push(format!("{file}: `mod {name}` names a path of its own"));
            continue;
        }
        let own = dir.join(base).join(format!("{name}.rs"));
        let nested = dir.join(base).join(&name).join("mod.rs");
        if !own.is_file() && !nested.is_file() {
            unreached.push(format!("{file}: `mod {name}` has no file in the tree"));
        }
    }
}

/// Whether `token` is, or holds, the identifier `path`.
fn mentions_path(token: &proc_macro2::TokenTree) -> bool {
    match token {
        proc_macro2::TokenTree::Ident(ident) => ident == "path",
        proc_macro2::TokenTree::Group(group) => {
            group.stream().into_iter().any(|t| mentions_path(&t))
        }
        _ => false,
    }
}

/// Every `.rs` file under `dir` (whose path from the module's root is `at`), at any depth:
/// (path with `/`, text).
fn sources_in(dir: &Path, at: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir.join(at))
        .expect("the tools module")
        .flatten()
    {
        let name = entry.file_name();
        let relative = at.join(&name);
        let path = entry.path();
        if path.is_dir() {
            files.extend(sources_in(dir, &relative));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let shown = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            files.push((shown, std::fs::read_to_string(&path).expect("source")));
        }
    }
    files.sort();
    files
}

#[test]
fn no_tool_body_reaches_past_its_handle() {
    let files = tool_bodies();
    let unreached = unreached_modules(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tools"),
    );
    assert!(unreached.is_empty(), "{unreached:#?}");
    assert!(
        files.iter().any(|(name, _)| name == "defs.rs"),
        "the scan reads the tools' bodies"
    );
    let found: Vec<String> = files
        .iter()
        .flat_map(|(file, source)| {
            offences(source)
                .into_iter()
                .map(move |(place, name, line)| {
                    let why = FORBIDDEN
                        .iter()
                        .find(|(forbidden, _)| *forbidden == name)
                        .map_or("an import", |(_, why)| *why);
                    format!("{file}:{line} `{place}` uses `{name}` ({why})")
                })
        })
        .collect();
    assert!(
        found.is_empty(),
        "tool bodies naming what they may not: {found:#?}"
    );
}

/// Forty-first review AH10 (exploit): the scan listed the files of the module's own directory
/// only, so a body in a subdirectory (`tools/content/…`) was never read. Every file of the tree
/// is read — a subdirectory's `mod.rs` is a body like any other — and a module the tree declares
/// that the walk does not reach fails.
#[test]
fn the_scan_reads_every_file_of_the_tree_and_every_declared_module() {
    let dir = tempfile::tempdir().expect("a directory");
    let write = |path: &str, source: &str| {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("dirs");
        std::fs::write(path, source).expect("written");
    };
    write("mod.rs", "mod defs; mod content;");
    write("defs.rs", "fn fine() {}");
    write("content/mod.rs", "mod items; fn f() { let _ = ctx; }");
    write("content/items.rs", "fn g() { let _ = Actor::system(); }");
    let files = tool_bodies_in(dir.path());
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["content/items.rs", "content/mod.rs", "defs.rs"]);
    let found: Vec<String> = files
        .iter()
        .flat_map(|(_, source)| offences(source).into_iter().map(|(_, name, _)| name))
        .collect();
    assert!(found.contains(&"ctx".to_owned()), "{found:?}");
    assert!(found.contains(&"Actor".to_owned()), "{found:?}");
    assert!(unreached_modules(dir.path()).is_empty());
    // A module declared with a path of its own, or one whose file is missing, is not reached.
    write(
        "content/mod.rs",
        "#[path = \"/elsewhere.rs\"] mod hidden; mod gone;",
    );
    let unreached = unreached_modules(dir.path());
    assert_eq!(unreached.len(), 2, "{unreached:?}");
}

/// Forty-second review AI14 (exploit): three ways a module escaped the scan — a path given
/// through `cfg_attr` (with a harmless file of the module's name beside it as a decoy), a
/// `#[path]` module inside an inline module, and a file brought in by `include!`. Each is found;
/// the other direction, an inline module with ordinary declarations and an ordinary macro pass.
#[test]
fn ai14_no_module_escapes_the_scan_by_attribute_nesting_or_include() {
    let dir = tempfile::tempdir().expect("a directory");
    let write = |path: &str, source: &str| {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("dirs");
        std::fs::write(path, source).expect("written");
    };
    write("defs.rs", "fn fine() {}");
    write("hidden.rs", "fn decoy() {}");
    write(
        "mod.rs",
        "mod defs; #[cfg_attr(all(), path = \"/elsewhere.rs\")] mod hidden;",
    );
    assert_eq!(
        unreached_modules(dir.path()).len(),
        1,
        "a path through cfg_attr"
    );
    write(
        "mod.rs",
        "mod defs; mod outer { #[path = \"/elsewhere.rs\"] mod inner; }",
    );
    assert_eq!(
        unreached_modules(dir.path()).len(),
        1,
        "a path inside an inline module"
    );
    write("mod.rs", "mod defs; mod outer { mod gone; }");
    assert_eq!(
        unreached_modules(dir.path()).len(),
        1,
        "a missing file inside an inline module"
    );
    write("outer/gone.rs", "fn here() {}");
    assert!(
        unreached_modules(dir.path()).is_empty(),
        "the nested file is reached"
    );
    for body in [
        "include!(\"body.inc\");",
        "fn f() { include!(\"body.inc\") }",
        "const S: &str = include_str!(\"body.inc\");",
    ] {
        let found = offences(body);
        assert!(
            found.iter().any(|(_, name, _)| name.starts_with("include")),
            "{body}: {found:?}"
        );
    }
    assert!(offences("fn f() { let _ = format!(\"{}\", 1); }").is_empty());
}

/// The scan finds what it looks for: a body that clears the cache through the context, one
/// that acts as the system or the operator through the gate, one that names the context in its
/// signature, one that hides the context in a macro — and (thirty-ninth review AF6) a closure in
/// a constant, an actor renamed on import, a gate function imported under its own name, a glob
/// through the gate, and a module-level static.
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
        (
            "const WIPE: fn(&Site) = |site| { site.ctx.cache.clear() };",
            "ctx",
        ),
        (
            "use crate::governance::Actor as Who; fn f() { Who::user(id); }",
            "Actor renamed to Who",
        ),
        (
            "use crate::governance::create_user; fn f() { create_user(); }",
            "crate::governance::create_user",
        ),
        ("use crate::governance::*;", "crate::governance::*"),
        ("static SITE: Option<&AppContext> = None;", "AppContext"),
        (
            "impl Tool<AppContext, Invoker> for X { fn f(&self) { let _ = Db::new(); } }",
            "Db",
        ),
    ] {
        let found = offences(body);
        assert!(
            found.iter().any(|(_, found, _)| found == name),
            "{body}: {found:?}"
        );
    }
    for clean in [
        "fn f(site: &Reads<'_>) -> u8 { site.declares(\"x\") as u8 }",
        "use crate::context::AppContext; impl Tool<AppContext, Invoker> for X {}",
        "use crate::governance::{actions, CACHE_CLEAR, UserChange};",
    ] {
        assert!(offences(clean).is_empty(), "{clean}: {:?}", offences(clean));
    }
}

/// Every method of the plan's read view, with what it touches: review owns this list
/// (thirty-ninth review AF6). A method of `Reads` not listed fails the test, so whoever adds one
/// says here what it reads — and none may write, lock, record, enqueue, warm or touch the disk.
const READS: &[(&str, &str)] = &[
    (
        "rehearse_change",
        "everything the gate's function of the change writes, in the gate's transaction, which its one commit point then rolls back: nothing is kept, and the refusal is the real one's",
    ),
    (
        "agents",
        "the stored agents, their owners' names, and the entry that pauses all of them; refused an agent",
    ),
    (
        "agent",
        "one stored agent and its owner's name; an agent is refused every other",
    ),
    (
        "undoable",
        "one record of the audit log, as far as the invoker may read it, and the document, role, account or item it names as stored now",
    ),
    (
        "rehearse_undo",
        "as `rehearse_change` for grants and an account's status; the import's preview for a document; the item as the invoker would save it for a publication",
    ),
    ("takes_requests", "the entry that lets API tokens ask"),
    (
        "considered_request",
        "the entry that lets tokens ask, and the asked tool's own plan and rehearsal as the invoker, bound to reading",
    ),
    ("own_requests", "the invoker's own approval requests"),
    (
        "requests",
        "the approval requests, without their text, and who asked",
    ),
    (
        "request",
        "one approval request, and the asked tool's plan as the invoker, which decides whether its text is shown",
    ),
    ("undecided_request", "one approval request that waits"),
    ("agent_names", "stored agents' names"),
    (
        "agent_facts",
        "one agent's counters and the public parts of its tokens; an agent is refused every other's",
    ),
    (
        "data_policies",
        "the settings: the model providers' names, which classes of data each may receive and who asks it; refused an agent",
    ),
    (
        "addresses",
        "nothing stored: whose addresses the invoker may see, by its principal and its actor",
    ),
    (
        "address_of",
        "nothing stored: the address of an account already read, if the invoker may see it",
    ),
    (
        "accounts",
        "the stored accounts and their roles; a search, which looks into addresses, only for who may see them",
    ),
    (
        "account_facts",
        "one stored account's roles; its confirmation and two-step sign-in for who administers accounts",
    ),
    (
        "account_sessions",
        "a bounded number of the stored sessions, once `may_see_sessions` has said that the invoker may end them",
    ),
    (
        "state_keys",
        "the keys of one namespace of the key/value store that are open (the operator's only)",
    ),
    (
        "state_entry",
        "one open entry of the key/value store (the operator's only)",
    ),
    (
        "application_log",
        "the application log, under its page's permission",
    ),
    (
        "application_record",
        "one record of the application log, under its page's permission",
    ),
    (
        "audit_page",
        "the audit log, as far as the invoker may read each record",
    ),
    (
        "audit_record",
        "one record of the audit log, as far as the invoker may read it",
    ),
    ("renditions_made", "the recorded renditions"),
    (
        "renditions_in_force",
        "the renditions' document or settings, and the stored presentations and entry forms that name one",
    ),
    ("rendition", "one rendition as stored"),
    (
        "rendition_change_fits",
        "the renditions as stored, and the stored presentations and entry forms that name one",
    ),
    (
        "renditions_missing",
        "the recorded images and renditions, and the settings; queues nothing",
    ),
    ("languages", "the language settings"),
    (
        "wording",
        "the installed catalogues and one language's stored overrides",
    ),
    (
        "described_type",
        "one stored type, field access and the entry form's offer on a new item",
    ),
    (
        "sample_values",
        "the same as `described_type`; the values are made up in memory",
    ),
    ("in_production", "the environment setting, in memory"),
    ("may_set_dates", "the invoker's own permissions, in memory"),
    (
        "require",
        "the gate's authority of the invoker now (accounts, roles, grants), narrowed to its scope",
    ),
    ("role", "one stored role"),
    ("roles", "the stored roles"),
    ("role_permissions", "one role's stored grants"),
    ("declares", "the declared permissions, in memory"),
    ("user_named", "one stored account"),
    (
        "exported_configuration",
        "the configuration store, and the invoker's authority now",
    ),
    (
        "preview_import",
        "the configuration store, the plugin list and the invoker's authority now; compares in \
         memory, takes no lock of the gate's and stages nothing on disk",
    ),
    (
        "scheduled_backups",
        "the records of scheduled backups and the job queue's schedules; the settings' directory is resolved, not opened",
    ),
    (
        "search_status",
        "the search index's document count and rebuild state",
    ),
    ("jobs", "the job queue's rows"),
    (
        "job",
        "one row of the job queue, and those of its failed attempts",
    ),
    ("paused_queues", "which queues are paused"),
    ("job_counts", "the job queue's counts"),
    ("applied_steps", "the migration ledger"),
    ("facts", "what the application was built from, in memory"),
    ("database_backend", "the database's kind, in memory"),
    ("storage", "the file storage settings, in memory"),
    ("mail", "the mail settings, in memory"),
    ("cache_backend", "the cache settings, in memory"),
    (
        "cache_usage",
        "the cache's bins: in memory, and their sizes as the database keeps them",
    ),
    ("maintenance", "one stored key/value entry"),
    (
        "examined",
        "the health checks: the migration ledger, key/value entries, the plugin list, an object asked of each storage that is not there, the cache's, the index's and the job queue's counts; the keys the configuration names",
    ),
    ("viewer", "who the invoker is, in memory"),
    (
        "unresolved_keys",
        "the configuration the invoker administers, the stored keys it names and which of their items it may view",
    ),
    (
        "compared_configuration",
        "the configuration store and the invoker's authority now; compares in memory",
    ),
    (
        "configuration_document",
        "the configuration store and the invoker's authority now",
    ),
    (
        "preview_changes",
        "the file beside a preview that says what it was made from, the configuration store with the invoker's authority now, and the stored items through entity access and field access",
    ),
    ("last_deploy", "one stored key/value entry"),
    (
        "deploy_steps",
        "one stored key/value entry for each one-time step, and what each asks to know whether it is needed",
    ),
    (
        "knows_deploy_step",
        "the modules' one-time steps, in memory",
    ),
    (
        "item_type",
        "one stored content type or term set, if the invoker may see it",
    ),
    (
        "item_types",
        "the stored types of an entity type the invoker may see, and its field access on a new item (the `view_fields` handlers)",
    ),
    (
        "viewable_item",
        "one stored item, through entity access and its `load` handlers",
    ),
    (
        "item_page",
        "a page of stored items, restricted in the database by entity access",
    ),
    (
        "presented_items",
        "stored items, their translations, owners' names or bylines, field access, rendered text and stages, as the web API presents them",
    ),
    ("knows_language", "the language settings"),
    (
        "new_item",
        "entity access, the entry form's offer and a draft check of the save (`check_draft`: the save's checks, nothing written)",
    ),
    (
        "changed_item",
        "the stored item and its latest version, entity access, the entry form's offer and a draft check of the save (nothing written)",
    ),
    (
        "published_item",
        "the stored item, entity access, its stage set",
    ),
    (
        "revertible",
        "the stored item, its revisions, entity access and its stage set",
    ),
    ("removable_item", "the stored item and entity access"),
    (
        "item_revisions",
        "the stored item, its revisions and entity access (the pending ones it may not see left out)",
    ),
    ("usernames", "stored accounts' usernames"),
    ("holds", "the invoker's permissions, in memory"),
    (
        "item_id",
        "the stored keys (an id given as `key:<key>`), else nothing",
    ),
    (
        "key_for",
        "the invoker's permissions and the stored keys of the type",
    ),
    ("key_of", "one item's stored key"),
    (
        "by_operator",
        "whether the invoker is the operator, in memory",
    ),
    ("key_retired", "the stored keys of the type"),
    (
        "viewable_of_type",
        "one stored item, through entity access and its `load` handlers",
    ),
    ("menus", "the stored menus"),
    (
        "stored_type",
        "one stored content type with every field, for whoever administers the structure",
    ),
    (
        "new_type_fits",
        "the stored types and the registered field types, for whoever administers the structure",
    ),
    ("changed_type_fits", "the registered field types, in memory"),
    ("listings", "the stored listings"),
    (
        "new_listing_fits",
        "the stored listings, types, presentations and page addresses",
    ),
    ("listing", "one stored listing"),
    (
        "changed_listing_fits",
        "the stored listings, types, presentations and page addresses",
    ),
    (
        "listings_broken_by",
        "the stored types and listings: a number of listings",
    ),
    (
        "values_held",
        "a count of the stored items that hold a value of one field, for whoever administers the \
         structure",
    ),
    (
        "field_can_go",
        "the installed packages that restrict a type, for whoever administers the structure",
    ),
    ("new_menu", "the stored menus"),
    (
        "library",
        "a page of the library's files, as far as the invoker may use them",
    ),
    ("menu", "one stored menu"),
    (
        "operator_only",
        "whether the invoker is the operator, in memory",
    ),
    (
        "every_key",
        "every stored current key (the operator's only)",
    ),
    (
        "stored_item",
        "one stored item, past every view check (the operator's only)",
    ),
    (
        "latest_item",
        "one stored item and its latest version, past every view check (the operator's only)",
    ),
    (
        "deletion_effects",
        "what a deletion would remove and rewrite, read from the stored references (the operator's only)",
    ),
    (
        "removable_set",
        "what the deletion of an item the invoker may remove would remove and rewrite, read from the stored references: past the view check, so that the plan is held to all of it; a tool tells only what `describe_deletion` makes of it",
    ),
    (
        "describe_deletion",
        "the titles, owners, addresses, menus and keys of what a deletion lists, each as the invoker may view it; the rest by number and kind",
    ),
    (
        "describe_unpublishing",
        "one item the invoker may view, its languages, owner, address and the menus that link to it",
    ),
    (
        "describe_rekeying",
        "one item the invoker may view, its languages, owner and address, and the keys it is given",
    ),
    (
        "describe_unlinking",
        "a menu it is given, and the title of the item a link points at if the invoker may view it",
    ),
    ("told_item", "one item as stored, after the view check"),
    (
        "coming_fields",
        "the entry form's offer and the fields' types, over values given to it; no item is read",
    ),
    (
        "item_count",
        "how many stored items of a type, restricted in the database by entity access",
    ),
    (
        "item_by_key",
        "the stored keys of a type (the operator's only)",
    ),
    (
        "key_holder",
        "the stored keys of a type (the operator's only)",
    ),
    ("staged", "the stage sets' configuration"),
    (
        "import_survey",
        "the one file the operator named, read from its start to its end; nothing of the site",
    ),
    (
        "import_entries",
        "the one file the operator named, read by a thread of its own; nothing of the site",
    ),
    (
        "import_inspection",
        "the one file the operator named, read from its start to its end; nothing of the site",
    ),
    (
        "import_clock",
        "the time of the database; nothing of the site",
    ),
    (
        "page_path",
        "whether a path the operator's mapping file names is one a page may have, in memory",
    ),
    (
        "author_pages",
        "the paths of the stored listings whose address takes an author (the operator's only)",
    ),
    ("language_settings", "the site's stored languages"),
    ("field_types", "the types fields may have, in memory"),
    (
        "import_mapping",
        "the one mapping file the operator named; nothing of the site",
    ),
    (
        "import_records",
        "the stored records of what foreign ids became, under `import.administer`",
    ),
    ("import_runs", "the stored runs, under `import.administer`"),
    ("import_run", "one stored run, under `import.administer`"),
    (
        "import_messages",
        "the stored messages of one run, under `import.administer`",
    ),
    (
        "import_made",
        "the stored records of what one run made (the operator's only)",
    ),
    (
        "import_fate",
        "one item, file, redirect or menu as stored, and what a deletion of the item would touch (the operator's only)",
    ),
    (
        "translations",
        "every stored translation of one item, past every view check (the operator's only)",
    ),
    (
        "typed_address",
        "the stored alias of one item, if somebody typed it (the operator's only)",
    ),
    (
        "address_for",
        "`paths.administer`, the rules of an address, and whether a path is free: tried in a transaction that is rolled back (nothing written)",
    ),
    (
        "unsaved_translation",
        "the language settings, and entity access to translate one item (nothing written)",
    ),
    (
        "new_translation",
        "entity access, the translation form's offer and a draft check of the save (nothing written)",
    ),
    (
        "changed_translation",
        "the stored translation and its latest version, entity access, its form's offer and a draft check of the save (nothing written)",
    ),
    (
        "latest_stage",
        "the stage sets' configuration and the stage of one item as stored",
    ),
    (
        "stage_route",
        "the stage sets' configuration and the moves the invoker may make (nothing written)",
    ),
    (
        "stage_step",
        "one item, entity access and the checks of one stage move (nothing written)",
    ),
    (
        "version_in",
        "one item and which translations it has; only an id is handed on",
    ),
    (
        "preview_links",
        "one item, entity access, and its links that share a preview (never their digests)",
    ),
    (
        "shareable_for",
        "one item, entity access, and how long the site lets a link last (nothing written)",
    ),
    (
        "address_clash",
        "the stored alias and redirect of one path, and the languages' prefixes (the operator's only)",
    ),
    (
        "import_stands",
        "one item as stored: its latest revision's id and whether it is published (the operator's only)",
    ),
    (
        "import_terms",
        "the terms of one set as stored: title, parent, position (the operator's only)",
    ),
    (
        "import_file_is_here",
        "whether one file is in the library (the operator's only)",
    ),
    ("text_formats", "the stored text formats, compiled"),
];

/// Names a method of the read view may not use: each writes, locks, records, enqueues, warms or
/// touches the disk.
const NOT_IN_READS: &[&str] = &[
    "lock",
    "lock_within",
    "lock_for_records",
    "lock_with_current_plugins",
    "record",
    "execute",
    "begin",
    "begin_write",
    "begin_locked",
    "set",
    "delete",
    "insert",
    "update",
    "enqueue",
    "invalidate",
    "invalidate_all",
    "clear_all",
    "warm",
    "note",
    "import_config",
    "import_values_deferred",
    "import_from_dir",
    "create_user",
    "set_user_status",
    "create_role_with_grants",
    "run_cache_action",
    "run_job_action",
    "run_mail_action",
    "run_user_action",
    "run_account_action",
    "run_media_action",
    "tempfile",
    "tempdir",
    "fs",
    "write",
    "spawn",
];

/// The methods of `impl Reads` in `source`, each with the names its body uses that
/// [`NOT_IN_READS`] lists.
fn reads_methods(source: &str) -> Vec<(String, Vec<String>)> {
    struct Names(Vec<String>);
    impl<'ast> Visit<'ast> for Names {
        fn visit_ident(&mut self, ident: &'ast proc_macro2::Ident) {
            let name = ident.to_string();
            if NOT_IN_READS.contains(&name.as_str()) {
                self.0.push(name);
            }
        }
    }
    let file = syn::parse_file(source).expect("site.rs parses");
    let mut methods = Vec::new();
    for item in &file.items {
        let syn::Item::Impl(block) = item else {
            continue;
        };
        let reads = matches!(&*block.self_ty, syn::Type::Path(ty)
            if ty.path.segments.last().is_some_and(|segment| segment.ident == "Reads"));
        if !reads || block.trait_.is_some() {
            continue;
        }
        for inner in &block.items {
            if let syn::ImplItem::Fn(method) = inner {
                let mut names = Names(Vec::new());
                names.visit_impl_item_fn(method);
                methods.push((method.sig.ident.to_string(), names.0));
            }
        }
    }
    methods
}

#[test]
fn every_read_of_a_plan_is_listed_and_writes_nothing() {
    let methods = reads_methods(include_str!("site.rs"));
    let listed: Vec<&str> = READS.iter().map(|(name, _)| *name).collect();
    let found: Vec<&str> = methods.iter().map(|(name, _)| name.as_str()).collect();
    let mut sorted_listed = listed.clone();
    sorted_listed.sort_unstable();
    let mut sorted_found = found.clone();
    sorted_found.sort_unstable();
    assert_eq!(
        sorted_found, sorted_listed,
        "every method of `Reads` is listed in `READS` with what it touches, and nothing else"
    );
    let writing: Vec<String> = methods
        .iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(method, names)| format!("Reads::{method} uses {names:?}"))
        .collect();
    assert!(writing.is_empty(), "{writing:#?}");
}

/// The read view's scan finds what it looks for: a method that takes the gate's lock, one that
/// writes a file, one that records, and a method not listed.
#[test]
fn the_read_view_scan_finds_a_write() {
    let source = "
        impl Reads<'_> {
            pub async fn sneaky(&self) -> Result<()> { let l = self.ctx.governance.lock().await?; Ok(()) }
            pub fn staged(&self) { std::fs::write(\"x\", \"y\"); }
            pub async fn noted(&self) { g.record(a, b, c, d).await; }
            pub fn fine(&self) -> u8 { 1 }
        }
        impl corlith_tools::Site<Invoker> for AppContext { fn reads(&self) { self.lock() } }
    ";
    let methods = reads_methods(source);
    let names = |method: &str| {
        methods
            .iter()
            .find(|(name, _)| name == method)
            .map(|(_, names)| names.clone())
            .expect("found")
    };
    assert_eq!(names("sneaky"), ["lock"]);
    assert!(names("staged").contains(&"fs".to_owned()));
    assert_eq!(names("noted"), ["record"]);
    assert!(names("fine").is_empty());
    assert_eq!(
        methods.len(),
        4,
        "the trait's implementation is not the view"
    );
}
