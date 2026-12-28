//! Every function of the server crates that takes an acting account (an `Actor`, by reference
//! or by value, at any visibility, synchronous or not, free or a method) is either held to a
//! step-up or listed here as exempt, with why (seventeenth review H3, nineteenth review K1). A
//! new one fails this test until someone classifies it, so the next privileged change cannot
//! be forgotten.
//!
//! "Held" is checked on the syntax tree (`syn`), not on text: the body must call a gate (or a
//! function this table holds) as a statement of its own block — not inside a condition, a
//! loop, a closure or a comment — with its refusal propagated (`?`, `return`, or the body's
//! value), and no statement before that call may write anything.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use syn::visit::{self, Visit};

/// How a listed function is held.
enum Rule {
    /// It is a gate: it refuses unless the actor proves itself, as the reason says.
    Gate(&'static str),
    /// Before it writes anything, and whatever path it takes, it calls a gate or a function
    /// listed as held.
    Held,
    /// Held as [`Held`] when the condition (the text of an `if` with no `else`, spaces
    /// removed) holds; the reason says why nothing needs it otherwise.
    HeldWhen(&'static str, &'static str),
    /// A private helper: called only by the functions named (by key), each held, and only
    /// after its gate.
    After(&'static [&'static str]),
    /// It needs none, for the reason given.
    Exempt(&'static str),
}

use Rule::{After, Exempt, Gate, Held, HeldWhen};

const CONTENT: &str = "content or site configuration: the session's permission is the design \
                       (seventeenth review, part 3)";
const REDUCES: &str = "only takes something away (a revocation, a cancellation)";
const READ: &str = "reads; changes nothing";
const AUDIT: &str = "records who acted (audit, notice or event); changes no authority";
const COUNTS: &str = "takes from the acting agent's own budget; changes no authority";
const CHECK: &str = "an authority check other functions call; changes nothing";

/// Every function with an `Actor` parameter, by file (crate directory without `corlith-`,
/// then the path under `src/`) and name (`Type::name` for a method).
const ENTRY_POINTS: &[(&str, &str, Rule)] = &[
    // Structure.
    (
        "kernel/access.rs",
        "EntityAccess::create_subtype",
        Exempt(CONTENT),
    ),
    (
        "kernel/access.rs",
        "EntityAccess::create_presented",
        Exempt(CONTENT),
    ),
    (
        "kernel/access.rs",
        "EntityAccess::update_subtype",
        Exempt(CONTENT),
    ),
    (
        "kernel/access.rs",
        "EntityAccess::update_subtype_over",
        Exempt(CONTENT),
    ),
    (
        "kernel/access.rs",
        "EntityAccess::change_subtype",
        Exempt(CONTENT),
    ),
    (
        "kernel/access.rs",
        "EntityAccess::delete_subtype",
        Exempt(CONTENT),
    ),
    (
        "kernel/subtype_rename.rs",
        "rename_subtype",
        Exempt(CONTENT),
    ),
    ("kernel/subtype_rename.rs", "rename_locked", Exempt(CONTENT)),
    ("kernel/display.rs", "write", Exempt(CONTENT)),
    ("kernel/display.rs", "save_presentation", Exempt(CONTENT)),
    ("kernel/display.rs", "save_entry_form", Exempt(CONTENT)),
    ("kernel/display.rs", "reset_document", Exempt(CONTENT)),
    ("kernel/terms.rs", "create_set", Exempt(CONTENT)),
    // One content type and how it is shown, by `change_subtype`.
    ("kernel/system.rs", "add_designed_page", Exempt(CONTENT)),
    ("kernel/system.rs", "add_subtype", Exempt(CONTENT)),
    // A format that allowed active markup would be authority over every page; formats
    // cannot (seventeenth review, part 3), so a format is content.
    ("kernel/text.rs", "save_format", Exempt(CONTENT)),
    // Account cards.
    ("kernel/cards.rs", "save_settings", Exempt(CONTENT)),
    // Someone else's card is a people change, through `run_account_action`; one's own is
    // the session's own content.
    ("kernel/cards.rs", "save", Exempt(CONTENT)),
    // A card's translation is written and deleted by the same rules as the card.
    ("kernel/cards.rs", "save_translation", Exempt(CONTENT)),
    ("kernel/cards.rs", "delete_translation", Exempt(CONTENT)),
    // Which of the known outside services films play from: site configuration, off at once.
    ("kernel/films.rs", "save", Exempt(CONTENT)),
    // Which smaller copies of pictures the site makes: as content, within the bounds on each.
    ("kernel/renditions.rs", "change", Exempt(CONTENT)),
    ("kernel/renditions.rs", "change_over", Exempt(CONTENT)),
    ("kernel/renditions.rs", "change_in", Exempt(CONTENT)),
    // Configuration transfer.
    (
        "kernel/config_transfer.rs",
        "export_documents",
        Exempt(READ),
    ),
    ("kernel/config_transfer.rs", "export_files", Exempt(READ)),
    ("kernel/config_transfer.rs", "export_archive", Exempt(READ)),
    ("kernel/config_transfer.rs", "export_to_dir", Exempt(READ)),
    // Editorial.
    ("kernel/editorial/mod.rs", "save_settings", Exempt(CONTENT)),
    ("kernel/editorial/schedule.rs", "set", Exempt(CONTENT)),
    ("kernel/editorial/schedule.rs", "record", Exempt(AUDIT)),
    ("kernel/editorial/schedule.rs", "record_with", Exempt(AUDIT)),
    (
        "kernel/editorial/share.rs",
        "save_settings",
        Exempt(CONTENT),
    ),
    ("kernel/editorial/share.rs", "make", Exempt(CONTENT)),
    ("kernel/editorial/share.rs", "withdraw", Exempt(REDUCES)),
    // One's own links, on the security page; and the deletion that both ways to withdraw share.
    ("kernel/editorial/share.rs", "own", Exempt(READ)),
    ("kernel/editorial/share.rs", "withdraw_own", Exempt(REDUCES)),
    ("kernel/editorial/share.rs", "take_back", Exempt(REDUCES)),
    ("kernel/editorial/share.rs", "take_back_in", Exempt(REDUCES)),
    // One's own address.
    ("kernel/governance/address.rs", "own", Exempt(CHECK)),
    ("kernel/governance/address.rs", "awaited", Exempt(READ)),
    (
        "kernel/governance/address.rs",
        "ask_to_confirm",
        Exempt("sends a link to the account's own address; changes no authority or credential"),
    ),
    (
        "kernel/governance/address.rs",
        "choose_updates",
        Exempt(
            "whether the account itself, in a session, gets update emails at its confirmed address; \
             changes no authority or credential",
        ),
    ),
    ("kernel/governance/address.rs", "ask_to_change", Held),
    (
        "kernel/governance/address.rs",
        "confirm",
        Exempt(
            "the link is made by `ask_to_change`, which is held, and ends when the credentials \
             change; or it confirms the address the account has",
        ),
    ),
    // API tokens.
    ("kernel/governance/api_tokens.rs", "create", Held),
    ("kernel/governance/api_tokens.rs", "create_for_agent", Held),
    (
        "kernel/governance/api_tokens.rs",
        "make",
        After(&[
            "kernel/governance/api_tokens.rs::create",
            "kernel/governance/api_tokens.rs::create_for_agent",
        ]),
    ),
    ("kernel/governance/api_tokens.rs", "revoke", Exempt(REDUCES)),
    (
        "kernel/governance/api_tokens.rs",
        "administers",
        Exempt(READ),
    ),
    // Agents.
    ("kernel/governance/agents.rs", "create", Held),
    ("kernel/governance/agents.rs", "set_budgets", Held),
    ("kernel/governance/agents.rs", "create_token", Held),
    ("kernel/governance/agents.rs", "resume", Held),
    ("kernel/governance/agents.rs", "resume_all", Held),
    ("kernel/governance/agents.rs", "delete", Held),
    ("kernel/governance/agents.rs", "pause", Exempt(REDUCES)),
    ("kernel/governance/agents.rs", "pause_all", Exempt(REDUCES)),
    (
        "kernel/governance/agents.rs",
        "change",
        Exempt("hands the change to the function of this file that holds its rules"),
    ),
    ("kernel/governance/agents.rs", "refuse_agent", Exempt(CHECK)),
    ("kernel/governance/agents.rs", "may_read", Exempt(CHECK)),
    (
        "kernel/governance/accounts.rs",
        "addresses_for",
        Exempt(CHECK),
    ),
    ("kernel/governance/agents.rs", "manages", Exempt(CHECK)),
    ("kernel/governance/agents.rs", "token_holder", Exempt(CHECK)),
    ("kernel/governance/agents.rs", "admit_call", Exempt(COUNTS)),
    (
        "kernel/governance/agents.rs",
        "count_change",
        Exempt(COUNTS),
    ),
    (
        "kernel/governance/agents.rs",
        "Purse::spend",
        Exempt(COUNTS),
    ),
    (
        "kernel/governance/agents.rs",
        "Purse::charge",
        Exempt(COUNTS),
    ),
    ("kernel/governance/agents.rs", "Purse::tell", Exempt(AUDIT)),
    // The approval inbox. An approval lends nothing: the approver makes the call themselves, and
    // the asked tool's own function asks for the step-up wherever it takes one.
    ("kernel/governance/approvals.rs", "enable", Held),
    ("kernel/governance/approvals.rs", "disable", Exempt(REDUCES)),
    (
        "kernel/governance/approvals.rs",
        "ask",
        Exempt("stores what waits for a person; nothing runs"),
    ),
    (
        "kernel/governance/approvals.rs",
        "approve",
        Exempt(
            "runs the approver's own call through the executor, whose functions are held \
             themselves; no tool that changes authority can be asked for",
        ),
    ),
    ("kernel/governance/approvals.rs", "refuse", Exempt(REDUCES)),
    ("kernel/governance/approvals.rs", "outcome", Exempt(AUDIT)),
    ("kernel/governance/approvals.rs", "own", Exempt(READ)),
    ("kernel/governance/approvals.rs", "list", Exempt(READ)),
    ("kernel/governance/approvals.rs", "undecided", Exempt(READ)),
    ("kernel/governance/approvals.rs", "person", Exempt(CHECK)),
    ("kernel/governance/approvals.rs", "Asker::of", Exempt(CHECK)),
    // Undo.
    ("kernel/governance/undo.rs", "carry_out", Held),
    // The gate.
    (
        "kernel/governance/audit.rs",
        "GovernanceLock::record",
        Exempt(AUDIT),
    ),
    (
        "kernel/governance/audit.rs",
        "GovernanceLock::write_record",
        Exempt(AUDIT),
    ),
    (
        "kernel/governance/mod.rs",
        "RecordLock::record",
        Exempt(AUDIT),
    ),
    (
        "kernel/governance/mod.rs",
        "RecordLock::credential",
        Exempt(READ),
    ),
    (
        "kernel/governance/mod.rs",
        "require_step_up",
        Gate("the session's step-up window; refuses an unstated origin and a token"),
    ),
    (
        "kernel/governance/mod.rs",
        "GovernanceLock::require",
        Exempt(CHECK),
    ),
    (
        "kernel/governance/mod.rs",
        "FailureDetails::admit",
        Exempt(AUDIT),
    ),
    (
        "kernel/governance/mod.rs",
        "Governance::admit_failure_detail",
        Exempt(AUDIT),
    ),
    ("kernel/governance/mod.rs", "authority", Exempt(CHECK)),
    ("kernel/governance/mod.rs", "authority_now", Exempt(READ)),
    // A tool's dry run: what `run_action` checks under the lock, read now (ARCHITECTURE "Tools").
    ("kernel/governance/mod.rs", "require_now", Exempt(CHECK)),
    // The actor of the API request in progress, set for the request's handling (thirty-eighth
    // review AE6): it changes nothing.
    (
        "kernel/governance/mod.rs",
        "acting_for_request",
        Exempt("sets which actor the request in progress is; changes nothing"),
    ),
    (
        "kernel/governance/mod.rs",
        "account_is_admin",
        Exempt(CHECK),
    ),
    ("kernel/governance/mod.rs", "guard_account", Exempt(CHECK)),
    (
        "kernel/governance/mod.rs",
        "prepare_password",
        Exempt("hashes a password before the lock; writes nothing"),
    ),
    (
        "kernel/governance/mod.rs",
        "run_action",
        Exempt("the shared runner of job, cache, mail, user and media actions, each listed"),
    ),
    // Records a failure under a lock its caller took after its own checks.
    ("kernel/governance/mod.rs", "record_failure", Exempt(AUDIT)),
    ("kernel/governance/mod.rs", "reset_site_key", Held),
    // Thirty-fourth review AA10: the recovery after a rollback, as the operator.
    ("kernel/file_uses.rs", "mark_recorded_for_this_code", Held),
    (
        "kernel/governance/mod.rs",
        "run_job_action",
        Exempt("job operations (retry, cancel, purge) change no authority or credential"),
    ),
    (
        "kernel/governance/mod.rs",
        "run_cache_action",
        Exempt(CONTENT),
    ),
    (
        "kernel/governance/mod.rs",
        "run_mail_action",
        Exempt("mail suppression and own senders change no authority or credential"),
    ),
    (
        "kernel/governance/mod.rs",
        "run_user_action",
        Exempt("resends a link to the account's own address; changes no authority or credential"),
    ),
    ("kernel/governance/mod.rs", "run_account_action", Held),
    (
        "kernel/governance/mod.rs",
        "run_media_action",
        Exempt(CONTENT),
    ),
    ("kernel/governance/mod.rs", "run_personal_action", Held),
    ("kernel/plugin_personal.rs", "export", Held),
    ("kernel/plugin_personal.rs", "erase", Held),
    ("kernel/plugin_personal.rs", "erase_within", Held),
    // The site assistant.
    ("kernel/site_assistant/personal.rs", "export", Held),
    ("kernel/site_assistant/personal.rs", "erase", Held),
    ("kernel/site_assistant/mod.rs", "record", Exempt(AUDIT)),
    ("kernel/site_assistant/mod.rs", "account_of", Exempt(READ)),
    // Maintenance mode and deploys.
    ("kernel/governance/operations.rs", "maintenance_on", Held),
    ("kernel/governance/operations.rs", "maintenance_off", Held),
    ("kernel/governance/operations.rs", "begin_deploy", Held),
    ("kernel/governance/operations.rs", "end_deploy", Held),
    ("kernel/governance/operations.rs", "step_done", Held),
    ("kernel/governance/operations.rs", "step_undone", Held),
    (
        "kernel/governance/operations.rs",
        "Stored::set_maintenance",
        After(&[
            "kernel/governance/operations.rs::maintenance_on",
            "kernel/governance/operations.rs::maintenance_off",
            "kernel/governance/operations.rs::begin_deploy",
            "kernel/governance/operations.rs::end_deploy",
        ]),
    ),
    ("kernel/deploy.rs", "run", Held),
    (
        "kernel/deploy.rs",
        "proceed",
        After(&["kernel/deploy.rs::run"]),
    ),
    ("kernel/deploy.rs", "fail", Exempt(AUDIT)),
    ("kernel/deploy.rs", "record_failure", Exempt(AUDIT)),
    (
        "kernel/app.rs",
        "AppBuilder::deploying",
        Exempt("keeps the actor for the build, whose `begin_deploy` is held; writes nothing"),
    ),
    ("kernel/governance/loans.rs", "end", Exempt(REDUCES)),
    ("kernel/governance/loans.rs", "forget", Exempt(REDUCES)),
    ("kernel/governance/loans.rs", "recheck", Exempt(REDUCES)),
    (
        "kernel/governance/mod.rs",
        "record_media_phase",
        Exempt(AUDIT),
    ),
    ("kernel/backup.rs", "record", Exempt(AUDIT)),
    ("kernel/governance/mod.rs", "record_backup", Exempt(AUDIT)),
    ("kernel/governance/mod.rs", "forget_site_keys", Held),
    ("kernel/governance/mod.rs", "replace_site_key", Held),
    ("kernel/governance/operations.rs", "start_backup", Held),
    ("kernel/governance/operations.rs", "pause_queue", Held),
    ("kernel/governance/operations.rs", "resume_queue", Held),
    (
        "kernel/governance/operations.rs",
        "set_paused",
        After(&[
            "kernel/governance/operations.rs::pause_queue",
            "kernel/governance/operations.rs::resume_queue",
        ]),
    ),
    (
        "kernel/governance/two_step.rs",
        "tell_key_reset",
        Exempt(AUDIT),
    ),
    ("kernel/governance/mod.rs", "adopt_preview", Held),
    (
        "kernel/governance/mod.rs",
        "record_promotion",
        Exempt(AUDIT),
    ),
    ("kernel/preview/mod.rs", "operator_only", Exempt(CHECK)),
    ("kernel/preview/mod.rs", "compared", Exempt(READ)),
    ("kernel/preview/mod.rs", "mark", Held),
    ("kernel/preview/state.rs", "documents", Exempt(READ)),
    ("kernel/preview/state.rs", "of", Exempt(READ)),
    ("kernel/governance/mod.rs", "create_user", Held),
    (
        "kernel/governance/mod.rs",
        "create_user_locked",
        After(&[
            "kernel/governance/mod.rs::create_user",
            "kernel/governance/first_run.rs::create_administrator",
        ]),
    ),
    (
        "kernel/governance/first_run.rs",
        "operators_own",
        Gate("refuses everyone but the operator, whose step-up it asks first"),
    ),
    ("kernel/governance/first_run.rs", "begin", Held),
    // The command's own, as the operator, once `begin` has let it.
    ("cli/setup/work.rs", "say_language", Exempt(CONTENT)),
    (
        "kernel/governance/first_run.rs",
        "create_administrator",
        Held,
    ),
    ("kernel/governance/mod.rs", "update_user", Held),
    (
        "kernel/governance/mod.rs",
        "update_user_locked",
        After(&[
            "kernel/governance/mod.rs::update_user",
            "kernel/governance/accounts.rs::change_user_roles",
        ]),
    ),
    ("kernel/governance/accounts.rs", "change_user_roles", Held),
    ("kernel/governance/accounts.rs", "end_sessions", Held),
    (
        "kernel/governance/accounts.rs",
        "whose_sessions",
        Exempt(CHECK),
    ),
    (
        "kernel/governance/accounts.rs",
        "may_see_sessions",
        Exempt(READ),
    ),
    ("kernel/governance/accounts.rs", "issue_sign_in_link", Held),
    (
        "kernel/governance/accounts.rs",
        "rehearse",
        Exempt("a dry run: whatever `carry_out` makes is rolled back at the gate's one commit"),
    ),
    (
        "kernel/governance/accounts.rs",
        "carry_out",
        Exempt("called by `rehearse` alone; it calls the gate's functions, each held itself"),
    ),
    ("kernel/language/exchange.rs", "import", Held),
    (
        "kernel/state.rs",
        "put",
        Exempt("refuses everyone but the operator, of whom no step-up is asked"),
    ),
    ("kernel/governance/mod.rs", "set_user_status", Held),
    ("kernel/governance/mod.rs", "change_user_status", Held),
    ("kernel/governance/mod.rs", "set_password", Held),
    ("kernel/governance/mod.rs", "delete_user", Held),
    ("kernel/governance/mod.rs", "save_grants", Held),
    ("kernel/governance/mod.rs", "grant", Held),
    ("kernel/governance/mod.rs", "change_grants", Held),
    ("kernel/governance/mod.rs", "change_grants_held", Held),
    (
        "kernel/governance/mod.rs",
        "apply_grants",
        After(&[
            "kernel/governance/mod.rs::save_grants",
            "kernel/governance/mod.rs::grant",
            "kernel/governance/mod.rs::change_grants_held",
            "kernel/governance/mod.rs::create_role_with_grants",
        ]),
    ),
    (
        "kernel/governance/mod.rs",
        "revoke_forbidden_grants",
        Exempt(REDUCES),
    ),
    (
        "kernel/governance/mod.rs",
        "revoke_forbidden_locked",
        Exempt(REDUCES),
    ),
    (
        "kernel/governance/mod.rs",
        "GovernanceLock::revoke_retired",
        Exempt(REDUCES),
    ),
    (
        "kernel/governance/mod.rs",
        "GovernanceLock::move_grants",
        Exempt("a subtype rename: the same grants under the subtype's new name, nothing more"),
    ),
    (
        "kernel/governance/mod.rs",
        "create_role_locked",
        After(&[
            "kernel/governance/mod.rs::create_role",
            "kernel/governance/mod.rs::create_role_with_grants",
        ]),
    ),
    ("kernel/governance/mod.rs", "create_role", Held),
    ("kernel/governance/mod.rs", "create_role_with_grants", Held),
    ("kernel/governance/mod.rs", "update_role", Held),
    ("kernel/governance/mod.rs", "update_role_with", Held),
    ("kernel/governance/mod.rs", "delete_role", Held),
    // The import and its dry run ask the same second factor (thirty-eighth review AE5): a token
    // or an unstated origin is refused, and a session needs the password given in the request
    // (the admin's import page and its preview take it) or its step-up; the command line is no
    // account and needs neither.
    ("kernel/governance/mod.rs", "import_config", Held),
    ("kernel/governance/mod.rs", "import_config_in", Held),
    ("kernel/governance/mod.rs", "preview_import", Held),
    ("kernel/governance/mod.rs", "preview_import_in", Held),
    (
        "kernel/governance/mod.rs",
        "check_import",
        After(&[
            "kernel/governance/mod.rs::import_config",
            "kernel/governance/mod.rs::preview_import",
        ]),
    ),
    // Plugins.
    (
        "kernel/governance/plugins.rs",
        "step_up",
        Gate("the password re-entered in the request (an account's actor only)"),
    ),
    (
        "kernel/governance/plugins.rs",
        "plugin_authority",
        Exempt(CHECK),
    ),
    (
        "kernel/governance/plugins.rs",
        "is_plugin_administrator",
        Exempt(READ),
    ),
    (
        "kernel/governance/plugins.rs",
        "authority_to_run",
        Exempt(CHECK),
    ),
    (
        "kernel/governance/plugins.rs",
        "removal_authority",
        Gate(
            "the password and code, but only for a plugin that restricts access: disabling, \
             uninstalling or reconfiguring any other plugin removes no restriction",
        ),
    ),
    (
        "kernel/governance/plugins.rs",
        "removal_recheck",
        Exempt(CHECK),
    ),
    ("kernel/governance/plugins.rs", "install", Held),
    ("kernel/governance/plugins.rs", "install_from", Held),
    ("kernel/governance/browse.rs", "install", Held),
    (
        "kernel/governance/browse.rs",
        "open",
        Exempt("lets the site fetch one public file from the address in its settings"),
    ),
    (
        "kernel/governance/browse.rs",
        "look_daily",
        Exempt("how often that one public file is fetched"),
    ),
    (
        "kernel/governance/browse.rs",
        "decide",
        Exempt(
            "records the two decisions above, for a plugin administrator only; it installs and \
             grants nothing",
        ),
    ),
    ("kernel/governance/plugins.rs", "enable", Held),
    ("kernel/governance/plugins.rs", "approve", Held),
    ("kernel/governance/plugins.rs", "reject", Held),
    ("kernel/governance/plugins.rs", "disable", Held),
    ("kernel/governance/plugins.rs", "uninstall", Held),
    ("kernel/governance/plugins.rs", "recover_version", Held),
    ("kernel/governance/plugins.rs", "activate", Held),
    ("kernel/governance/plugins.rs", "rollback", Held),
    ("kernel/governance/plugins.rs", "save_settings", Held),
    ("kernel/governance/plugins.rs", "save_text_format", Held),
    ("kernel/governance/plugins.rs", "revoke_publisher_key", Held),
    ("kernel/governance/plugins.rs", "adopt_ledger", Held),
    // The content types a plugin brings.
    ("kernel/plugin_content/types.rs", "check", Exempt(CHECK)),
    (
        "kernel/plugin_content/types.rs",
        "make",
        After(&[
            "kernel/governance/plugins.rs::enable",
            "kernel/governance/plugins.rs::approve",
            "kernel/governance/plugins.rs::activate",
        ]),
    ),
    (
        "kernel/plugin_content/types.rs",
        "create",
        Exempt("a private helper of `make`, which runs after the gate of what let the plugin run"),
    ),
    // Two-step sign-in.
    (
        "kernel/governance/two_step.rs",
        "require_second_factor",
        Gate(
            "the session's step-up took a code while the account has an authenticator; a token \
             or an unstated origin is refused",
        ),
    ),
    (
        "kernel/governance/two_step.rs",
        "step_up",
        Gate("the password and, while the account has an authenticator, a code of it"),
    ),
    // Forty-first review AH5: a tool call's proof asked once, before its plan.
    (
        "kernel/governance/two_step.rs",
        "admit_call",
        Exempt(
            "asks `require_second_factor` for a password proof the actor carries and returns the \
             witness of one tool call; changes nothing, and every change of the call is still \
             held by its own gate",
        ),
    ),
    (
        "kernel/governance/two_step.rs",
        "start_at_sign_in",
        Gate("a pending sign-in: its password and enrolment code are proved, no session yet"),
    ),
    (
        "kernel/governance/two_step.rs",
        "confirm_at_sign_in",
        Gate("a pending sign-in: its password and enrolment code are proved, no session yet"),
    ),
    (
        "kernel/governance/two_step.rs",
        "record_recovery_code_used",
        Gate("a pending sign-in that has just used a recovery code"),
    ),
    ("kernel/governance/two_step.rs", "client_ip", Exempt(READ)),
    (
        "kernel/governance/two_step.rs",
        "own_account",
        Exempt(CHECK),
    ),
    (
        "kernel/governance/two_step.rs",
        "may_act_for_others",
        Exempt(CHECK),
    ),
    (
        "kernel/governance/two_step.rs",
        "other_account",
        Exempt(CHECK),
    ),
    ("kernel/governance/two_step.rs", "notify", Exempt(AUDIT)),
    (
        "kernel/governance/two_step.rs",
        "take_back_enrolment_code",
        Exempt(REDUCES),
    ),
    ("kernel/governance/own_sessions.rs", "list", Exempt(READ)),
    ("kernel/governance/own_sessions.rs", "end", Held),
    ("kernel/governance/two_step.rs", "start", Held),
    (
        "kernel/governance/two_step.rs",
        "start_locked",
        After(&[
            "kernel/governance/two_step.rs::start",
            "kernel/governance/two_step.rs::start_at_sign_in",
        ]),
    ),
    ("kernel/governance/two_step.rs", "confirm", Held),
    (
        "kernel/governance/two_step.rs",
        "confirm_locked",
        After(&[
            "kernel/governance/two_step.rs::confirm",
            "kernel/governance/two_step.rs::confirm_at_sign_in",
        ]),
    ),
    ("kernel/governance/two_step.rs", "cancel", Exempt(REDUCES)),
    (
        "kernel/governance/two_step.rs",
        "replace_recovery_codes",
        Held,
    ),
    ("kernel/governance/two_step.rs", "remove", Held),
    ("kernel/governance/two_step.rs", "reset", Held),
    (
        "kernel/governance/two_step.rs",
        "issue_enrolment_code",
        Held,
    ),
    (
        "kernel/governance/two_step.rs",
        "recovery_code_used",
        After(&[
            "kernel/governance/two_step.rs::step_up",
            "kernel/governance/two_step.rs::record_recovery_code_used",
        ]),
    ),
    (
        "kernel/governance/two_step.rs",
        "second_step_failed",
        Exempt("records a failed second step; changes nothing"),
    ),
    (
        "kernel/governance/two_step.rs",
        "set_role_requirement",
        After(&["kernel/governance/mod.rs::update_role_with"]),
    ),
    // Languages and the interface.
    (
        "kernel/language/configuration.rs",
        "save",
        Exempt("configuration translation: the same class as menus and placements"),
    ),
    ("kernel/language/interface.rs", "save_overrides", Held),
    ("kernel/language/interface.rs", "change_override", Held),
    ("kernel/language/interface.rs", "update_overrides", Held),
    // Removing a language that has configuration translations deletes them for good
    // (nineteenth review K6).
    (
        "kernel/language/mod.rs",
        "save_settings",
        HeldWhen(
            "removes_translations",
            "otherwise site configuration: nothing irreversible is deleted",
        ),
    ),
    // Listings, media, paths, search, stages, themes.
    ("kernel/listings.rs", "save", Exempt(CONTENT)),
    ("kernel/listings.rs", "delete", Exempt(CONTENT)),
    // The same held to what a dry run saw, and the write both share.
    ("kernel/listings.rs", "save_over", Exempt(CONTENT)),
    ("kernel/listings.rs", "save_in", Exempt(CONTENT)),
    ("kernel/listings.rs", "delete_over", Exempt(CONTENT)),
    ("kernel/listings.rs", "delete_in", Exempt(CONTENT)),
    ("kernel/media.rs", "MediaService::upload", Exempt(CONTENT)),
    // A file an import fetched, and what both share: `media.upload` under the gate's lock.
    ("kernel/media.rs", "MediaService::bring_in", Exempt(CONTENT)),
    ("kernel/media.rs", "MediaService::store", Exempt(CONTENT)),
    ("kernel/media.rs", "MediaService::delete", Exempt(CONTENT)),
    // Erasing a file whatever names it cannot be undone (thirty-second review Y1).
    ("kernel/media.rs", "MediaService::purge", Held),
    // Records that an erasure asked for under the step-up has completed (thirty-third review
    // Z2): the purge itself was held to it.
    (
        "kernel/media.rs",
        "MediaService::erasure_complete",
        Exempt(AUDIT),
    ),
    ("kernel/paths/changes.rs", "finish", Exempt(CONTENT)),
    (
        "kernel/paths/changes.rs",
        "write_documents",
        Exempt(CONTENT),
    ),
    ("kernel/paths/changes.rs", "place_item", Exempt(CONTENT)),
    ("kernel/paths/changes.rs", "set_alias", Exempt(CONTENT)),
    ("kernel/paths/changes.rs", "give_address", Exempt(CONTENT)),
    ("kernel/paths/changes.rs", "delete_alias", Exempt(CONTENT)),
    ("kernel/paths/changes.rs", "save_redirect", Exempt(CONTENT)),
    // An import's redirect from an old address to the item it brought, and the write both share
    // (`redirects.administer`, under the gate's lock).
    ("kernel/paths/changes.rs", "keep_address", Exempt(CONTENT)),
    ("kernel/paths/changes.rs", "write_redirect", Exempt(CONTENT)),
    (
        "kernel/paths/changes.rs",
        "delete_redirect",
        Exempt(CONTENT),
    ),
    (
        "kernel/paths/changes.rs",
        "prune_redirects",
        Exempt(CONTENT),
    ),
    ("kernel/paths/changes.rs", "save_pattern", Exempt(CONTENT)),
    ("kernel/paths/changes.rs", "save_settings", Exempt(CONTENT)),
    ("kernel/paths/changes.rs", "create_menu", Exempt(CONTENT)),
    ("kernel/paths/changes.rs", "save_menu", Exempt(CONTENT)),
    ("kernel/paths/changes.rs", "save_menu_over", Exempt(CONTENT)),
    ("kernel/paths/changes.rs", "save_menu_in", Exempt(CONTENT)),
    (
        "kernel/paths/changes.rs",
        "relabel_menu_over",
        Exempt(CONTENT),
    ),
    (
        "kernel/paths/changes.rs",
        "write_documents_over",
        Exempt(CONTENT),
    ),
    ("kernel/keys.rs", "release", Exempt(CONTENT)),
    ("kernel/paths/changes.rs", "delete_menu", Exempt(CONTENT)),
    // The same, of a menu as its caller read it: an import's rollback and `delete_menu`.
    (
        "kernel/paths/changes.rs",
        "delete_menu_over",
        Exempt(CONTENT),
    ),
    (
        "kernel/paths/changes.rs",
        "check_new_targets",
        Exempt(CHECK),
    ),
    // Whose view decides what an actor may name or export.
    ("kernel/paths/changes.rs", "viewer_of", Exempt(READ)),
    (
        "kernel/paths/changes.rs",
        "enqueue_regenerate",
        Exempt(CONTENT),
    ),
    // Where plugins' public pages answer: the same class as aliases and path settings.
    ("kernel/plugin_public/addresses.rs", "save", Exempt(CONTENT)),
    ("kernel/search.rs", "save_settings", Exempt(CONTENT)),
    ("kernel/search.rs", "enqueue_rebuild", Exempt(CONTENT)),
    ("kernel/search.rs", "rebuild_as", Exempt(CONTENT)),
    ("kernel/stages/config.rs", "save", Exempt(CONTENT)),
    ("kernel/stages/config.rs", "delete", Exempt(CONTENT)),
    ("kernel/stages/config.rs", "after_import", Exempt(CONTENT)),
    ("kernel/design/site.rs", "save", Exempt(CONTENT)),
    ("kernel/themes/changes.rs", "use_theme", Exempt(CONTENT)),
    ("kernel/themes/changes.rs", "save_settings", Exempt(CONTENT)),
    ("kernel/themes/placements.rs", "save", Exempt(CONTENT)),
    // What `save` checks before it takes the lock and asks for the permission.
    (
        "kernel/themes/placements.rs",
        "check_references",
        Exempt(CHECK),
    ),
    (
        "kernel/themes/placements.rs",
        "check_references_now",
        Exempt(CHECK),
    ),
    (
        "kernel/themes/placements.rs",
        "placeable_items",
        Exempt(CHECK),
    ),
    // Tools: an invoker's actor, narrowed to the request's permissions (thirty-seventh review
    // AD1); the tools' bodies act through the gate functions this table holds.
    (
        "kernel/tools/mod.rs",
        "Invoker::made",
        Exempt("narrows an actor to its request's permissions; changes nothing"),
    ),
    // The record of a content save: who a save is made by, and who made the destructions of
    // revisions a change its caller decided causes (recorded in its own transaction).
    (
        "kernel/governance/mod.rs",
        "authoring",
        Exempt("sets who the saves in progress are made by, to record it; changes nothing"),
    ),
    ("kernel/revisions.rs", "recording", Exempt(AUDIT)),
    ("kernel/revisions.rs", "record_import", Exempt(AUDIT)),
    ("kernel/revisions.rs", "record_export", Exempt(AUDIT)),
    // The phases of an import and of its rollback (`import.administer`, the operator only by
    // the handles that call them): records, and the run's own rows; no authority is changed.
    // The record itself, under the gate's lock its callers hold. A beginning asked for the
    // permission under it; an end asks for none, since it records what a lease that was given
    // under it did, also for an account that lost the right meanwhile.
    ("kernel/imports.rs", "audited_under", Exempt(AUDIT)),
    ("kernel/imports.rs", "begin", Exempt(AUDIT)),
    ("kernel/imports.rs", "begin_rollback", Exempt(AUDIT)),
    ("kernel/imports.rs", "end", Exempt(AUDIT)),
    // The administration's page of imports; its rollback is `tools::roll_back_import`, which takes
    // the principal and asks for the step-up itself.
    ("kernel/imports.rs", "by_a_person", Exempt(CHECK)),
    ("kernel/imports/page.rs", "runs", Exempt(READ)),
    ("kernel/imports/page.rs", "run", Exempt(READ)),
    ("kernel/imports/page.rs", "messages", Exempt(READ)),
    ("kernel/revisions.rs", "record_content_files", Exempt(AUDIT)),
    // The operator's carry of a stuck content record (forty-fifth review AL10): the operator
    // only, recorded; it changes no authority.
    ("kernel/revisions.rs", "carry_unknown", Exempt(AUDIT)),
    ("kernel/revisions.rs", "unknown_record", Exempt(AUDIT)),
    (
        "kernel/paths/follow_ups.rs",
        "unknown_record",
        Exempt(AUDIT),
    ),
    (
        "kernel/paths/follow_ups.rs",
        "operator_carries",
        Exempt(AUDIT),
    ),
    ("kernel/paths/follow_ups.rs", "carry_unknown", Exempt(AUDIT)),
    (
        "kernel/paths/follow_ups.rs",
        "carry_unknown_under",
        Exempt(AUDIT),
    ),
    (
        "kernel/cards.rs",
        "recorded",
        Exempt(
            "runs a card write its caller decided (`save`, `save_translation`, held as the \
             card rules say), attributing its revisions and recording what it destroyed",
        ),
    ),
    // Forty-first review AH5: the invoker of one call, as the witness its proof admitted.
    (
        "kernel/tools/mod.rs",
        "Invoker::asking",
        Exempt("a token's invoker narrowed to its permissions, only planned as; changes nothing"),
    ),
    (
        "kernel/tools/mod.rs",
        "Invoker::acting_as",
        Exempt(
            "the same invoker acting as the actor the site made of its own for one call; \
             changes nothing",
        ),
    ),
    // The signed-in account's own two-step sign-in: held by the password and code that the
    // governance functions they call take (nineteenth review K1).
    ("kernel/two_step.rs", "begin", Held),
    ("kernel/two_step.rs", "confirm", Held),
    ("kernel/two_step.rs", "cancel", Exempt(REDUCES)),
    ("kernel/two_step.rs", "replace_recovery_codes", Held),
    ("kernel/two_step.rs", "remove", Held),
];

/// Calls that write, by method or function name (or prefix, ending in `_`): none may come
/// before a held function's gate.
const WRITES: &[&str] = &[
    "insert", "update", "delete", "save", "create", "remove", "write", "record", "set_", "grant",
    "revoke", "execute", "commit", "replace", "enqueue", "publish", "send", "lock", "begin",
    "purge", "import", "apply", "install",
];

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the workspace root")
        .to_path_buf()
}

