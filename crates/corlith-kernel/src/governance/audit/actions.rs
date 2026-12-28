//! Every audit action, each with who may read its records' targets and summaries
//! ([`Readers`]): one table, used by the writer ([`super::super::GovernanceLock::record`]
//! takes an [`AuditAction`], which only this table makes) and by the reader
//! ([`super::audit_log_for`] looks the stored name up here). A record whose action is not in
//! the table — one written by an older release under a name since retired — is shown to
//! readers who hold [`UNCLASSIFIED_READERS`] only (twenty-seventh review T1): visibility fails
//! closed.
//!
//! **Readers follow the data recorded, not the verb** (twenty-eighth review U1–U3):
//!
//! * [`Readers::Auditors`]: every holder of `audit.view`. Only actions whose target and summary
//!   carry nothing a visitor or another account is kept from elsewhere — each one is listed,
//!   with the reason, in this module's test, and a new one fails that test until it is added
//!   there deliberately.
//! * [`Readers::Holders`]: the holders of the permissions listed, who already read the same data
//!   in their own pages: addresses and redirects (some of them hidden from visitors: twenty-fifth
//!   review R8, twenty-sixth review S1), menus and their translated link titles, the placements
//!   (path conditions, pieces shown to some roles only) and their translations, files (a private
//!   file's name, owner and hash) and plugin settings.
//!
//! What every reader of the log is shown, whatever the action: who acted, when, which action,
//! and where from — the client address, the session's digest, the API token's id (never its
//! secret) and, for an import, the front it came through (thirty-seventh review AD6). A token's
//! id says which credential acted and nothing a visitor or another account is kept from: the
//! token's name and scope are on the token pages, for its owner and the token administrators.
//!
//! A change of a configuration document's translation is recorded under the action whose
//! readers are those of the document's own records ([`translation_update`]): the overlay
//! carries the original's texts.

use super::{AuditAction, Readers};
use crate::governance::PLUGIN_ADMINISTER;
use crate::governance::api_tokens::API_TOKENS_ADMINISTER;
use crate::media::MEDIA_ADMINISTER;
use crate::paths::{MENUS_ADMINISTER, PATHS_ADMINISTER, REDIRECTS_ADMINISTER};
use crate::themes::placements::PLACEMENTS_ADMINISTER;

/// Who may read a record of an action that is not in [`ALL`].
pub const UNCLASSIFIED_READERS: &[&str] = &[PATHS_ADMINISTER];
/// [`UNCLASSIFIED_READERS`] as readers.
const UNCLASSIFIED: Readers = Readers::Holders(UNCLASSIFIED_READERS);

/// Who may read address and redirect records.
const PATH_READERS: Readers = Readers::Holders(&[PATHS_ADMINISTER, REDIRECTS_ADMINISTER]);
/// Who may read menu records (their links' paths and titles).
const MENU_READERS: Readers =
    Readers::Holders(&[PATHS_ADMINISTER, REDIRECTS_ADMINISTER, MENUS_ADMINISTER]);
/// Who may read placement records: path conditions, and the titles and texts of pieces shown
/// to some roles only.
const PLACEMENT_READERS: Readers = Readers::Holders(&[PATHS_ADMINISTER, PLACEMENTS_ADMINISTER]);
/// Who may read file records: a private file's name, owner and hash are shown, outside the
/// log, to its owner and to whoever administers files; the log cannot tell the owner apart,
/// so it shows them to the latter.
const FILE_READERS: Readers = Readers::Holders(&[MEDIA_ADMINISTER]);
/// Who may read token records: a token's name is free text its creator chose, listed outside
/// the log to its owner and to whoever administers tokens; the log cannot tell the owner apart,
/// so it shows them to the latter (twenty-ninth review V1).
const TOKEN_READERS: Readers = Readers::Holders(&[API_TOKENS_ADMINISTER]);
/// Who may read plugin settings records (the values are whatever a plugin is configured with)
/// and the records that carry free text or the plugin manager's messages (a key's revocation
/// reason, a recovery's reason, a refusal's or a probation's text), which the plugin pages show
/// their administrators (twenty-ninth review V1).
const PLUGIN_READERS: Readers = Readers::Holders(&[PLUGIN_ADMINISTER]);

