//! The registry of authority writers, enforced (see `corlith_kernel::governance::WRITERS`).
//!
//! Parses (with `syn`) every Rust source of the workspace that is compiled into a running
//! application (`src/` of every crate, `xtask`, the SDK and the examples; not `tests/`,
//! not the `testing` fixtures) and walks every item that is not test-only (`#[cfg(test)]`
//! and `#[test]` items are skipped wherever they are; macro bodies are parsed as
//! expressions too). It fails when code outside the authority gate:
//!
//! * handles a witness of the raw layer (`Authorized`, `GateMint`, `.witness()`, the
//!   `testing::authorized` fixture) or passes one on;
//! * calls a raw mutator of the auth crate (a distinctive name such as `set_password`, as a
//!   method or a UFCS path; or `create`/`update`/`delete`/`grant`/`revoke` on a receiver
//!   naming users or roles, or with a witness argument);
//! * calls the plugin manager's lifecycle (`install`, `enable_reviewed`, `approve`,
//!   `reject`, `disable`, `uninstall`, `activate`, `rollback`, `revoke_key` on a receiver
//!   naming plugins or a manager);
//! * names an authority table where a statement is built (`Alias::new("users")`,
//!   `.table(…)`, `.into_table(…)`, `.from_table(…)`, a table constant), declares a
//!   constant holding a table name, or writes one in SQL text;
//! * applies a configuration import.
//!
//! The raw layers the gate drives (the auth crate, the configuration store, the kernel's
//! plugin store and the plugin crate itself) are the only other places allowed. This is a
//! tripwire over trusted, compiled-in code; the structural guards are the witness bound to
//! the gate's own mint and the guarded database handle modules get.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use syn::spanned::Spanned;
use syn::visit::{self, Visit};

/// The gate: the only place outside the raw layers allowed to write authority.
const GATE: &str = "crates/corlith-kernel/src/governance";
/// The raw layers the gate drives.
const RAW_LAYERS: &[&str] = &[
    "crates/corlith-auth/src/",
    "crates/corlith-entity/src/config.rs",
    "crates/corlith-kernel/src/plugins.rs",
    "crates/corlith-plugin/src/",
    // Renders the runtime role's grants for the append-only tables.
    "crates/corlith-db/src/",
];

/// Raw mutators with a distinctive name.
const DISTINCTIVE: &[&str] = &[
    "assign_roles",
    "set_password",
    "set_permissions",
    "end_sessions",
    "prune_unknown",
    "verify_email",
    "start_address_confirmation",
    "confirm_address",
    "forget_awaited_addresses",
    "prune_links",
    "reset_password",
    // The self-service requests write accounts and tokens (seventh review X8): the mail
    // worker's jobs run them through the gate only.
    "start_registration",
    "start_password_reset",
    "prune_sign_ups",
    "import_from_dir",
    "import_from_dir_deferred",
    // Two-step sign-in: what proves an account's identity.
    "start_two_step",
    "confirm_two_step",
    "cancel_two_step_setup",
    "replace_recovery_codes",
    "remove_two_step",
    "end_sessions_without_two_step",
    "issue_sign_in",
    "redeem_sign_in",
    "set_two_step_required",
];
/// Raw mutators with a common name: flagged on users/roles receivers or with a witness.
const GENERIC: &[&str] = &["create", "update", "delete", "grant", "revoke", "bound_to"];
/// The plugin manager's lifecycle.
const LIFECYCLE: &[&str] = &[
    "install",
    "enable",
    "enable_reviewed",
    "approve",
    "reject",
    "disable",
    "uninstall",
    "activate",
    "rollback",
    "revoke_key",
    "recover_version",
    "promote_soaked",
    "enforce_probation",
    "in_gate",
];
/// The tables only the gate (through the raw layer) writes.
const TABLES: &[&str] = &[
    "users",
    "roles",
    "user_roles",
    "role_permissions",
    "user_tokens",
    "api_tokens",
    "agents",
    "approval_requests",
    "authority_audit",
    "plugin_ledger",
    "plugin_state",
    "two_step_methods",
    "two_step_recovery_codes",
    "two_step_roles",
];
/// Constants naming those tables.
const TABLE_CONSTANTS: &[&str] = &[
    "AUDIT_TABLE",
    "LEDGER_TABLE",
    "STATE_TABLE",
    "TOKENS_TABLE",
    "AGENTS_TABLE",
    "REQUESTS_TABLE",
    "METHODS_TABLE",
    "RECOVERY_TABLE",
    "ROLES_TABLE",
    "TWO_STEP_METHODS_TABLE",
    "TWO_STEP_RECOVERY_TABLE",
    "TWO_STEP_ROLES_TABLE",
];
/// Statement builders whose argument is a table.
const TABLE_CALLS: &[&str] = &["table", "into_table", "from_table"];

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
            if matches!(
                name.as_str(),
                "target" | "tests" | "node_modules" | "fuzz" | ".git" | "benches"
            ) {
                continue;
            }
            rust_files(&path, out);
        } else if name.ends_with(".rs") && name != "testing.rs" {
            out.push(path);
        }
    }
}