/// The Rust files under `dir` compiled into a running application (not `tests/`, not the
/// `testing` fixtures).
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !matches!(name.as_str(), "tests" | "target") {
                rust_files(&path, out);
            }
        } else if name.ends_with(".rs") && name != "testing.rs" && name != "step_up_coverage.rs" {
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

/// A call in a function body: the callee's path segments (one segment, the method name, for
/// a method call) and whether it is a method call.
#[derive(Debug, Clone)]
struct Call {
    path: Vec<String>,
    method: bool,
}

impl Call {
    fn name(&self) -> &str {
        self.path.last().map_or("", String::as_str)
    }
}

/// A function found in the sources.
struct Found {
    /// The crate directory without `corlith-` and the path under `src/`.
    file: String,
    /// The crate directory.
    krate: String,
    /// The module path within the crate (`["governance", "two_step"]`).
    module: Vec<String>,
    /// `name`, or `Type::name` for a method.
    name: String,
    /// The bare function name.
    bare: String,
    /// The implementing type, for a method.
    owner: Option<String>,
    /// Whether it is plain `pub` (reachable from anywhere).
    public: bool,
    takes_actor: bool,
    /// Per top-level statement of the body: the calls it makes anywhere inside it.
    statements: Vec<Vec<Call>>,
    /// Per top-level statement: the calls it makes unconditionally, with the refusal
    /// propagated.
    held_calls: Vec<Vec<Call>>,
    /// Per top-level statement that is an `if` with no `else`: its condition's text (spaces
    /// removed) and the calls its block makes unconditionally, with the refusal propagated.
    guarded: Vec<Option<(String, Vec<Call>)>>,
}

/// All calls anywhere inside a syntax node.
#[derive(Default)]
struct Calls(Vec<Call>);

impl<'ast> Visit<'ast> for Calls {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = &*call.func {
            self.0.push(Call {
                path: path
                    .path
                    .segments
                    .iter()
                    .map(|s| s.ident.to_string())
                    .collect(),
                method: false,
            });
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.0.push(Call {
            path: vec![call.method.to_string()],
            method: true,
        });
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        use syn::parse::Parser;
        let parser = syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
        if let Ok(exprs) = parser.parse2(mac.tokens.clone()) {
            for expr in &exprs {
                self.visit_expr(expr);
            }
        }
    }

    // Items nested in a body are functions of their own.
    fn visit_item(&mut self, _item: &'ast syn::Item) {}
}

fn calls_in(stmt: &syn::Stmt) -> Vec<Call> {
    let mut calls = Calls::default();
    calls.visit_stmt(stmt);
    calls.0
}

fn call_of(expr: &syn::Expr) -> Option<Call> {
    match expr {
        syn::Expr::Call(call) => match &*call.func {
            syn::Expr::Path(path) => Some(Call {
                path: path
                    .path
                    .segments
                    .iter()
                    .map(|s| s.ident.to_string())
                    .collect(),
                method: false,
            }),
            _ => None,
        },
        syn::Expr::MethodCall(call) => Some(Call {
            path: vec![call.method.to_string()],
            method: true,
        }),
        _ => None,
    }
}

/// The calls `expr` makes whatever path it takes, whose refusal it propagates when
/// `propagated` (inside `?`, after `return`, or as the body's value).
fn unconditional(expr: &syn::Expr, propagated: bool, out: &mut Vec<Call>) {
    use syn::Expr;
    match expr {
        Expr::Try(t) => unconditional(&t.expr, true, out),
        Expr::Await(a) => unconditional(&a.base, propagated, out),
        Expr::Paren(p) => unconditional(&p.expr, propagated, out),
        Expr::Group(g) => unconditional(&g.expr, propagated, out),
        Expr::Return(r) => {
            if let Some(e) = &r.expr {
                unconditional(e, true, out);
            }
        }
        Expr::Call(c) => {
            if propagated && let Some(call) = call_of(expr) {
                out.push(call);
            }
            for arg in &c.args {
                unconditional(arg, false, out);
            }
        }
        Expr::MethodCall(m) => {
            if propagated && let Some(call) = call_of(expr) {
                out.push(call);
            }
            unconditional(&m.receiver, false, out);
            for arg in &m.args {
                unconditional(arg, false, out);
            }
        }
        Expr::Assign(a) => unconditional(&a.right, false, out),
        Expr::Reference(r) => unconditional(&r.expr, false, out),
        Expr::Unary(u) => unconditional(&u.expr, false, out),
        Expr::Cast(c) => unconditional(&c.expr, false, out),
        Expr::Field(f) => unconditional(&f.base, false, out),
        // The right side of `&&` and `||` may not run.
        Expr::Binary(b) => unconditional(&b.left, false, out),
        Expr::If(i) => unconditional(&i.cond, false, out),
        Expr::Match(m) => unconditional(&m.expr, false, out),
        Expr::Let(l) => unconditional(&l.expr, false, out),
        Expr::Tuple(t) => t.elems.iter().for_each(|e| unconditional(e, false, out)),
        Expr::Array(a) => a.elems.iter().for_each(|e| unconditional(e, false, out)),
        Expr::Struct(s) => s
            .fields
            .iter()
            .for_each(|f| unconditional(&f.expr, false, out)),
        Expr::Block(b) if b.label.is_none() => {
            for (at, stmt) in b.block.stmts.iter().enumerate() {
                let tail = at + 1 == b.block.stmts.len();
                unconditional_stmt(stmt, tail && propagated, out);
            }
        }
        // Closures, async blocks, loops and the branches of `if` and `match` may not run.
        _ => {}
    }
}

fn unconditional_stmt(stmt: &syn::Stmt, tail: bool, out: &mut Vec<Call>) {
    match stmt {
        syn::Stmt::Local(local) => {
            if let Some(init) = &local.init {
                unconditional(&init.expr, false, out);
            }
        }
        syn::Stmt::Expr(expr, semi) => unconditional(expr, tail && semi.is_none(), out),
        syn::Stmt::Item(_) | syn::Stmt::Macro(_) => {}
    }
}

/// Whether the type mentions `Actor`.
fn mentions_actor(ty: &syn::Type) -> bool {
    struct Finder(bool);
    impl<'ast> Visit<'ast> for Finder {
        fn visit_path_segment(&mut self, segment: &'ast syn::PathSegment) {
            if segment.ident == "Actor" {
                self.0 = true;
            }
            visit::visit_path_segment(self, segment);
        }
    }
    let mut finder = Finder(false);
    finder.visit_type(ty);
    finder.0
}

struct Collector<'a> {
    file: String,
    krate: String,
    module: Vec<String>,
    owner: Option<String>,
    found: &'a mut Vec<Found>,
}

impl Collector<'_> {
    fn function(&mut self, vis: &syn::Visibility, sig: &syn::Signature, block: &syn::Block) {
        let takes_actor = sig.inputs.iter().any(|input| match input {
            syn::FnArg::Typed(typed) => mentions_actor(&typed.ty),
            syn::FnArg::Receiver(_) => false,
        });
        let bare = sig.ident.to_string();
        let name = match &self.owner {
            Some(owner) => format!("{owner}::{bare}"),
            None => bare.clone(),
        };
        let statements = block.stmts.iter().map(calls_in).collect();
        let held_calls = block
            .stmts
            .iter()
            .enumerate()
            .map(|(at, stmt)| {
                let mut out = Vec::new();
                unconditional_stmt(stmt, at + 1 == block.stmts.len(), &mut out);
                out
            })
            .collect();
        let guarded = block
            .stmts
            .iter()
            .map(|stmt| match stmt {
                syn::Stmt::Expr(syn::Expr::If(branch), _) if branch.else_branch.is_none() => {
                    let mut out = Vec::new();
                    for inner in &branch.then_branch.stmts {
                        unconditional_stmt(inner, false, &mut out);
                    }
                    let condition = quote::ToTokens::to_token_stream(&*branch.cond)
                        .to_string()
                        .replace(' ', "");
                    Some((condition, out))
                }
                _ => None,
            })
            .collect();
        self.found.push(Found {
            file: self.file.clone(),
            krate: self.krate.clone(),
            module: self.module.clone(),
            name,
            bare,
            owner: self.owner.clone(),
            public: matches!(vis, syn::Visibility::Public(_)),
            takes_actor,
            statements,
            held_calls,
            guarded,
        });
    }

    fn items(&mut self, items: &[syn::Item]) {
        for item in items {
            match item {
                syn::Item::Fn(f) if !test_only(&f.attrs) => {
                    self.function(&f.vis, &f.sig, &f.block);
                }
                syn::Item::Impl(i) if !test_only(&i.attrs) => {
                    let owner = match &*i.self_ty {
                        syn::Type::Path(path) => {
                            path.path.segments.last().map(|s| s.ident.to_string())
                        }
                        _ => None,
                    };
                    let saved = std::mem::replace(&mut self.owner, owner);
                    for item in &i.items {
                        if let syn::ImplItem::Fn(f) = item
                            && !test_only(&f.attrs)
                        {
                            // A trait's method is as public as the trait.
                            let vis = if i.trait_.is_some() {
                                syn::Visibility::Public(syn::token::Pub::default())
                            } else {
                                f.vis.clone()
                            };
                            self.function(&vis, &f.sig, &f.block);
                        }
                    }
                    self.owner = saved;
                }
                syn::Item::Trait(t) if !test_only(&t.attrs) => {
                    let saved = self.owner.replace(t.ident.to_string());
                    for item in &t.items {
                        if let syn::TraitItem::Fn(f) = item
                            && let Some(block) = &f.default
                        {
                            self.function(&t.vis, &f.sig, block);
                        }
                    }
                    self.owner = saved;
                }
                syn::Item::Mod(m) if !test_only(&m.attrs) => {
                    if let Some((_, items)) = &m.content {
                        self.module.push(m.ident.to_string());
                        self.items(items);
                        self.module.pop();
                    }
                }
                _ => {}
            }
        }
    }
}