macro_rules! audit_actions {
    ($($(#[$doc:meta])* $constant:ident = $name:literal, $readers:expr;)*) => {
        $(
            $(#[$doc])*
            pub const $constant: AuditAction = AuditAction { name: $name, readers: $readers };
        )*
        /// Every audit action, in the order of this table.
        pub const ALL: &[AuditAction] = &[$($constant),*];
    };
}

use Readers::Auditors;

audit_actions! {
    // Accounts.
    USER_CREATE = "user.create", Auditors;
    USER_UPDATE = "user.update", Auditors;
    USER_STATUS = "user.status", Auditors;
    USER_PASSWORD = "user.password", Auditors;
    USER_DELETE = "user.delete", Auditors;
    /// A plugin gave an account a role until a moment, or took it back; or the site did because
    /// the plugin may not give it any more.
    USER_ROLE_LEND = "user.role.lend", Auditors;
    USER_ROLE_END = "user.role.end", Auditors;
    USER_VERIFY_EMAIL = "user.verify_email", Auditors;
    USER_PASSWORD_RESET = "user.password_reset", Auditors;
    USER_VERIFICATION_LINK = "user.verification_link", Auditors;
    USER_RESET_LINK = "user.reset_link", Auditors;
    /// An account asked for a link that confirms an address.
    USER_ADDRESS_LINK = "user.address_link", Auditors;
    /// An account used such a link: its address is confirmed, or another one.
    USER_ADDRESS = "user.address", Auditors;
    /// Sessions of an account ended by whoever administers accounts.
    USER_SESSIONS_END = "user.sessions.end", Auditors;
    /// The operator issued a link that signs an account in once.
    USER_SIGN_IN_LINK = "user.sign_in_link", Auditors;
    USER_SIGN_IN_LINK_USED = "user.sign_in_link.used", Auditors;
    USER_SELF_SERVICE_SUMMARY = "user.self_service_summary", Auditors;
    USER_SIGN_UP = "user.sign_up", Auditors;
    USER_SIGN_UPS_PRUNED = "user.sign_ups_pruned", Auditors;
    USER_RESEND_VERIFICATION = "user.resend_verification", Auditors;
    /// Someone else's account card changed.
    USER_CARD = "user.card", Auditors;
    TWO_STEP_BEGIN = "user.two_step.begin", Auditors;
    TWO_STEP_ENROL = "user.two_step.enrol", Auditors;
    TWO_STEP_CANCEL = "user.two_step.cancel", Auditors;
    TWO_STEP_RECOVERY_CODES = "user.two_step.recovery_codes", Auditors;
    TWO_STEP_REMOVE = "user.two_step.remove", Auditors;
    TWO_STEP_RESET = "user.two_step.reset", Auditors;
    TWO_STEP_RECOVERY_CODE_USED = "user.two_step.recovery_code_used", Auditors;
    TWO_STEP_ENROLMENT_CODE = "user.two_step.enrolment_code", Auditors;
    TWO_STEP_FAILED = "user.two_step.failed", Auditors;
    API_TOKEN_CREATE = "api.token.create", TOKEN_READERS;
    API_TOKEN_REVOKE = "api.token.revoke", TOKEN_READERS;
    // Agents.
    AGENT_CREATE = "agent.create", Auditors;
    AGENT_BUDGETS = "agent.budgets", Auditors;
    AGENT_PAUSE = "agent.pause", Auditors;
    AGENT_RESUME = "agent.resume", Auditors;
    AGENT_DELETE = "agent.delete", Auditors;
    AGENT_PAUSE_ALL = "agent.pause_all", Auditors;
    AGENT_RESUME_ALL = "agent.resume_all", Auditors;
    /// An agent used up a budget: once per agent, budget and day.
    AGENT_BUDGET_EXHAUSTED = "agent.budget.exhausted", Auditors;
    /// What tokens asked a person for, and what became of it: the request, the tool, the id of
    /// what it is about, the digest of the plan and who asked — never the input, the plan or the reason.
    APPROVAL_ASK = "approval.ask", Auditors;
    APPROVAL_APPROVE = "approval.approve", Auditors;
    APPROVAL_REFUSE = "approval.refuse", Auditors;
    /// How an approved request ended: done, failed with the kind of error, or not known.
    APPROVAL_OUTCOME = "approval.outcome", Auditors;
    /// A request that ended by itself: with its asker, past its time, turned off, or put back
    /// from a backup.
    APPROVAL_END = "approval.end", Auditors;
    APPROVAL_ENABLE = "approval.enable", Auditors;
    APPROVAL_DISABLE = "approval.disable", Auditors;
    /// A person began to carry out a plan the site assistant drew up; each step is recorded
    /// beside it as what it is, naming the plan.
    ASSISTANT_RUN = "site_assistant.run", Auditors;
    /// How far such a plan came.
    ASSISTANT_OUTCOME = "site_assistant.outcome", Auditors;
    /// A recorded change taken back: which record, beside the record of the change that did it.
    AUDIT_UNDO = "audit.undo", Auditors;
    // Roles and grants.
    ROLE_CREATE = "role.create", Auditors;
    ROLE_UPDATE = "role.update", Auditors;
    ROLE_DELETE = "role.delete", Auditors;
    ROLE_GRANTS = "role.grants", Auditors;
    ROLE_GRANTS_FORBIDDEN = "role.grants.forbidden", Auditors;
    ROLE_GRANTS_MOVE = "role.grants.move", Auditors;
    ROLE_GRANTS_RETIRE = "role.grants.retire", Auditors;
    ROLE_TWO_STEP = "role.two_step", Auditors;
    // The site and its configuration.
    SITE_KEY_RESET = "site.key_reset", Auditors;
    /// A new site set up with `corlith setup`: `begun`, then `completed` with its first account.
    SITE_SETUP = "site.setup", Auditors;
    /// The record of which stored files are named marked for this code after a rollback
    /// (`corlith db record-file-uses --as-this-version --yes`; thirty-fourth review AA10).
    FILE_USES_MARK = "site.file_uses.mark", Auditors;
    /// Maintenance mode turned on (with what `Retry-After` says, and the deploy that did) or off.
    MAINTENANCE_SET = "maintenance.set", Auditors;
    /// A deploy: recorded `attempted` before the migrations, then `completed` or `failed` with
    /// the step it stopped at.
    DEPLOY_RUN = "deploy.run", Auditors;
    /// A one-time step recorded as done — it ran, or someone says it needs no running — or as to
    /// be done again.
    DEPLOY_STEP = "deploy.step", Auditors;
    CONFIG_IMPORT = "config.import", Auditors;
    /// A translation of a configuration document whose records every auditor reads
    /// ([`translation_update`]).
    CONFIG_TRANSLATION_UPDATE = "config.translation.update", Auditors;
    INTERFACE_OVERRIDES_UPDATE = "interface.overrides.update", Auditors;
    LANGUAGE_SETTINGS_UPDATE = "language.settings.update", Auditors;
    CARD_SETTINGS_UPDATE = "card.settings.update", Auditors;
    EDITORIAL_SETTINGS_UPDATE = "editorial.settings.update", Auditors;
    SEARCH_SETTINGS_UPDATE = "search.settings.update", Auditors;
    SEARCH_REBUILD = "search.rebuild", Auditors;
    TEXT_FORMAT_UPDATE = "text.format.update", Auditors;
    TEXT_FORMAT_INSTALL = "text.format.install", Auditors;
    THEME_ACTIVATE = "theme.activate", Auditors;
    THEME_SETTINGS_UPDATE = "theme.settings.update", Auditors;
    DESIGN_SITE_UPDATE = "design.site.update", Auditors;
    THEME_PLACEMENTS_UPDATE = "theme.placements.update", PLACEMENT_READERS;
    /// A translation of the placements: their titles and text pieces.
    PLACEMENTS_TRANSLATION_UPDATE = "theme.placements.translation.update", PLACEMENT_READERS;
    LISTING_UPDATE = "listing.update", Auditors;
    LISTING_DELETE = "listing.delete", Auditors;
    // Content structure and editorial work.
    SUBTYPE_CREATE = "subtype.create", Auditors;
    SUBTYPE_UPDATE = "subtype.update", Auditors;
    SUBTYPE_DELETE = "subtype.delete", Auditors;
    SUBTYPE_RENAME = "subtype.rename", Auditors;
    PRESENTATION_UPDATE = "display.presentation.update", Auditors;
    ENTRY_FORM_UPDATE = "display.entry_form.update", Auditors;
    PRESENTATION_RESET = "display.presentation.reset", Auditors;
    ENTRY_FORM_RESET = "display.entry_form.reset", Auditors;
    STAGE_SET_UPDATE = "stage_set.update", Auditors;
    STAGE_SET_DELETE = "stage_set.delete", Auditors;
    CONTENT_STAGE_MOVE = "content.stage.move", Auditors;
    CONTENT_SCHEDULE_SET = "content.schedule.set", Auditors;
    CONTENT_PREVIEW_LINK = "content.preview_link", Auditors;
    CONTENT_SCHEDULE_CANCEL = "content.schedule.cancel", Auditors;
    CONTENT_SCHEDULE_RUN = "content.schedule.run", Auditors;
    CONTENT_SCHEDULE_SKIP = "content.schedule.skip", Auditors;
    /// An item deleted: how many revisions went and the newest one's hash (the record of a
    /// content save, condition 2: `crate::revisions`).
    CONTENT_DELETE = "content.delete", Auditors;
    /// An item's oldest revisions trimmed (the card revision trim): how many and the newest
    /// one's hash.
    CONTENT_REVISIONS_TRIM = "content.revisions.trim", Auditors;
    /// An item published other than by a stage move: its revision and the revision's hash
    /// (condition 4).
    CONTENT_PUBLISH = "content.publish", Auditors;
    /// An item unpublished other than by a stage move: the same.
    CONTENT_UNPUBLISH = "content.unpublish", Auditors;
    /// Every item's chain head recorded (forty-second review AI1): how many items and the
    /// digest of their rows in `content_heads`.
    CONTENT_HEADS = "content.heads", Auditors;
    /// A retired stable key released by the operator, so a later item may take it (forty-third
    /// review AJ3): the type and the key.
    CONTENT_KEY_RELEASE = "content.key_release", Auditors;
    /// A run of `content.import` (forty-first review, the record of a content save, condition
    /// 4; forty-fifth review AL3): recorded `started` before anything is written and `completed`
    /// after, each naming the run; the `completed` one with how many items were created and
    /// updated, the menus changed, the ids of the revisions written and a digest over every
    /// (item, revision, hash) of them.
    CONTENT_IMPORT = "content.import", Auditors;
    /// A run of `content.export` (forty-fifth review AL4): every keyed item read past every view
    /// check, unpublished ones and values access hides included; how many items, terms, menus
    /// and files were written.
    CONTENT_EXPORT = "content.export", Auditors;
    /// Changes brought from a preview (`corlith preview promote`): recorded `started` before
    /// anything is written and `completed` or `failed` after, each naming the preview, the run
    /// and the digest of its plan; the last one with the documents, the ids of the revisions
    /// written and how much was deleted.
    PREVIEW_PROMOTE = "preview.promote", Auditors;
    /// The database of a preview became this site's own (`corlith preview adopt`).
    PREVIEW_ADOPT = "preview.adopt", Auditors;
    /// A run of `import.run`: recorded `started` before anything is written (naming the source,
    /// the old site and the file's digest) and `completed` after, each naming the run; the
    /// `completed` one with how it ended and its counts. Every revision it writes names the
    /// foreign id in its log.
    IMPORT_RUN = "import.run", Auditors;
    /// A rollback of an import: `started` before anything is deleted and `completed` after, with
    /// how much was deleted and kept. Each deletion is recorded on its own too.
    IMPORT_ROLLBACK = "import.rollback", Auditors;
    /// A waiting content record whose actor the runner cannot read: carried as this record — the
    /// row's id, its item, the action named, why, and what the row said, bounded and marked
    /// unverified (forty-fourth review AK4) — so it neither blocks the records behind it nor
    /// disappears (forty-third review
    /// AJ4).
    CONTENT_RECORD_INVALID = "content.record_invalid", Auditors;
    // Plugins.
    PLUGIN_INSTALL = "plugin.install", Auditors;
    PLUGIN_STAGE = "plugin.stage", Auditors;
    PLUGIN_INSTALL_REFUSED = "plugin.install_refused", PLUGIN_READERS;
    PLUGIN_CATALOGUE = "plugin.catalogue", Auditors;
    PLUGIN_ENABLE = "plugin.enable", Auditors;
    PLUGIN_APPROVE = "plugin.approve", Auditors;
    PLUGIN_REJECT = "plugin.reject", Auditors;
    PLUGIN_DISABLE = "plugin.disable", Auditors;
    PLUGIN_UNINSTALL = "plugin.uninstall", Auditors;
    PLUGIN_RECOVER = "plugin.recover", PLUGIN_READERS;
    PLUGIN_ACTIVATE = "plugin.activate", Auditors;
    PLUGIN_ROLLBACK = "plugin.rollback", Auditors;
    PLUGIN_SETTINGS = "plugin.settings", PLUGIN_READERS;
    PLUGIN_KEY_REVOKED = "plugin.key_revoked", PLUGIN_READERS;
    PLUGIN_PROBATION_FAILED = "plugin.probation_failed", PLUGIN_READERS;
    PLUGIN_PROMOTE_SOAKED = "plugin.promote_soaked", Auditors;
    PLUGIN_UNAUTHENTICATED_LEDGER = "plugin.ledger_unauthenticated", Auditors;
    PLUGIN_ADOPT_LEDGER_KEY = "plugin.ledger_key.adopt", Auditors;
    // Operations.
    JOB_RETRY = "job.retry", Auditors;
    JOB_CANCEL = "job.cancel", Auditors;
    JOB_PURGE = "job.purge", Auditors;
    /// Due jobs run at once from the command line.
    JOB_RUN_DUE = "job.run_due", Auditors;
    JOB_QUEUE_PAUSE = "job.queue.pause", Auditors;
    JOB_QUEUE_RESUME = "job.queue.resume", Auditors;
    CACHE_CLEAR = "cache.clear", Auditors;
    CACHE_INVALIDATE = "cache.invalidate", Auditors;
    CACHE_WARM = "cache.warm", Auditors;
    /// An entry of the key/value store written or removed by the operator: which one, never its
    /// value. Whoever kept it there may say who or what in its name.
    STATE_SET = "state.set", Readers::Administrators;
    STATE_DELETE = "state.delete", Readers::Administrators;
    MAIL_SUPPRESS = "mail.suppress", Auditors;
    MAIL_UNSUPPRESS = "mail.unsuppress", Auditors;
    MAIL_TEST = "mail.test", Auditors;
    MAIL_SENDER_ADD = "mail.sender.add", Auditors;
    MAIL_SENDER_CONFIRM = "mail.sender.confirm", Auditors;
    MAIL_SENDER_REMOVE = "mail.sender.remove", Auditors;
    MEDIA_UPLOAD = "media.upload", FILE_READERS;
    /// Made renditions removed, or missing ones made: which renditions and how many files.
    MEDIA_RENDITIONS_FLUSH = "media.renditions.flush", Auditors;
    MEDIA_RENDITIONS_BUILD = "media.renditions.build", Auditors;
    /// What a failed operation's error said (truncated), beside the operation's own record,
    /// which names the error's kind only: for an investigation with full authority
    /// (thirtieth review W6).
    FAILURE_DETAIL = "audit.failure_detail", Readers::Administrators;
    MEDIA_DELETE = "media.delete", FILE_READERS;
    /// What plugins keep about one person, read or deleted (never whose).
    PERSONAL_EXPORT = "personal.export", Readers::Administrators;
    PERSONAL_ERASE = "personal.erase", Readers::Administrators;
    /// The whole site copied into a backup, copied without personal data, or put back from one:
    /// what the operator took out of the site or brought into it.
    BACKUP_CREATE = "backup.create", Readers::Administrators;
    /// An administrator, or the operator, asked for the scheduled backup to be made now.
    BACKUP_START = "backup.start", Readers::Administrators;
    BACKUP_SANITISE = "backup.sanitise", Readers::Administrators;
    BACKUP_RESTORE = "backup.restore", Readers::Administrators;
    /// An administrator's erasure of a file whatever names it (thirty-second review Y1).
    MEDIA_PURGE = "media.purge", FILE_READERS;
    /// The outside services whose films play on the site's pages.
    MEDIA_FILMS_UPDATE = "media.films.update", Auditors;
    /// The image renditions, with what was there before and after.
    MEDIA_RENDITIONS_UPDATE = "media.renditions.update", Auditors;
    // Addresses, redirects and menus.
    ALIAS_UPDATE = "paths.alias.update", PATH_READERS;
    ALIAS_DELETE = "paths.alias.delete", PATH_READERS;
    ALIAS_REGENERATE = "paths.alias.regenerate", PATH_READERS;
    ALIAS_FOLLOW = "paths.alias.follow", PATH_READERS;
    ALIAS_EVICT = "paths.alias.evict", PATH_READERS;
    PATTERN_UPDATE = "paths.pattern.update", PATH_READERS;
    PATHS_SETTINGS_UPDATE = "paths.settings.update", PATH_READERS;
    REDIRECT_CREATE = "redirect.create", PATH_READERS;
    REDIRECT_UPDATE = "redirect.update", PATH_READERS;
    REDIRECT_DELETE = "redirect.delete", PATH_READERS;
    REDIRECT_PRUNE = "redirect.prune", PATH_READERS;
    MENU_CREATE = "menu.create", MENU_READERS;
    MENU_UPDATE = "menu.update", MENU_READERS;
    MENU_DELETE = "menu.delete", MENU_READERS;
    MENU_INSTALL = "menu.install", MENU_READERS;
    /// A translation of a menu: its label and its links' titles.
    MENU_TRANSLATION_UPDATE = "menu.translation.update", MENU_READERS;
    /// A translation of a configuration document [`DOCUMENTS`] does not classify, or whose
    /// original's readers no other translation action has: read as an unknown action's records
    /// (twenty-ninth review V2: the dispatch fails closed).
    CONFIG_TRANSLATION_UNCLASSIFIED = "config.translation.unclassified", UNCLASSIFIED;
}

/// Every kind of configuration document, by the prefix its names start with (as its schema
/// declares it), with the readers of its own records — those its translation is read by: the
/// overlay carries the original's texts. The longest prefix that matches decides.
/// `every_translatable_document_kind_is_read_by_its_originals_readers`
/// (`kernel/tests/audit_translations.rs`) fails for a registered schema that is not here.
pub const DOCUMENTS: &[(&str, Readers)] = &[
    // The site's name is shown on every page; its changes are not recorded.
    (crate::context::SITE_CONFIG, Auditors),
    ("editorial.", EDITORIAL_SETTINGS_UPDATE.readers),
    ("language.", LANGUAGE_SETTINGS_UPDATE.readers),
    (corlith_listing::DOCUMENT_PREFIX, LISTING_UPDATE.readers),
    (crate::stages::DOCUMENT_PREFIX, STAGE_SET_UPDATE.readers),
    ("search.settings", SEARCH_SETTINGS_UPDATE.readers),
    ("card.settings", CARD_SETTINGS_UPDATE.readers),
    (crate::films::DOCUMENT, MEDIA_FILMS_UPDATE.readers),
    (crate::renditions::DOCUMENT, MEDIA_RENDITIONS_UPDATE.readers),
    (
        corlith_theme::placements::PLACEMENTS_DOCUMENT,
        THEME_PLACEMENTS_UPDATE.readers,
    ),
    (
        crate::themes::DOCUMENT_PREFIX,
        THEME_SETTINGS_UPDATE.readers,
    ),
    ("design.", DESIGN_SITE_UPDATE.readers),
    ("interface.", INTERFACE_OVERRIDES_UPDATE.readers),
    ("paths.", PATTERN_UPDATE.readers),
    (corlith_paths::menu::MENU_PREFIX, MENU_UPDATE.readers),
    (crate::text::FORMAT_PREFIX, TEXT_FORMAT_UPDATE.readers),
    ("subtype.", SUBTYPE_UPDATE.readers),
    (
        corlith_display::document::PRESENTATION_PREFIX,
        PRESENTATION_UPDATE.readers,
    ),
    (
        corlith_display::document::ENTRY_FORM_PREFIX,
        ENTRY_FORM_UPDATE.readers,
    ),
];

/// The actions a translation is recorded under, one per set of readers.
const TRANSLATIONS: [AuditAction; 3] = [
    CONFIG_TRANSLATION_UPDATE,
    MENU_TRANSLATION_UPDATE,
    PLACEMENTS_TRANSLATION_UPDATE,
];

/// The readers of the records of configuration document `name`, if [`DOCUMENTS`] classifies it.
pub fn document_readers(name: &str) -> Option<Readers> {
    DOCUMENTS
        .iter()
        .filter(|(prefix, _)| name.starts_with(prefix))
        .max_by_key(|(prefix, _)| prefix.len())
        .map(|(_, readers)| *readers)
}

/// The action that records a change of the translation of configuration document `original`:
/// the one whose readers are those of the original's own records, since the overlay carries
/// the original's texts and their translations (twenty-eighth review U1). A document
/// [`DOCUMENTS`] does not classify, or whose readers no translation action has, is recorded
/// under [`CONFIG_TRANSLATION_UNCLASSIFIED`] (twenty-ninth review V2): never the open action by
/// default.
pub fn translation_update(original: &str) -> AuditAction {
    document_readers(original)
        .and_then(|readers| {
            TRANSLATIONS
                .into_iter()
                .find(|action| action.readers == readers)
        })
        .unwrap_or(CONFIG_TRANSLATION_UNCLASSIFIED)
}

/// Who may read the records of the action named `name` (stored) with target `target`, failing
/// closed for a name not in [`ALL`].
///
/// Records of [`CONFIG_TRANSLATION_UPDATE`] are decided by their target too (twenty-ninth review
/// V3): before the twenty-eighth review's U1, the translations of menus and of the placements
/// were recorded under it as well, and the stored action of a record is never rewritten (the
/// chain hashes it). The target names the overlay, hence the original, which decides as for a
/// record written today ([`translation_update`]); a target that names no overlay fails closed.
pub fn readers_of(name: &str, target: &str) -> Readers {
    if name == CONFIG_TRANSLATION_UPDATE.name {
        return corlith_entity::config_translation::overlay_target(target)
            .map_or(UNCLASSIFIED, |(_, original)| {
                translation_update(original).readers
            });
    }
    ALL.iter()
        .find(|action| action.name == name)
        .map_or(UNCLASSIFIED, |action| action.readers)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The actions every holder of `audit.view` reads, each with why its target and summary
    /// carry nothing a visitor or another account is kept from elsewhere. Reviewed one by one
    /// (twenty-eighth review U3): an action is added here deliberately, never by default.
    /// Accounts' email addresses and listings' definitions are here by the owner's decision
    /// still to be taken (docs/ROADMAP.md, "Owner decisions").
    const READ_BY_EVERY_AUDITOR: &[(&str, &str)] = &[
        (
            "user.create",
            "the account's name, email address (owner decision), status and roles",
        ),
        ("user.update", "the same, before and after"),
        ("user.status", "the account's status"),
        ("user.password", "only that the password changed"),
        (
            "approval.ask",
            "a request's id, its tool, the id of what it is about and the digest of its plan; never what was asked",
        ),
        (
            "approval.approve",
            "the same, and the ids of the account, the agent and the token that asked",
        ),
        ("approval.refuse", "the same; never the note"),
        (
            "approval.outcome",
            "the same, and done or the kind of the error",
        ),
        (
            "approval.end",
            "the request, the tool, why it ended by itself and who asked",
        ),
        ("approval.enable", "only that tokens may ask"),
        (
            "approval.disable",
            "that tokens may not ask, and how many requests ended",
        ),
        (
            "site_assistant.run",
            "a plan's id and digest and the names of its tools; never what was said or drafted",
        ),
        (
            "site_assistant.outcome",
            "the same id, how many steps were done, how it ended and the kind of the error",
        ),
        (
            "audit.undo",
            "the id and the action of the record undone; never its target or summary",
        ),
        (
            "user.role.end",
            "an account, its role, the plugin that gave it and until when",
        ),
        (
            "user.role.lend",
            "an account, its role, the plugin that gave it and until when",
        ),
        (
            "user.delete",
            "the deleted account, as user.create, and the names of its agents",
        ),
        ("user.verify_email", "the account's status"),
        ("user.password_reset", "only that the password changed"),
        ("user.verification_link", "the pending account's status"),
        ("user.reset_link", "the account's status"),
        (
            "user.address_link",
            "the account's status; never the address asked for, nor whether somebody has it",
        ),
        (
            "user.address",
            "the account's address before and after, as user.update, and the id of a sign-up it ended",
        ),
        ("user.sessions.end", "whether one session or every one"),
        (
            "agent.create",
            "the agent's id and limits and its owner's name; its name holds letters, digits, `-` and `_` only",
        ),
        (
            "agent.budgets",
            "the agent's id and its limits, before and after",
        ),
        ("agent.pause", "the agent's id"),
        ("agent.resume", "the agent's id"),
        (
            "agent.delete",
            "the agent's id, its owner's name and how many tokens ended",
        ),
        ("agent.pause_all", "nothing beyond the action"),
        ("agent.resume_all", "nothing beyond the action"),
        (
            "agent.budget.exhausted",
            "the agent's id, which budget and its limit",
        ),
        (
            "user.sign_in_link",
            "whether it was issued for recovery and until when, never the link",
        ),
        (
            "user.sign_in_link.used",
            "whether it was issued for recovery",
        ),
        (
            "user.self_service_summary",
            "counts, the window's start and account ids",
        ),
        ("user.sign_up", "the pending account's status"),
        ("user.sign_ups_pruned", "a count"),
        (
            "user.resend_verification",
            "whether it was sent or throttled, and for how long; a failure's kind, never its text",
        ),
        (
            "user.card",
            "the card's field keys, ids, revision, language and state, never their values; a \
             failure's kind, never its text (twenty-ninth review V1)",
        ),
        ("user.two_step.begin", "whether a method was replaced"),
        ("user.two_step.enrol", "whether a method was replaced"),
        ("user.two_step.cancel", "nothing"),
        ("user.two_step.recovery_codes", "nothing"),
        ("user.two_step.remove", "whether a method was held"),
        ("user.two_step.reset", "whether a method was held"),
        (
            "user.two_step.recovery_code_used",
            "how many codes are left",
        ),
        ("user.two_step.enrolment_code", "where the code came from"),
        ("user.two_step.failed", "a count of failures"),
        ("job.run_due", "how many jobs ran and how they ended"),
        (
            "media.renditions.flush",
            "a rendition's name and how many were removed",
        ),
        (
            "media.renditions.build",
            "a rendition's name and how many were queued",
        ),
        ("role.create", "a role's name and label"),
        ("role.update", "a role, before and after"),
        ("role.delete", "a role and its grants"),
        ("role.grants", "permission names granted and revoked"),
        ("role.grants.forbidden", "permission names revoked"),
        (
            "role.grants.move",
            "permission names and a subtype's rename",
        ),
        ("role.grants.retire", "permission names and why"),
        ("role.two_step", "whether the role requires two steps"),
        ("site.setup", "the word begun or completed"),
        ("site.key_reset", "which key and how many sessions"),
        ("site.file_uses.mark", "two version numbers"),
        (
            "maintenance.set",
            "on or off, a number of seconds and a deploy's random id",
        ),
        (
            "deploy.run",
            "a random id, counts, the name of the step it stopped at and a failure's kind, never \
             its text",
        ),
        ("deploy.step", "a one-time step's name and how it was done"),
        (
            "config.import",
            "configuration document names, never their content",
        ),
        (
            "config.translation.update",
            "overlays of documents whose own records every auditor reads (translation_update); \
             older records of other overlays are decided by their target (readers_of)",
        ),
        (
            "interface.overrides.update",
            "interface messages, the same for every visitor",
        ),
        (
            "language.settings.update",
            "the site's languages, their prefixes, host names, states, resolution and fallbacks",
        ),
        (
            "card.settings.update",
            "which card fields are shown and to whom",
        ),
        (
            "media.films.update",
            "the outside services whose films play on the site's pages",
        ),
        (
            "media.renditions.update",
            "the image renditions, before and after",
        ),
        ("editorial.settings.update", "the site's time zone"),
        (
            "search.settings.update",
            "which fields are searched, and the page size",
        ),
        ("search.rebuild", "nothing"),
        ("text.format.update", "a text format's rules"),
        ("text.format.install", "a text format's rules"),
        ("theme.activate", "which theme, and its version"),
        (
            "theme.settings.update",
            "the theme's tokens, options and public logo",
        ),
        (
            "design.site.update",
            "the site's colours, fonts, sizes and shared looks, all in its public sheet, and their titles",
        ),
        (
            "listing.update",
            "the listing's definition; its page path answers for every visitor (owner decision on its filter values)",
        ),
        ("listing.delete", "the same"),
        (
            "subtype.create",
            "a subtype's labels and fields: structure, not content",
        ),
        ("subtype.update", "the same, before and after"),
        ("subtype.delete", "the same"),
        (
            "subtype.rename",
            "a subtype's old and new names and the documents renamed",
        ),
        (
            "display.presentation.update",
            "how a subtype is presented: structure, not content",
        ),
        (
            "display.entry_form.update",
            "how a subtype is edited: structure, not content",
        ),
        ("display.presentation.reset", "the same"),
        ("display.entry_form.reset", "the same"),
        (
            "stage_set.update",
            "a stage set's definition: names, labels, subtypes and flags",
        ),
        ("stage_set.delete", "the same"),
        (
            "content.stage.move",
            "an item's id, its stage set and revision; never the move, its stages, title or \
             note, which only whoever may view the item unpublished sees (twenty-ninth review V1)",
        ),
        (
            "content.schedule.set",
            "an item's id, publish or unpublish, and the revision; never when (twenty-ninth \
             review V1)",
        ),
        ("content.schedule.cancel", "the same, or why and how many"),
        (
            "content.preview_link",
            "an item's id, a preview link's id and whether it was made or withdrawn; never its \
             address, which shows the item",
        ),
        (
            "content.schedule.run",
            "the same and the schedule's id and state, with one of the module's fixed outcome \
             texts, never an error's text",
        ),
        ("content.schedule.skip", "the same"),
        (
            "content.delete",
            "an item's id, how many revisions went and the newest one's hash; never its title, \
             stage or fields, which only whoever may view the item sees",
        ),
        ("content.revisions.trim", "the same"),
        (
            "content.publish",
            "an item's id, its revision's id and hash; never its title, stage or fields: that \
             it is published now any visitor sees, and an unpublished one's id says nothing of it",
        ),
        ("content.unpublish", "the same"),
        (
            "content.heads",
            "how many items and a digest of their chain heads: no item, title or value",
        ),
        (
            "content.key_release",
            "a content type's or term set's name, a released key and the id of the item that held it: no title or value",
        ),
        (
            "content.import",
            "the run's id and phase, counts, the menus changed by name, the ids of the revisions written and a digest of their ids and hashes: no title or value",
        ),
        (
            "content.export",
            "counts of the items, terms, menus and files written: no title or value",
        ),
        (
            "preview.promote",
            "a preview's id and the name the operator gave it, the run's id and phase, a digest, the names of configuration documents, the ids of the revisions written and counts: no title or value",
        ),
        ("preview.adopt", "a preview's id"),
        (
            "import.run",
            "the run's id, phase and state, the source's name, the old site's address, the file's digest and counts: no title or value",
        ),
        (
            "import.rollback",
            "the run's id, phase and state, and how much was deleted and kept: no title or value",
        ),
        (
            "content.record_invalid",
            "a waiting record's row id, its item's id, the action it named, why it was carried as invalid, and what the row said — its `by` and `summary`, bounded and marked unverified, which a writer to the database chose and may hold a title or a value",
        ),
        ("plugin.install", "a plugin's id, version and signer"),
        ("plugin.stage", "the same"),
        (
            "plugin.catalogue",
            "the address plugins are looked up at (a site setting), and whether that is done daily",
        ),
        (
            "plugin.enable",
            "a plugin's grants, consent digest and the hooks it may no longer use",
        ),
        ("plugin.approve", "the same, and the version"),
        ("plugin.reject", "a plugin's candidate version"),
        ("plugin.disable", "a plugin's id, version and consent"),
        ("plugin.uninstall", "a plugin's id and what was removed"),
        ("plugin.activate", "a plugin's version and grants"),
        ("plugin.rollback", "the same"),
        ("plugin.promote_soaked", "a plugin's version and grants"),
        ("plugin.ledger_unauthenticated", "a site setting"),
        ("plugin.ledger_key.adopt", "the ledger's head"),
        (
            "job.retry",
            "a job's type, queue and state, never its payload; a failure's kind",
        ),
        ("job.cancel", "the same"),
        ("job.purge", "which jobs, and how many"),
        ("job.queue.pause", "a queue's name"),
        ("job.queue.resume", "the same"),
        ("cache.clear", "its scope, and a failure's kind"),
        (
            "cache.invalidate",
            "cache tags: kinds of things with their ids or configuration names",
        ),
        ("cache.warm", "how many pages, and a failure's kind"),
        (
            "mail.suppress",
            "an email address (owner decision); a failure's kind",
        ),
        ("mail.unsuppress", "the same"),
        ("mail.sender.add", "the same"),
        ("mail.sender.confirm", "the same address"),
        ("mail.sender.remove", "the same"),
        (
            "mail.test",
            "an email address (owner decision), the transport and a failure's kind, never the \
             transport's error text (twenty-ninth review V1)",
        ),
    ];

    /// Twenty-seventh review T1, twenty-eighth review U3: every action is in the table once,
    /// and the actions every auditor reads are exactly the reviewed list above — a new action,
    /// or one moved to every auditor, fails here until it is added to the list deliberately.
    /// Every other action names its readers. An action outside the table cannot be recorded at
    /// all (`record` takes an [`AuditAction`], which only this table makes), and a stored name
    /// outside it reads as [`UNCLASSIFIED_READERS`].
    #[test]
    fn every_audit_action_is_classified_once() {
        let mut names = std::collections::BTreeSet::new();
        let reviewed: std::collections::BTreeSet<&str> = READ_BY_EVERY_AUDITOR
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(reviewed.len(), READ_BY_EVERY_AUDITOR.len(), "listed twice");
        for action in ALL {
            assert!(names.insert(action.name), "{} is listed twice", action.name);
            assert!(
                action.name.contains('.')
                    && action
                        .name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c == '.' || c == '_'),
                "{} is not an action name",
                action.name
            );
            if *action != CONFIG_TRANSLATION_UPDATE {
                assert_eq!(
                    readers_of(action.name, ""),
                    action.readers,
                    "{}",
                    action.name
                );
            }
            match action.readers {
                Readers::Auditors => assert!(
                    reviewed.contains(action.name),
                    "U3: {} is read by every auditor but is not in the reviewed list",
                    action.name
                ),
                Readers::Holders(readers) => {
                    assert!(
                        !reviewed.contains(action.name),
                        "{} is in the reviewed list but names its readers",
                        action.name
                    );
                    assert!(!readers.is_empty(), "{} has no reader", action.name);
                }
                Readers::Administrators => assert!(
                    !reviewed.contains(action.name),
                    "{} is in the reviewed list but is read by administrators only",
                    action.name
                ),
            }
        }
        for name in &reviewed {
            assert!(names.contains(name), "{name} is reviewed but not an action");
        }
        assert_eq!(
            readers_of("paths.alias.renamed_since", "/a"),
            Readers::Holders(UNCLASSIFIED_READERS),
            "an unknown action fails closed"
        );
        assert_eq!(readers_of("", ""), Readers::Holders(UNCLASSIFIED_READERS));
    }

    /// Twenty-eighth review U1: a translation is recorded under an action whose readers are
    /// those of its original's own records.
    #[test]
    fn a_translation_is_read_by_the_readers_of_its_original() {
        let menu = corlith_paths::menu::document("main");
        assert_eq!(translation_update(&menu).readers(), MENU_UPDATE.readers());
        assert_eq!(
            translation_update(corlith_theme::placements::PLACEMENTS_DOCUMENT).readers(),
            THEME_PLACEMENTS_UPDATE.readers()
        );
        assert_eq!(
            translation_update("listing.news").readers(),
            LISTING_UPDATE.readers()
        );
        assert_eq!(
            translation_update("stage_set.editorial").readers(),
            STAGE_SET_UPDATE.readers()
        );
        assert_eq!(
            translation_update(crate::context::SITE_CONFIG),
            CONFIG_TRANSLATION_UPDATE
        );
    }

    /// Twenty-ninth review V2: a document the table does not classify is recorded under the
    /// readers of an unknown action's records, never under the action every auditor reads; and
    /// so is one whose readers no translation action has.
    #[test]
    fn a_translation_of_an_unclassified_document_fails_closed() {
        for original in ["plugin_widget.settings", "site", "", "secrets.vault"] {
            assert_eq!(
                translation_update(original),
                CONFIG_TRANSLATION_UNCLASSIFIED,
                "{original}"
            );
        }
        assert_eq!(
            CONFIG_TRANSLATION_UNCLASSIFIED.readers(),
            Readers::Holders(UNCLASSIFIED_READERS)
        );
        // Addresses' readers have no translation action of their own.
        assert_eq!(
            translation_update("paths.settings"),
            CONFIG_TRANSLATION_UNCLASSIFIED
        );
        // The longest prefix decides: the placements are not a theme's settings.
        assert_eq!(
            translation_update("theme.settings.harbour"),
            CONFIG_TRANSLATION_UPDATE
        );
        assert_eq!(
            translation_update(corlith_theme::placements::PLACEMENTS_DOCUMENT),
            PLACEMENTS_TRANSLATION_UPDATE
        );
    }

    /// Twenty-ninth review V3: a record of `config.translation.update` written before the
    /// twenty-eighth review's U1 — a menu's or the placements' overlay — is read by the readers
    /// of its original, decided by its stored target; one of a document every auditor reads
    /// stays open; a target that names no overlay fails closed.
    #[test]
    fn older_translation_records_are_read_by_their_originals_readers() {
        let name = CONFIG_TRANSLATION_UPDATE.name;
        assert_eq!(
            readers_of(name, "config_translation.fr.menu.main"),
            MENU_UPDATE.readers()
        );
        assert_eq!(
            readers_of(name, "config_translation.pt_br.theme.placements"),
            THEME_PLACEMENTS_UPDATE.readers()
        );
        assert_eq!(
            readers_of(name, "config_translation.fr.listing.news"),
            Readers::Auditors
        );
        assert_eq!(
            readers_of(name, "config_translation.fr.system.site"),
            Readers::Auditors
        );
        for target in [
            "",
            "menu.main",
            "config_translation.fr",
            "config_translation..x",
        ] {
            assert_eq!(readers_of(name, target), UNCLASSIFIED, "{target}");
        }
    }
}