/// Whether `attrs` make an item test-only.
fn test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if attr.path().is_ident("test") {
            return true;
        }
        if !attr.path().is_ident("cfg") {
            return false;
        }
        let tokens = attr
            .meta
            .require_list()
            .map(|list| list.tokens.to_string())
            .unwrap_or_default();
        tokens == "test" || (tokens.contains("test") && !tokens.contains("not"))
    })
}

/// Token text of a syntax node, spaces removed (for substring checks).
fn text(tokens: &impl quote::ToTokens) -> String {
    tokens.to_token_stream().to_string().replace(' ', "")
}

fn line(node: &impl Spanned) -> usize {
    node.span().start().line
}

fn sql_writes_table(sql: &str) -> Option<&'static str> {
    let normalized: String = sql
        .chars()
        .map(|c| match c {
            '"' | '`' | '(' | ')' | ',' | ';' => ' ',
            other => other.to_ascii_lowercase(),
        })
        .collect();
    let words: Vec<&str> = normalized.split_whitespace().collect();
    for window in words.windows(3) {
        for table in TABLES {
            let hit = matches!(window, ["insert", "into", t] | ["delete", "from", t] if t == table)
                || matches!(window, ["update", t, _] if t == table)
                || matches!(window, ["truncate", t, _] | [_, "truncate", t] if t == table);
            if hit {
                return Some(table);
            }
        }
    }
    None
}

#[derive(Default)]
struct Scanner {
    found: Vec<(usize, String)>,
    /// Names bound to a witness in the function being walked.
    witnesses: BTreeSet<String>,
}

impl Scanner {
    fn flag(&mut self, line: usize, what: impl Into<String>) {
        self.found.push((line, what.into()));
    }

    fn mentions_witness(&self, expr: &syn::Expr) -> bool {
        // `FileServer::serve_authorized` sends a file whose access was decided: no witness.
        let text = text(expr).replace("serve_authorized(", "(");
        text.contains("witness")
            || text.contains("authorized")
            || text.contains("Authorized")
            || self
                .witnesses
                .iter()
                .any(|name| text == *name || text == format!("&{name}"))
    }

    fn check_table_arg(
        &mut self,
        callee: &str,
        args: &syn::punctuated::Punctuated<syn::Expr, syn::Token![,]>,
    ) {
        if !TABLE_CALLS.contains(&callee) {
            return;
        }
        for arg in args {
            let arg_text = text(arg);
            if TABLE_CONSTANTS.iter().any(|c| arg_text.ends_with(c)) {
                self.flag(line(arg), format!("writes `{arg_text}`"));
            }
        }
    }

    fn walk_macro(&mut self, mac: &syn::Macro) {
        use syn::parse::Parser;
        let parser = syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
        if let Ok(exprs) = parser.parse2(mac.tokens.clone()) {
            for expr in &exprs {
                self.visit_expr(expr);
            }
        }
    }
}