/// Every actor made from an account alone, by file and function, with why nothing is lost there.
/// Such an actor names no token and no agent, so a record of what an agent did would name its
/// owner alone (seventy-second review BM3). Code that follows somebody's write takes what was
/// recorded with it instead (`author_of`, `Recorded`).
const FROM_AN_ACCOUNT: &[(&str, &str, &str)] = &[
    (
        "kernel/editorial/schedule.rs",
        "perform",
        "a schedule's run, at its time: no agent sets one (`set` is reached from a page or a \
         person's plugin route)",
    ),
    (
        "kernel/editorial/schedule.rs",
        "finish",
        "the same run's outcome",
    ),
    (
        "kernel/editorial/schedule.rs",
        "cancel_on_unpublish",
        "only for a revision from before revisions named who made them, and so before agents",
    ),
    (
        "kernel/governance/mod.rs",
        "Actor::unattended",
        "a constructor, whose own callers are listed here",
    ),
    (
        "kernel/governance/mod.rs",
        "Actor::principal",
        "a constructor, whose own callers are listed here",
    ),
    (
        "kernel/governance/mod.rs",
        "Actor::detached",
        "a constructor, whose own callers are listed here",
    ),
    (
        "kernel/governance/mod.rs",
        "Actor::for_request",
        "gives it the request's origin, which names the token and the agent",
    ),
    (
        "kernel/governance/mod.rs",
        "request_actor",
        "outside every request there is no more to name, and the record's source says so",
    ),
    (
        "kernel/governance/two_step.rs",
        "signing_in",
        "a person halfway through signing in: a token does not sign in",
    ),
    (
        "kernel/paths/follow_ups.rs",
        "eviction_actor",
        "only for a row an older version left waiting, which holds the account and no more",
    ),
];

