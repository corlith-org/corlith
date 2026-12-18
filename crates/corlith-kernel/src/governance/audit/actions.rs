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
//! A change of a configuration document's translation is recorded under the action whose
//! readers are those of the document's own records ([`translation_update`]): the overlay
//! carries the original's texts.

use super::{AuditAction, Readers};
use crate::governance::PLUGIN_ADMINISTER;
use crate::media::MEDIA_ADMINISTER;
use crate::paths::{MENUS_ADMINISTER, PATHS_ADMINISTER, REDIRECTS_ADMINISTER};
use crate::themes::placements::PLACEMENTS_ADMINISTER;

/// Who may read a record of an action that is not in [`ALL`].
pub const UNCLASSIFIED_READERS: &[&str] = &[PATHS_ADMINISTER];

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
/// Who may read plugin settings records: the values are whatever a plugin is configured with.
const PLUGIN_SETTINGS_READERS: Readers = Readers::Holders(&[PLUGIN_ADMINISTER]);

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
    USER_VERIFY_EMAIL = "user.verify_email", Auditors;
    USER_PASSWORD_RESET = "user.password_reset", Auditors;
    USER_VERIFICATION_LINK = "user.verification_link", Auditors;
    USER_RESET_LINK = "user.reset_link", Auditors;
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
    API_TOKEN_CREATE = "api.token.create", Auditors;
    API_TOKEN_REVOKE = "api.token.revoke", Auditors;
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
    CONTENT_SCHEDULE_CANCEL = "content.schedule.cancel", Auditors;
    CONTENT_SCHEDULE_RUN = "content.schedule.run", Auditors;
    CONTENT_SCHEDULE_SKIP = "content.schedule.skip", Auditors;
    // Plugins.
    PLUGIN_INSTALL = "plugin.install", Auditors;
    PLUGIN_STAGE = "plugin.stage", Auditors;
    PLUGIN_INSTALL_REFUSED = "plugin.install_refused", Auditors;
    PLUGIN_ENABLE = "plugin.enable", Auditors;
    PLUGIN_APPROVE = "plugin.approve", Auditors;
    PLUGIN_REJECT = "plugin.reject", Auditors;
    PLUGIN_DISABLE = "plugin.disable", Auditors;
    PLUGIN_UNINSTALL = "plugin.uninstall", Auditors;
    PLUGIN_RECOVER = "plugin.recover", Auditors;
    PLUGIN_ACTIVATE = "plugin.activate", Auditors;
    PLUGIN_ROLLBACK = "plugin.rollback", Auditors;
    PLUGIN_SETTINGS = "plugin.settings", PLUGIN_SETTINGS_READERS;
    PLUGIN_KEY_REVOKED = "plugin.key_revoked", Auditors;
    PLUGIN_PROBATION_FAILED = "plugin.probation_failed", Auditors;
    PLUGIN_PROMOTE_SOAKED = "plugin.promote_soaked", Auditors;
    PLUGIN_UNAUTHENTICATED_LEDGER = "plugin.ledger_unauthenticated", Auditors;
    PLUGIN_ADOPT_LEDGER_KEY = "plugin.ledger_key.adopt", Auditors;
    // Operations.
    JOB_RETRY = "job.retry", Auditors;
    JOB_CANCEL = "job.cancel", Auditors;
    JOB_PURGE = "job.purge", Auditors;
    CACHE_CLEAR = "cache.clear", Auditors;
    MAIL_SUPPRESS = "mail.suppress", Auditors;
    MAIL_UNSUPPRESS = "mail.unsuppress", Auditors;
    MAIL_TEST = "mail.test", Auditors;
    MEDIA_UPLOAD = "media.upload", FILE_READERS;
    MEDIA_DELETE = "media.delete", FILE_READERS;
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
}

/// The action that records a change of the translation of configuration document `original`:
/// the one whose readers are those of the original's own records, since the overlay carries
/// the original's texts and their translations (twenty-eighth review U1).
pub fn translation_update(original: &str) -> AuditAction {
    if original.starts_with(corlith_paths::menu::MENU_PREFIX) {
        MENU_TRANSLATION_UPDATE
    } else if original == corlith_theme::placements::PLACEMENTS_DOCUMENT {
        PLACEMENTS_TRANSLATION_UPDATE
    } else {
        CONFIG_TRANSLATION_UPDATE
    }
}