impl<'ast> Visit<'ast> for Scanner {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attrs = match item {
            syn::Item::Fn(item) => &item.attrs,
            syn::Item::Mod(item) => &item.attrs,
            syn::Item::Impl(item) => &item.attrs,
            syn::Item::Const(item) => &item.attrs,
            syn::Item::Static(item) => &item.attrs,
            syn::Item::Struct(item) => &item.attrs,
            syn::Item::Enum(item) => &item.attrs,
            syn::Item::Use(item) => &item.attrs,
            syn::Item::Trait(item) => &item.attrs,
            _ => return visit::visit_item(self, item),
        };
        if test_only(attrs) {
            return;
        }
        if let syn::Item::Const(syn::ItemConst { expr, .. })
        | syn::Item::Static(syn::ItemStatic { expr, .. }) = item
            && let syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(value),
                ..
            }) = &**expr
            && TABLES.contains(&value.value().as_str())
        {
            self.flag(line(value), format!("names table `{}`", value.value()));
        }
        visit::visit_item(self, item);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if test_only(&item.attrs) {
            return;
        }
        let saved = std::mem::take(&mut self.witnesses);
        self.collect_params(&item.sig);
        visit::visit_impl_item_fn(self, item);
        self.witnesses = saved;
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        let saved = std::mem::take(&mut self.witnesses);
        self.collect_params(&item.sig);
        visit::visit_item_fn(self, item);
        self.witnesses = saved;
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if let (syn::Pat::Ident(name), Some(init)) = (&local.pat, &local.init)
            && self.mentions_witness(&init.expr)
        {
            self.witnesses.insert(name.ident.to_string());
        }
        visit::visit_local(self, local);
    }

    fn visit_type_path(&mut self, path: &'ast syn::TypePath) {
        if let Some(last) = path.path.segments.last()
            && (last.ident == "Authorized" || last.ident == "GateMint")
        {
            self.flag(line(path), format!("handles a witness (`{}`)", last.ident));
        }
        visit::visit_type_path(self, path);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let name = call.method.to_string();
        let receiver = text(&*call.receiver);
        let at = line(&call.method);
        if DISTINCTIVE.contains(&name.as_str()) || name == "witness" {
            self.flag(at, format!("calls `{name}`"));
        } else if GENERIC.contains(&name.as_str())
            && (receiver.ends_with("users")
                || receiver.ends_with("roles")
                || call.args.iter().any(|arg| self.mentions_witness(arg)))
        {
            self.flag(at, format!("calls `{name}` of the raw layer"));
        } else if LIFECYCLE.contains(&name.as_str())
            && (receiver.contains("plugins") || receiver.contains("manager"))
        {
            self.flag(at, format!("changes a plugin (`{name}`) outside the gate"));
        }
        self.check_table_arg(&name, &call.args);
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        let callee = text(&*call.func);
        let last = callee.rsplit("::").next().unwrap_or_default().to_owned();
        let ufcs = (callee.contains("Service::") || callee.contains("Store::"))
            && !callee.contains("governance::");
        if (ufcs && DISTINCTIVE.contains(&last.as_str()))
            || callee.ends_with("testing::authorized")
            || ((callee.contains("UserService::") || callee.contains("RoleService::"))
                && GENERIC.contains(&last.as_str()))
            || call.args.iter().any(|arg| self.mentions_witness(arg))
        {
            self.flag(line(&*call.func), format!("calls `{callee}`"));
        }
        if callee.ends_with("Alias::new") {
            for arg in &call.args {
                if let syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(value),
                    ..
                }) = arg
                    && TABLES.contains(&value.value().as_str())
                {
                    self.flag(line(value), format!("names table `{}`", value.value()));
                }
            }
        }
        self.check_table_arg(&last, &call.args);
        visit::visit_expr_call(self, call);
    }

    fn visit_lit_str(&mut self, lit: &'ast syn::LitStr) {
        if let Some(table) = sql_writes_table(&lit.value()) {
            self.flag(line(lit), format!("writes `{table}` in SQL"));
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.walk_macro(mac);
        visit::visit_macro(self, mac);
    }
}

impl Scanner {
    fn collect_params(&mut self, sig: &syn::Signature) {
        for input in &sig.inputs {
            if let syn::FnArg::Typed(typed) = input
                && text(&*typed.ty).contains("Authorized")
                && let syn::Pat::Ident(name) = &*typed.pat
            {
                self.witnesses.insert(name.ident.to_string());
            }
        }
    }
}

/// Every place in `source` that writes authority, as `(line, what)`.
fn writes(source: &str) -> Vec<(usize, String)> {
    let file = syn::parse_file(source).unwrap_or_else(|error| panic!("unparsable source: {error}"));
    let mut scanner = Scanner::default();
    scanner.visit_file(&file);
    let mut found = scanner.found;
    found.sort();
    found.dedup();
    found
}

/// Whether `path` (relative, with `/`) may write authority.
fn allowed(path: &str) -> bool {
    path.starts_with(GATE) || RAW_LAYERS.iter().any(|layer| path.starts_with(layer))
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[test]
fn only_the_gate_writes_authority() {
    let root = workspace();
    let mut files = Vec::new();
    for dir in ["crates", "xtask", "sdk", "examples"] {
        rust_files(&root.join(dir), &mut files);
    }
    assert!(
        files.len() > 50,
        "the scan must see the workspace ({} files)",
        files.len()
    );
    let mut bypasses = Vec::new();
    let mut gate_writes = 0;
    for path in &files {
        let name = relative(&root, path);
        let source = std::fs::read_to_string(path).expect("readable source");
        let found = writes(&source);
        if name.starts_with(GATE) {
            gate_writes += found.len();
        }
        if !allowed(&name) {
            bypasses.extend(
                found
                    .into_iter()
                    .map(|(line, what)| format!("{name}:{line} {what}")),
            );
        }
    }
    assert!(
        bypasses.is_empty(),
        "authority written outside the gate (route it through corlith_kernel::governance \
         and register it in WRITERS):\n{}",
        bypasses.join("\n")
    );
    assert!(gate_writes > 10, "the scan must see the gate's own writes");
}

/// The scanner itself: it finds each kind of write, ignores comments and unit tests.
#[test]
fn the_scanner_sees_every_kind_of_write() {
    let source = "fn a(ctx: &C) {\n    ctx.roles.grant(\"r\", \"p\");\n    \
                  db.execute(Query::update().table(AUDIT_TABLE));\n    \
                  // ctx.users.delete(id) in a comment\n    \
                  sql(\"DELETE FROM user_roles WHERE 1\");\n    \
                  config.import_from_dir(dir);\n    \
                  ctx.plugins.manager().enable_reviewed(id, g, d);\n}\n#[cfg(test)]\nmod tests {\n    \
                  fn t() { ctx.users.set_password(id, \"x\"); }\n}\n";
    let found = writes(source);
    let lines: Vec<usize> = found.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [2, 3, 5, 6, 7], "{found:?}");
    assert!(allowed("crates/corlith-kernel/src/governance/mod.rs"));
    assert!(allowed("crates/corlith-auth/src/user.rs"));
    assert!(!allowed("crates/corlith-kernel/src/system.rs"));
    assert!(!allowed("crates/corlith-cli/src/role.rs"));
    assert_eq!(
        sql_writes_table("INSERT INTO `users` (id) VALUES (1)"),
        Some("users")
    );
    assert_eq!(sql_writes_table("SELECT * FROM users"), None);
}