/// Every place in `source` that names a constructor of an actor from an account alone
/// (`Actor::user`, `unattended`, `detached`, `principal`), called or handed on, by the function
/// it is in; and every import or alias that would give `Actor` another name, by `alias`.
fn made_from_an_account(source: &syn::File) -> Vec<String> {
    struct Finder {
        place: Vec<String>,
        found: Vec<String>,
    }
    impl Finder {
        fn within(
            &mut self,
            name: String,
            attrs: &[syn::Attribute],
            visit: impl FnOnce(&mut Self),
        ) {
            if !test_only(attrs) {
                self.place.push(name);
                visit(self);
                self.place.pop();
            }
        }
    }
    fn last(ty: &syn::Type) -> Option<String> {
        match ty {
            syn::Type::Path(path) => path.path.segments.last().map(|s| s.ident.to_string()),
            _ => None,
        }
    }
    impl<'ast> Visit<'ast> for Finder {
        fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
            if !test_only(&item.attrs) {
                visit::visit_item_mod(self, item);
            }
        }
        fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
            self.within(item.sig.ident.to_string(), &item.attrs, |finder| {
                visit::visit_item_fn(finder, item);
            });
        }
        fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
            let owner = last(&item.self_ty).unwrap_or_default();
            self.within(owner, &item.attrs, |finder| {
                visit::visit_item_impl(finder, item)
            });
        }
        fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
            self.within(item.sig.ident.to_string(), &item.attrs, |finder| {
                visit::visit_impl_item_fn(finder, item);
            });
        }
        fn visit_expr_path(&mut self, item: &'ast syn::ExprPath) {
            let names: Vec<String> = item
                .path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect();
            if let [.., owner, made] = names.as_slice()
                && (owner == "Actor"
                    || owner == "Self" && self.place.first().is_some_and(|of| of == "Actor"))
                && ["user", "unattended", "detached", "principal"].contains(&made.as_str())
            {
                // A function inside another belongs to the outer one.
                let depth = if self
                    .place
                    .first()
                    .is_some_and(|p| p.chars().next().is_some_and(char::is_uppercase))
                {
                    2
                } else {
                    1
                };
                self.found.push(
                    self.place
                        .iter()
                        .take(depth)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("::"),
                );
            }
            visit::visit_expr_path(self, item);
        }
        fn visit_use_rename(&mut self, item: &'ast syn::UseRename) {
            if item.ident == "Actor" {
                self.found.push("alias".to_owned());
            }
        }
        fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
            if last(&item.ty).as_deref() == Some("Actor") {
                self.found.push("alias".to_owned());
            }
        }
    }
    let mut finder = Finder {
        place: Vec::new(),
        found: Vec::new(),
    };
    finder.visit_file(source);
    finder.found
}