/// Who may read the records of the action named `name` (stored), failing closed for a name
/// not in [`ALL`].
pub fn readers_of(name: &str) -> Readers {
    ALL.iter()
        .find(|action| action.name == name)
        .map_or(Readers::Holders(UNCLASSIFIED_READERS), |action| {
            action.readers
        })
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
        ("user.delete", "the deleted account, as user.create"),
        ("user.verify_email", "the account's status"),
        ("user.password_reset", "only that the password changed"),
        ("user.verification_link", "the pending account's status"),
        ("user.reset_link", "the account's status"),
        ("user.self_service_summary", "counts and account ids"),
        ("user.sign_up", "the pending account's status"),
        ("user.sign_ups_pruned", "a count"),
        (
            "user.resend_verification",
            "whether it was sent or throttled",
        ),
        (
            "user.card",
            "the card's field keys and revision, never their values",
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
        (
            "api.token.create",
            "the token's prefix, owner, name, scopes and expiry",
        ),
        ("api.token.revoke", "the token's prefix, owner and name"),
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
        ("site.key_reset", "which key and how many sessions"),
        (
            "config.import",
            "configuration document names, never their content",
        ),
        (
            "config.translation.update",
            "overlays of documents whose own records every auditor reads (translation_update)",
        ),
        (
            "interface.overrides.update",
            "interface messages, the same for every visitor",
        ),
        (
            "language.settings.update",
            "the site's languages and their URL prefixes",
        ),
        (
            "card.settings.update",
            "which card fields are shown and to whom",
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
        ("stage_set.update", "stage and move names and labels"),
        ("stage_set.delete", "the same"),
        (
            "content.stage.move",
            "an item's id and its stages, never its title or the note",
        ),
        ("content.schedule.set", "an item's id, the action and when"),
        ("content.schedule.cancel", "the same"),
        ("content.schedule.run", "the same, and the outcome"),
        ("content.schedule.skip", "the same, and why"),
        ("plugin.install", "a plugin's id, version and signer"),
        ("plugin.stage", "the same"),
        ("plugin.install_refused", "a plugin's id, version and why"),
        ("plugin.enable", "a plugin's grants"),
        ("plugin.approve", "a plugin's grants"),
        ("plugin.reject", "a plugin's candidate version"),
        ("plugin.disable", "a plugin's id"),
        ("plugin.uninstall", "a plugin's id and what was removed"),
        ("plugin.recover", "a plugin's recovery record"),
        ("plugin.activate", "a plugin's version and grants"),
        ("plugin.rollback", "the same"),
        ("plugin.key_revoked", "a signing key's fingerprint"),
        ("plugin.probation_failed", "a plugin's faults"),
        ("plugin.promote_soaked", "a plugin's version and grants"),
        ("plugin.ledger_unauthenticated", "a site setting"),
        ("plugin.ledger_key.adopt", "the ledger's head"),
        ("job.retry", "a job's type and queue, never its payload"),
        ("job.cancel", "the same"),
        ("job.purge", "which jobs, and how many"),
        ("cache.clear", "nothing"),
        ("mail.suppress", "an email address (owner decision)"),
        ("mail.unsuppress", "an email address (owner decision)"),
        (
            "mail.test",
            "an email address (owner decision) and the transport",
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
            assert_eq!(readers_of(action.name), action.readers, "{}", action.name);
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
            }
        }
        for name in &reviewed {
            assert!(names.contains(name), "{name} is reviewed but not an action");
        }
        assert_eq!(
            readers_of("paths.alias.renamed_since"),
            Readers::Holders(UNCLASSIFIED_READERS),
            "an unknown action fails closed"
        );
        assert_eq!(readers_of(""), Readers::Holders(UNCLASSIFIED_READERS));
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
            translation_update("site").readers(),
            CONFIG_TRANSLATION_UPDATE.readers()
        );
    }
}
