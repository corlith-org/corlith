//! Every gate entry point that takes an acting account (`&Actor`) is either held to a step-up
//! or listed here as exempt, with why (seventeenth review H3). A new entry point fails this
//! test until someone classifies it, so the next privileged change cannot be forgotten.

use std::path::{Path, PathBuf};

/// How a listed entry point is held.
enum Rule {
    /// It calls one of [`GATES`]: the session's step-up window, or the password (and the code
    /// while the account has an authenticator) in the request itself.
    Gated,
    /// It needs none, for the reason given.
    Exempt(&'static str),
}

use Rule::{Exempt, Gated};

/// What counts as a step-up in an entry point's body.
const GATES: [&str; 6] = [
    "require_step_up(",
    "require_second_factor(",
    "removal_authority(",
    "run_account_action(",
    "step_up(ctx, actor",
    "update_overrides(ctx, actor",
];

const CONTENT: &str = "content or site configuration: the session's permission is the design \
                       (seventeenth review, part 3)";
const REDUCES: &str = "only takes something away (a revocation, a cancellation)";
const READ: &str = "reads; changes nothing";

/// Every `pub async fn` under `src/` with an `&Actor` parameter, by file and name.
const ENTRY_POINTS: &[(&str, &str, Rule)] = &[
    ("bundle_rename.rs", "rename_bundle", Exempt(CONTENT)),
    ("cards.rs", "save_settings", Exempt(CONTENT)),
    ("cards.rs", "save", Gated),
    ("config_transfer.rs", "export_documents", Exempt(READ)),
    ("config_transfer.rs", "export_archive", Exempt(READ)),
    ("config_transfer.rs", "export_to_dir", Exempt(READ)),
    ("display.rs", "save_presentation", Exempt(CONTENT)),
    ("display.rs", "save_entry_form", Exempt(CONTENT)),
    ("display.rs", "reset_document", Exempt(CONTENT)),
    ("listings.rs", "save", Exempt(CONTENT)),
    ("listings.rs", "delete", Exempt(CONTENT)),
    ("search.rs", "save_settings", Exempt(CONTENT)),
    ("search.rs", "enqueue_rebuild", Exempt(CONTENT)),
    ("search.rs", "rebuild_as", Exempt(CONTENT)),
    ("terms.rs", "create_set", Exempt(CONTENT)),
    ("text.rs", "save_format", Exempt(CONTENT)),
    (
        "two_step.rs",
        "begin",
        Exempt("the sign-in itself: the password and the code are what it takes"),
    ),
    (
        "two_step.rs",
        "confirm",
        Exempt("the sign-in itself: the password and the code are what it takes"),
    ),
    ("two_step.rs", "cancel", Exempt(REDUCES)),
    (
        "two_step.rs",
        "replace_recovery_codes",
        Exempt("the sign-in's enrolment, before any session exists: its own proof is the input"),
    ),
    (
        "two_step.rs",
        "remove",
        Exempt("the sign-in's enrolment, before any session exists: its own proof is the input"),
    ),
    ("editorial/mod.rs", "save_settings", Exempt(CONTENT)),
    ("editorial/schedule.rs", "set", Exempt(CONTENT)),
    ("governance/api_tokens.rs", "create", Gated),
    ("governance/api_tokens.rs", "revoke", Exempt(REDUCES)),
    ("governance/api_tokens.rs", "administers", Exempt(READ)),
    ("governance/mod.rs", "reset_site_key", Gated),
    (
        "governance/mod.rs",
        "run_job_action",
        Exempt("job operations (retry, cancel, purge) change no authority or credential"),
    ),
    ("governance/mod.rs", "run_cache_action", Exempt(CONTENT)),
    (
        "governance/mod.rs",
        "run_mail_action",
        Exempt("mail suppression changes no authority or credential"),
    ),
    (
        "governance/mod.rs",
        "run_user_action",
        Exempt("resends a link to the account's own address; changes no authority or credential"),
    ),
    ("governance/mod.rs", "run_account_action", Gated),
    ("governance/mod.rs", "run_media_action", Exempt(CONTENT)),
    ("governance/mod.rs", "create_user", Gated),
    ("governance/mod.rs", "update_user", Gated),
    ("governance/mod.rs", "set_user_status", Gated),
    ("governance/mod.rs", "set_password", Gated),
    ("governance/mod.rs", "delete_user", Gated),
    ("governance/mod.rs", "save_grants", Gated),
    ("governance/mod.rs", "grant", Gated),
    (
        "governance/mod.rs",
        "revoke_forbidden_grants",
        Exempt(REDUCES),
    ),
    ("governance/mod.rs", "create_role", Gated),
    ("governance/mod.rs", "create_role_with_grants", Gated),
    ("governance/mod.rs", "update_role", Gated),
    ("governance/mod.rs", "update_role_with", Gated),
    ("governance/mod.rs", "delete_role", Gated),
    ("governance/mod.rs", "authority_now", Exempt(READ)),
    ("governance/mod.rs", "import_config", Gated),
    ("governance/plugins.rs", "install", Gated),
    ("governance/plugins.rs", "enable", Gated),
    ("governance/plugins.rs", "approve", Gated),
    ("governance/plugins.rs", "reject", Gated),
    ("governance/plugins.rs", "disable", Gated),
    ("governance/plugins.rs", "uninstall", Gated),
    ("governance/plugins.rs", "recover_version", Gated),
    ("governance/plugins.rs", "activate", Gated),
    ("governance/plugins.rs", "rollback", Gated),
    ("governance/plugins.rs", "save_settings", Gated),
    ("governance/plugins.rs", "revoke_publisher_key", Gated),
    ("governance/plugins.rs", "adopt_ledger", Gated),
    (
        "governance/two_step.rs",
        "require_second_factor",
        Exempt("a check other entry points call, not a change"),
    ),
    ("governance/two_step.rs", "step_up", Gated),
    ("governance/two_step.rs", "start", Gated),
    ("governance/two_step.rs", "confirm", Gated),
    ("governance/two_step.rs", "cancel", Exempt(REDUCES)),
    ("governance/two_step.rs", "replace_recovery_codes", Gated),
    ("governance/two_step.rs", "remove", Gated),
    ("governance/two_step.rs", "reset", Gated),
    ("governance/two_step.rs", "issue_enrolment_code", Gated),
    (
        "governance/two_step.rs",
        "second_step_failed",
        Exempt("records a failed second step; changes nothing"),
    ),
    (
        "language/configuration.rs",
        "save",
        Exempt("configuration translation: the same class as menus and placements"),
    ),
    ("language/interface.rs", "save_overrides", Gated),
    ("language/interface.rs", "change_override", Gated),
    ("language/mod.rs", "save_settings", Exempt(CONTENT)),
    ("paths/changes.rs", "set_alias", Exempt(CONTENT)),
    ("paths/changes.rs", "delete_alias", Exempt(CONTENT)),
    ("paths/changes.rs", "save_redirect", Exempt(CONTENT)),
    ("paths/changes.rs", "delete_redirect", Exempt(CONTENT)),
    ("paths/changes.rs", "prune_redirects", Exempt(CONTENT)),
    ("paths/changes.rs", "save_pattern", Exempt(CONTENT)),
    ("paths/changes.rs", "save_settings", Exempt(CONTENT)),
    ("paths/changes.rs", "create_menu", Exempt(CONTENT)),
    ("paths/changes.rs", "save_menu", Exempt(CONTENT)),
    ("paths/changes.rs", "delete_menu", Exempt(CONTENT)),
    ("paths/changes.rs", "enqueue_regenerate", Exempt(CONTENT)),
    ("stages/config.rs", "save", Exempt(CONTENT)),
    ("stages/config.rs", "delete", Exempt(CONTENT)),
    ("themes/changes.rs", "use_theme", Exempt(CONTENT)),
    ("themes/changes.rs", "save_settings", Exempt(CONTENT)),
    ("themes/placements.rs", "save", Exempt(CONTENT)),
];

/// The Rust files under `dir`, by path relative to `root` with `/` separators.
fn sources(root: &Path, dir: &Path, found: &mut Vec<(String, PathBuf)>) {
    for entry in std::fs::read_dir(dir).expect("reads the source directory") {
        let path = entry.expect("reads an entry").path();
        if path.is_dir() {
            sources(root, &path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let relative = path
                .strip_prefix(root)
                .expect("under the root")
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            found.push((relative, path));
        }
    }
}

/// Every `pub async fn` at the start of a line whose signature takes an `&Actor`: its name and
/// body (to the next closing brace at the margin).
fn entry_points(source: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut rest = source;
    while let Some(at) = rest.find("\npub async fn ") {
        let after = &rest[at + "\npub async fn ".len()..];
        let name: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        // The body opens at the first brace ending a line (after a `where` clause, at the
        // margin) and closes at the next brace at the margin.
        let signature_end = after.find("{\n").unwrap_or(after.len());
        let signature = &after[..signature_end];
        let body_end = after
            .find("\n}\n")
            .unwrap_or(after.len())
            .max(signature_end);
        if signature.contains("&Actor") {
            found.push((name, after[signature_end..body_end].to_owned()));
        }
        rest = after;
    }
    found
}

#[test]
fn every_privileged_entry_point_is_held_to_a_step_up_or_listed_as_exempt() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &root, &mut files);
    let mut seen = Vec::new();
    let mut problems = Vec::new();
    for (file, path) in files {
        let source = std::fs::read_to_string(&path).expect("reads a source file");
        for (name, body) in entry_points(&source) {
            seen.push((file.clone(), name.clone()));
            match ENTRY_POINTS
                .iter()
                .find(|(listed, function, _)| *listed == file && *function == name)
            {
                None => problems.push(format!(
                    "{file}: `{name}` takes an actor but is not classified here: gate it \
                     (`require_step_up`) or list it as exempt with the reason"
                )),
                Some((_, _, Gated)) if !GATES.iter().any(|gate| body.contains(gate)) => {
                    problems.push(format!(
                        "{file}: `{name}` is listed as gated but calls no step-up"
                    ));
                }
                Some((_, _, Exempt(reason))) if reason.trim().is_empty() => {
                    problems.push(format!("{file}: `{name}` is exempt without a reason"));
                }
                Some(_) => {}
            }
        }
    }
    for (file, name, _) in ENTRY_POINTS {
        if !seen.iter().any(|(f, n)| f == file && n == name) {
            problems.push(format!("{file}: `{name}` is listed but no longer exists"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_reader_finds_entry_points_and_their_bodies() {
    let source = "\npub async fn gated(ctx: &AppContext, actor: &Actor) -> Result<()> {\n    require_step_up(actor)?;\n}\n\npub async fn other(ctx: &AppContext) -> Result<()> {\n    x\n}\n";
    let found = entry_points(source);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, "gated");
    assert!(found[0].1.contains("require_step_up("));
}