/// Seventy-second review BM3: no actor is made from an account alone but where it is listed with
/// a reason. The check reads names: it does not see one made inside a macro's arguments, nor an
/// account's id that is recorded as such beside an actor (a summary's own fields).
#[test]
fn no_actor_is_made_from_an_account_alone_unless_listed() {
    let root = workspace();
    let mut found = BTreeSet::new();
    let crates = std::fs::read_dir(root.join("crates")).expect("reads the crates directory");
    for krate in crates.flatten().map(|entry| entry.path()) {
        let src = krate.join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        let krate = krate
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();
        for path in files {
            let source = std::fs::read_to_string(&path).expect("reads a source file");
            let parsed = syn::parse_file(&source).expect("parses");
            let inside: Vec<String> = path
                .strip_prefix(&src)
                .expect("under src")
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            let file = format!(
                "{}/{}",
                krate.trim_start_matches("corlith-"),
                inside.join("/")
            );
            found.extend(
                made_from_an_account(&parsed)
                    .into_iter()
                    .map(|function| (file.clone(), function)),
            );
        }
    }
    let listed: BTreeSet<(String, String)> = FROM_AN_ACCOUNT
        .iter()
        .map(|(file, function, _)| ((*file).to_owned(), (*function).to_owned()))
        .collect();
    let unlisted: Vec<_> = found.difference(&listed).collect();
    assert!(
        unlisted.is_empty(),
        "an actor made from an account alone names no token and no agent. Record what the write \
         was recorded with (`author_of`, `Recorded`), or say in FROM_AN_ACCOUNT why nothing is \
         lost: {unlisted:?}"
    );
    let gone: Vec<_> = listed.difference(&found).collect();
    assert!(gone.is_empty(), "no longer there: {gone:?}");
    // It finds a call, one handed on, one in a method, and another name for the type; not a test's.
    let probe = syn::parse_file(
        "use crate::governance::Actor as Who;\n\
         fn a(id: Uuid) { let x = async { crate::governance::Actor::unattended(id) }; }\n\
         fn b(id: Option<Uuid>) { id.map(Actor::user); }\n\
         impl Thing { fn c(&self) { Actor::detached(self.id, &none()); } }\n\
         impl Actor { fn d(id: Uuid) -> Self { Self::user(id) } }\n\
         fn e() { Actor::system(); Other::user(1); }\n\
         #[cfg(test)] mod tests { fn f(id: Uuid) { Actor::user(id); } }",
    )
    .expect("parses");
    assert_eq!(
        made_from_an_account(&probe),
        ["alias", "a", "b", "Thing::c", "Actor::d"]
    );
}