/// Sending a file is no authority write; what is written beside it is still found.
#[test]
fn a_served_file_is_no_witness() {
    let source = "async fn a(s: &S, ctx: &C) {\n    \
                  let sent = s.serve_authorized(file, method, &headers).await;\n    \
                  told(ctx, sent);\n    \
                  let key = gate.authorized();\n    \
                  write(ctx, key);\n    \
                  write(ctx, s.serve_authorized(gate.witness()));\n}\n";
    let lines: Vec<usize> = writes(source).iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [5, 6, 6], "{:?}", writes(source));
}

/// Seventh review X8: the self-service requests (sign-up and reset, run by the mail worker)
/// and the pruning of sign-ups are raw writers the scan names, so calling them anywhere but
/// the gate is caught; calling the gate's own entry points is not.
#[test]
fn x8_self_service_writers_are_named() {
    let source = "fn job(users: &UserService, flows: &F) {\n    \
                  users.start_registration(gate, sign_up, None);\n    \
                  users.start_password_reset(gate, email, None);\n    \
                  users.prune_sign_ups(gate);\n    \
                  governance::start_registration(&gov, sign_up);\n    \
                  flows.request_registration(sign_up);\n}\n";
    let found = writes(source);
    let lines: Vec<usize> = found.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [2, 3, 4], "{found:?}");
    let gate = std::fs::read_to_string(workspace().join(GATE).join("mod.rs")).expect("gate");
    for writer in [
        "governance::start_registration",
        "governance::start_password_reset",
        "governance::prune_sign_ups",
    ] {
        assert!(
            gate.contains(&format!("\"{writer}")),
            "{writer} is registered"
        );
    }
}

/// The structural half of the guard: a raw mutator does not compile without a witness,
/// and the gate names its mint in one place (it is made by the application builder).
#[test]
fn raw_mutators_need_the_gates_witness() {
    let gate = std::fs::read_to_string(workspace().join(GATE).join("mod.rs")).expect("gate");
    assert!(
        gate.contains("mint: Arc<GateMint>"),
        "the gate owns its mint"
    );
    assert!(!gate.contains("static MINT"), "no process-wide mint");
}

/// Fourth review F8 exploit: the call shapes a substring scan misses — a UFCS call, a
/// renamed binding, a call split over lines, a table named through `Alias::new` or a
/// constant, and production code after a `#[cfg(test)]` module — are each found.
#[test]
fn f8_the_scanner_sees_every_call_shape() {
    let source = r#"fn a(svc: &UserService, ctx: &C, w: &Authorized) {
    UserService::set_password(svc, w, id, "x");
    let r = &ctx.roles;
    r.grant(w, "editor", "p");
    ctx.roles
        .revoke
        (w, "editor", "p");
    db.execute(Query::insert().into_table(Alias::new("users")));
    db.execute(Query::update().table(USERS));
}
const USERS: &str = "users";
#[cfg(test)]
mod tests {
    fn t() { ctx.users.set_password(w, id, "x"); }
}
fn after_the_tests(ctx: &C, w: &Authorized) {
    ctx.users.delete(w, id);
}
"#;
    let found: BTreeSet<usize> = writes(source).into_iter().map(|(line, _)| line).collect();
    for (line, shape) in [
        (2, "UFCS call"),
        (4, "renamed binding"),
        (6, "call split over lines"),
        (8, "Alias::new table name"),
        (11, "table-name constant"),
        (17, "production code after a #[cfg(test)] module"),
    ] {
        assert!(
            found.contains(&line),
            "F8: the tripwire misses a {shape} (line {line}); found {found:?}"
        );
    }
    assert!(
        !found.contains(&14),
        "unit tests are not production code: {found:?}"
    );
}
