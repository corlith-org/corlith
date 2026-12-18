//! Every audit action, each with who may read its records' targets and summaries
//! ([`Readers`]): one table, used by the writer ([`super::super::GovernanceLock::record`]
//! takes an [`AuditAction`], which only this table makes) and by the reader
//! ([`super::audit_log_for`] looks the stored name up here). A record whose action is not in
//! the table — one written by an older release under a name since retired — is shown to
//! readers who hold [`UNCLASSIFIED_READERS`] only (twenty-seventh review T1): visibility fails
//! closed.
//!
//! The classes:
//!
//! * [`Readers::Auditors`]: every holder of `audit.view`. Accounts, roles and permissions,
//!   plugins, jobs, the cache, mail suppressions, files, configuration documents, items by
//!   their key and stage — nothing that names an address a visitor could be kept from.
//!   Listings (`listing.*`) are here: their summary is the listing's definition, and the paths
//!   in it are the routes the listing answers for every visitor once saved (claimed against
//!   every alias and redirect), not the address of an item that may be hidden.
//! * [`Readers::Addresses`]: the record may carry addresses — a manual redirect's source in its
//!   target, evicted, pruned and changed paths in summaries, menu links' paths — some of them
//!   hidden from visitors (an embargoed item's old address). Readable by the holders of the
//!   permissions listed, who already read those addresses in their own pages (twenty-fifth
//!   review R8, twenty-sixth review S1).

use super::{AuditAction, Readers};
use crate::paths::{MENUS_ADMINISTER, PATHS_ADMINISTER, REDIRECTS_ADMINISTER};

/// Who may read a record of an action that is not in [`ALL`].
pub const UNCLASSIFIED_READERS: &[&str] = &[PATHS_ADMINISTER];

/// Who may read address and redirect records.
const PATH_READERS: Readers = Readers::Addresses(&[PATHS_ADMINISTER, REDIRECTS_ADMINISTER]);
/// Who may read menu records.
const MENU_READERS: Readers =
    Readers::Addresses(&[PATHS_ADMINISTER, REDIRECTS_ADMINISTER, MENUS_ADMINISTER]);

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
    THEME_PLACEMENTS_UPDATE = "theme.placements.update", Auditors;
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
    PLUGIN_SETTINGS = "plugin.settings", Auditors;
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
    MEDIA_UPLOAD = "media.upload", Auditors;
    MEDIA_DELETE = "media.delete", Auditors;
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
}

/// Who may read the records of the action named `name` (stored), failing closed for a name
/// not in [`ALL`].
pub fn readers_of(name: &str) -> Readers {
    ALL.iter()
        .find(|action| action.name == name)
        .map_or(Readers::Addresses(UNCLASSIFIED_READERS), |action| {
            action.readers
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Twenty-seventh review T1: every action is in the table once, and every action of a
    /// family that carries addresses is classified as carrying them — a new `paths.`,
    /// `redirect.` or `menu.` action marked readable by every auditor fails here. An action
    /// outside the table cannot be recorded at all (`record` takes an [`AuditAction`], which
    /// only this table makes), and a stored name outside it reads as [`UNCLASSIFIED_READERS`].
    #[test]
    fn every_audit_action_is_classified_once() {
        let mut names = std::collections::BTreeSet::new();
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
            let carries_addresses = ["paths.", "redirect.", "menu."]
                .iter()
                .any(|family| action.name.starts_with(family));
            match action.readers {
                Readers::Auditors => assert!(
                    !carries_addresses,
                    "{} carries addresses but every auditor reads it",
                    action.name
                ),
                Readers::Addresses(readers) => {
                    assert!(carries_addresses, "{} is hidden for no reason", action.name);
                    assert!(
                        readers.contains(&PATHS_ADMINISTER),
                        "{}: whoever administers addresses reads every address record",
                        action.name
                    );
                }
            }
        }
        assert_eq!(
            readers_of("paths.alias.renamed_since"),
            Readers::Addresses(UNCLASSIFIED_READERS),
            "an unknown action fails closed"
        );
        assert_eq!(readers_of(""), Readers::Addresses(UNCLASSIFIED_READERS));
    }
}