/// Every function in the server crates.
fn functions() -> Vec<Found> {
    let root = workspace();
    let mut found = Vec::new();
    let Ok(crates) = std::fs::read_dir(root.join("crates")) else {
        panic!("reads the crates directory");
    };
    let mut crates: Vec<PathBuf> = crates.flatten().map(|entry| entry.path()).collect();
    crates.sort();
    for krate in crates {
        let src = krate.join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        files.sort();
        let krate_name = krate
            .file_name()
            .expect("a crate directory")
            .to_string_lossy()
            .into_owned();
        for path in files {
            let relative: Vec<String> = path
                .strip_prefix(&src)
                .expect("under src")
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            let mut module: Vec<String> = relative.clone();
            let last = module.pop().unwrap_or_default();
            let stem = last.trim_end_matches(".rs");
            if !matches!(stem, "mod" | "lib" | "main") {
                module.push(stem.to_owned());
            }
            let source = std::fs::read_to_string(&path).expect("reads a source file");
            let parsed = syn::parse_file(&source)
                .unwrap_or_else(|error| panic!("parses {}: {error}", path.display()));
            let mut collector = Collector {
                file: format!(
                    "{}/{}",
                    krate_name.trim_start_matches("corlith-"),
                    relative.join("/")
                ),
                krate: krate_name.clone(),
                module,
                owner: None,
                found: &mut found,
            };
            collector.items(&parsed.items);
        }
    }
    found
}

/// The functions `call`, made in `from`, may be: every candidate, so an ambiguous name is
/// resolved against all of them.
fn candidates<'a>(all: &'a [Found], from: &Found, call: &Call) -> Vec<&'a Found> {
    let name = call.name();
    let same_name = all.iter().filter(|f| f.bare == name);
    if call.method {
        return same_name.filter(|f| f.owner.is_some()).collect();
    }
    let mut segments: Vec<&str> = call.path.iter().map(String::as_str).collect();
    segments.pop();
    if segments.len() == 1 && segments[0].chars().next().is_some_and(char::is_uppercase) {
        let owner = if segments[0] == "Self" {
            from.owner.as_deref().unwrap_or("Self")
        } else {
            segments[0]
        };
        return same_name
            .filter(|f| f.owner.as_deref() == Some(owner))
            .collect();
    }
    // Resolve `crate`, `self` and `super` against the caller's module; what is left must end
    // the candidate's module path.
    let mut base = from.module.clone();
    let mut krate = Some(from.krate.as_str());
    let mut rest = segments.as_slice();
    while let Some((first, tail)) = rest.split_first() {
        match *first {
            "crate" => base.clear(),
            "self" => {}
            "super" => {
                base.pop();
            }
            _ => break,
        }
        rest = tail;
    }
    if let Some(first) = rest.first()
        && first.starts_with("corlith_")
    {
        krate = None;
        base.clear();
        rest = &rest[1..];
    }
    let free: Vec<&Found> = same_name
        .filter(|f| f.owner.is_none())
        .filter(|f| krate.is_none_or(|k| f.krate == k))
        .collect();
    if rest.is_empty() && segments.is_empty() {
        // A bare name: this module's own function, or one imported into it.
        let own: Vec<&Found> = free
            .iter()
            .copied()
            .filter(|f| f.module == from.module)
            .collect();
        return if own.is_empty() { free } else { own };
    }
    if rest.is_empty() {
        return free.into_iter().filter(|f| f.module == base).collect();
    }
    free.into_iter()
        .filter(|f| {
            f.module
                .ends_with(&rest.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
        })
        .collect()
}

fn key(found: &Found) -> (String, String) {
    (found.file.clone(), found.name.clone())
}

fn rule_of<'a>(found: &Found) -> Option<&'a Rule> {
    ENTRY_POINTS
        .iter()
        .find(|(file, name, _)| *file == found.file && *name == found.name)
        .map(|(_, _, rule)| rule)
}

/// The statement holding `found`'s gate and the gate it calls (file and name), if it is held.
fn gate_of(all: &[Found], found: &Found) -> Option<(usize, (String, String))> {
    let when = match rule_of(found) {
        Some(HeldWhen(condition, _)) => Some(condition.replace(' ', "")),
        _ => None,
    };
    for (at, calls) in found.held_calls.iter().enumerate() {
        let guarded = match (&when, &found.guarded[at]) {
            (Some(when), Some((condition, calls))) if condition == when => calls.as_slice(),
            _ => &[],
        };
        for call in calls.iter().chain(guarded) {
            let targets = candidates(all, found, call);
            let held = !targets.is_empty()
                && targets.iter().all(|target| {
                    target.takes_actor && matches!(rule_of(target), Some(Gate(_) | Held))
                });
            if held {
                return Some((at, key(targets[0])));
            }
        }
    }
    None
}

fn writes(call: &Call) -> bool {
    let name = call.name();
    WRITES.iter().any(|write| {
        if write.ends_with('_') {
            name.starts_with(write)
        } else {
            name == *write || name.starts_with(&format!("{write}_"))
        }
    })
}

/// What is wrong with `found` under its rule.
fn problems_of(all: &[Found], found: &Found, problems: &mut Vec<String>) {
    let (file, name) = key(found);
    let Some(rule) = rule_of(found) else {
        problems.push(format!(
            "{file}: `{name}` takes an actor but is not classified here: gate it \
             (`require_step_up`) or list it as exempt with the reason"
        ));
        return;
    };
    match rule {
        Gate(reason) | Exempt(reason) | HeldWhen(_, reason) if reason.trim().is_empty() => {
            problems.push(format!("{file}: `{name}` is listed without a reason"));
        }
        Gate(_) | Exempt(_) => {}
        Held | HeldWhen(..) => match gate_of(all, found) {
            None => problems.push(format!(
                "{file}: `{name}` is listed as held but calls no gate on every path with its \
                 refusal propagated"
            )),
            Some((at, _)) => {
                for calls in &found.statements[..at] {
                    if let Some(write) = calls.iter().find(|call| writes(call)) {
                        problems.push(format!(
                            "{file}: `{name}` calls `{}` before its gate",
                            write.path.join("::")
                        ));
                    }
                }
            }
        },
        After(callers) => {
            if found.public {
                problems.push(format!(
                    "{file}: `{name}` is a helper but public: anyone may call it"
                ));
            }
            for caller in all {
                for (at, calls) in caller.statements.iter().enumerate() {
                    let calls_it = calls.iter().any(|call| {
                        candidates(all, caller, call)
                            .iter()
                            .any(|target| key(target) == key(found))
                    });
                    if !calls_it {
                        continue;
                    }
                    let listed = callers
                        .iter()
                        .any(|c| format!("{}::{}", caller.file, caller.name) == *c);
                    let after_gate = match rule_of(caller) {
                        Some(Held | HeldWhen(..)) => {
                            gate_of(all, caller).is_some_and(|(gate, _)| gate < at)
                        }
                        Some(After(_) | Gate(_)) => true,
                        _ => false,
                    };
                    if !listed || !after_gate {
                        problems.push(format!(
                            "{file}: `{name}` is called by `{}::{}` before a gate, or by a \
                             caller not listed",
                            caller.file, caller.name
                        ));
                    }
                }
            }
        }
    }
}

#[test]
fn every_function_taking_an_actor_is_held_to_a_step_up_or_listed_as_exempt() {
    let all = functions();
    let mut problems = Vec::new();
    for found in all.iter().filter(|f| f.takes_actor) {
        problems_of(&all, found, &mut problems);
    }
    for (file, name, _) in ENTRY_POINTS {
        if !all.iter().any(|f| f.file == *file && f.name == *name) {
            problems.push(format!("{file}: `{name}` is listed but no longer exists"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Functions of `source`, read as if it were the gate's own module (where `require_step_up`
/// is listed as a gate).
fn synthetic(source: &str) -> Vec<Found> {
    let parsed = syn::parse_file(source).expect("parses");
    let mut found = Vec::new();
    Collector {
        file: "kernel/governance/mod.rs".to_owned(),
        krate: "corlith-kernel".to_owned(),
        module: vec!["governance".to_owned()],
        owner: None,
        found: &mut found,
    }
    .items(&parsed.items);
    found
}

/// The problems the check finds with function `name` of `source`, were it listed as held.
fn held_problems(source: &str, name: &str) -> Vec<String> {
    let all = synthetic(source);
    let found = all.iter().find(|f| f.bare == name).expect("the function");
    let mut problems = Vec::new();
    match gate_of(&all, found) {
        None => problems.push("no gate".to_owned()),
        Some((at, _)) => {
            for calls in &found.statements[..at] {
                if let Some(write) = calls.iter().find(|call| writes(call)) {
                    problems.push(format!("writes `{}` first", write.name()));
                }
            }
        }
    }
    problems
}

const GATE_SOURCE: &str = "pub fn require_step_up(actor: &Actor) -> Result<()> { Ok(()) }\n";

/// Nineteenth review K1: "held" is proven on the syntax tree. A gate named in a comment or a
/// string, called in a branch, a loop or a closure, called without propagating its refusal, or
/// called after a write, does not hold a function.
#[test]
fn a_gate_holds_only_when_it_runs_first_on_every_path() {
    let held = |body: &str| {
        held_problems(
            &format!(
                "{GATE_SOURCE}async fn f(ctx: &C, actor: &Actor, x: bool) -> Result<()> {{\n{body}\n}}\n"
            ),
            "f",
        )
    };
    assert!(held("require_step_up(actor)?;\nctx.save().await?;\nOk(())").is_empty());
    assert!(held("let checked = require_step_up(actor)?;\nctx.save().await").is_empty());
    assert!(held("if actor.user_id().is_none() { return Err(no()); }\nrequire_step_up(actor)?;\nctx.save().await").is_empty());
    assert!(
        held("require_step_up(actor)").is_empty(),
        "the body's value is propagated"
    );
    for unheld in [
        "// require_step_up(actor)?;\nctx.save().await",
        "let text = \"require_step_up(actor)?\";\nctx.save().await",
        "if x { require_step_up(actor)?; }\nctx.save().await",
        "if x { ctx.save().await?; } else { require_step_up(actor)?; }\nOk(())",
        "for _ in 0..1 { require_step_up(actor)?; }\nctx.save().await",
        "let check = || require_step_up(actor);\nctx.save().await",
        "let _ = require_step_up(actor);\nctx.save().await",
        "require_step_up(actor).ok();\nctx.save().await",
        "x && require_step_up(actor).is_ok();\nctx.save().await",
    ] {
        assert_eq!(held(unheld), ["no gate"], "{unheld}");
    }
    assert_eq!(
        held("ctx.save().await?;\nrequire_step_up(actor)?;\nOk(())"),
        ["writes `save` first"]
    );
    assert_eq!(
        held("let lock = ctx.governance.lock().await?;\nrequire_step_up(actor)?;\nOk(())"),
        ["writes `lock` first"]
    );
}

/// Nineteenth review K1: a function another one delegates its gate to holds it only if that
/// one is itself listed as a gate or as held; a name shared with an unlisted function does not.
#[test]
fn a_delegated_gate_holds_only_through_a_listed_function() {
    let source = format!(
        "{GATE_SOURCE}async fn create_user(actor: &Actor) -> Result<()> {{ require_step_up(actor)?; Ok(()) }}\n\
         async fn f(actor: &Actor) -> Result<()> {{ create_user(actor).await?; write() }}\n\
         async fn unlisted(actor: &Actor) -> Result<()> {{ Ok(()) }}\n\
         async fn g(actor: &Actor) -> Result<()> {{ unlisted(actor).await?; write() }}\n"
    );
    assert!(held_problems(&source, "f").is_empty());
    assert_eq!(held_problems(&source, "g"), ["no gate"]);
}

/// Nineteenth review K1: the account's own two-step changes (the kernel's `two_step`) are held
/// by the governance functions they call, which take the password and a code: the exemptions
/// that called them "the sign-in itself" were false.
#[test]
fn the_accounts_own_two_step_changes_are_held_by_the_governance_password_and_code() {
    let all = functions();
    let gate = |name: &str| {
        let found = all
            .iter()
            .find(|f| f.file == "kernel/two_step.rs" && f.name == name)
            .expect("the function");
        assert!(
            matches!(rule_of(found), Some(Held)),
            "{name} is listed as held"
        );
        gate_of(&all, found).map(|(_, gate)| gate)
    };
    for (name, delegate) in [
        ("begin", "start"),
        ("confirm", "confirm"),
        ("replace_recovery_codes", "replace_recovery_codes"),
        ("remove", "remove"),
    ] {
        assert_eq!(
            gate(name),
            Some((
                "kernel/governance/two_step.rs".to_owned(),
                delegate.to_owned()
            )),
            "{name}"
        );
    }
    // And those take the password and code: `start`, `replace_recovery_codes` and `remove`
    // through the step-up, `confirm` through the password check (its code is the new
    // authenticator's own).
    for (name, step_up) in [
        ("start", ("kernel/governance/two_step.rs", "step_up")),
        ("confirm", ("kernel/governance/plugins.rs", "step_up")),
        (
            "replace_recovery_codes",
            ("kernel/governance/two_step.rs", "step_up"),
        ),
        ("remove", ("kernel/governance/two_step.rs", "step_up")),
    ] {
        let found = all
            .iter()
            .find(|f| f.file == "kernel/governance/two_step.rs" && f.name == name)
            .expect("the function");
        assert_eq!(
            gate_of(&all, found).map(|(_, gate)| gate),
            Some((step_up.0.to_owned(), step_up.1.to_owned())),
            "{name}"
        );
    }
}

/// Whether a call names a gate function held to a step-up (a `Held`, `HeldWhen` or `Gate`
/// entry of the governance modules): a free call through a path, never a method that happens
/// to share its name.
fn calls_a_step_up_gate(call: &Call) -> bool {
    !call.method
        && call.path.len() > 1
        && ENTRY_POINTS.iter().any(|(file, name, rule)| {
            file.starts_with("kernel/governance/")
                && *name == call.name()
                && matches!(rule, Held | HeldWhen(..) | Gate(_))
        })
}

/// The problems of the tool definitions in `source` (`kernel/tools/defs.rs`): a tool whose body
/// calls a gate function held to a step-up must belong to a definition that declares
/// `authority: true` (thirty-seventh review AD8). The definitions are read from the syntax tree,
/// `..OTHER` included; a tool's definitions are those its `definition` method names.
fn tool_problems(source: &str) -> Vec<String> {
    #[derive(Default)]
    struct Named(Vec<String>);
    impl<'ast> Visit<'ast> for Named {
        fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
            if let Some(ident) = path.path.get_ident() {
                self.0.push(ident.to_string());
            }
        }
    }
    let parsed = syn::parse_file(source).expect("the tools parse");
    let mut declared: std::collections::BTreeMap<String, (Option<bool>, Option<String>)> =
        std::collections::BTreeMap::new();
    for item in &parsed.items {
        let syn::Item::Const(item) = item else {
            continue;
        };
        let syn::Expr::Struct(definition) = &*item.expr else {
            continue;
        };
        if !definition.path.is_ident("Definition") {
            continue;
        }
        let authority =
            definition
                .fields
                .iter()
                .find_map(|field| match (&field.member, &field.expr) {
                    (
                        syn::Member::Named(name),
                        syn::Expr::Lit(syn::ExprLit {
                            lit: syn::Lit::Bool(value),
                            ..
                        }),
                    ) if name == "authority" => Some(value.value),
                    _ => None,
                });
        let rest = definition.rest.as_deref().and_then(|rest| match rest {
            syn::Expr::Path(path) => path.path.get_ident().map(ToString::to_string),
            _ => None,
        });
        declared.insert(item.ident.to_string(), (authority, rest));
    }
    let authority_of = |name: &str| -> Option<bool> {
        let mut at = name.to_owned();
        for _ in 0..declared.len() {
            let (authority, rest) = declared.get(&at)?;
            if let Some(authority) = authority {
                return Some(*authority);
            }
            at = rest.clone()?;
        }
        None
    };
    let mut problems = Vec::new();
    for item in &parsed.items {
        let syn::Item::Impl(implemented) = item else {
            continue;
        };
        let is_tool = implemented
            .trait_
            .as_ref()
            .and_then(|(path, _)| path.segments.last())
            .is_some_and(|segment| segment.ident == "Tool");
        if !is_tool {
            continue;
        }
        let tool = match &*implemented.self_ty {
            syn::Type::Path(path) => path
                .path
                .segments
                .last()
                .map(|s| s.ident.to_string())
                .unwrap_or_default(),
            _ => String::new(),
        };
        let mut definitions = Named::default();
        let mut calls = Calls::default();
        for item in &implemented.items {
            let syn::ImplItem::Fn(function) = item else {
                continue;
            };
            if function.sig.ident == "definition" {
                definitions.visit_block(&function.block);
            } else {
                calls.visit_block(&function.block);
            }
        }
        let definitions: Vec<String> = definitions
            .0
            .into_iter()
            .filter(|name| declared.contains_key(name))
            .collect();
        if definitions.is_empty() {
            problems.push(format!("{tool}: no definition found"));
        }
        if let Some(gate) = calls.0.iter().find(|call| calls_a_step_up_gate(call)) {
            for definition in &definitions {
                if authority_of(definition) != Some(true) {
                    problems.push(format!(
                        "{tool} calls `{}`, a change of authority, but {definition} does not declare `authority: true`",
                        gate.path.join("::")
                    ));
                }
            }
        }
    }
    problems
}

/// Thirty-seventh review AD8: every tool whose body changes authority through the gate says so
/// in its definition — the executor then asks for the step-up, and the gate refuses a body bound
/// to a definition that does not.
#[test]
fn a_tool_that_changes_authority_declares_it() {
    let path = workspace().join("crates/corlith-kernel/src/tools/defs.rs");
    let source = std::fs::read_to_string(&path).expect("the tools' source");
    assert_eq!(tool_problems(&source), Vec::<String>::new());
    // The check finds a mislabelled tool, directly or through `..OTHER`.
    let mislabelled = |authority: &str| {
        format!(
            "const BLOCK: Definition = Definition {{ name: \"user.block\", authority: {authority}, effect: Effect::Write }};\n\
             const UNBLOCK: Definition = Definition {{ name: \"user.unblock\", ..BLOCK }};\n\
             struct Status(bool);\n\
             impl Tool<AppContext, Invoker> for Status {{\n\
                 fn definition(&self) -> &'static Definition {{ if self.0 {{ &BLOCK }} else {{ &UNBLOCK }} }}\n\
                 async fn commit(&self, ctx: &AppContext, invoker: &Invoker, id: Uuid) -> Result<()> {{\n\
                     governance::set_user_status(ctx, invoker.actor(), id, UserStatus::Blocked).await.map(drop)\n\
                 }}\n\
             }}\n"
        )
    };
    assert!(tool_problems(&mislabelled("true")).is_empty());
    let problems = tool_problems(&mislabelled("false"));
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems.iter().any(|p| p.contains("UNBLOCK")),
        "{problems:?}"
    );
}
