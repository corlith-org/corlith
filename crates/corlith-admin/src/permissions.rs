//! Permission ids the admin checks. Those declared elsewhere are re-exported names for
//! readability; the admin module declares the rest (see [`declared`]).
//!
//! The descriptions state each permission's real reach, configuration import and export
//! included (see `corlith_kernel::config_transfer` for which namespace each one owns).

use corlith_core::Permission;

use crate::PROVIDER;

/// Declared by `corlith-auth`.
pub const ADMIN_ACCESS: &str = "admin.access";
pub const USER_VIEW: &str = "user.view";
pub const USER_ADMINISTER: &str = "user.administer";
pub const ROLE_ADMINISTER: &str = "role.administer";

/// Declared by this module.
pub const STRUCTURE_ADMINISTER: &str = "structure.administer";
pub const CONFIG_ADMINISTER: &str = "config.administer";
pub const ASSISTANT_USE: &str = "assistant.use";
pub const PLUGIN_ADMINISTER: &str = "plugin.administer";
pub const AUDIT_VIEW: &str = "audit.view";
pub const JOBS_ADMINISTER: &str = "jobs.administer";
pub const CACHE_ADMINISTER: &str = "cache.administer";
pub const MAIL_ADMINISTER: &str = "mail.administer";

/// The permissions this module declares.
pub fn declared() -> Vec<Permission> {
    vec![
        Permission::new(
            PROVIDER,
            STRUCTURE_ADMINISTER,
            "Administer content structure",
        )
        .description(
            "Create, change, rename and delete bundles and their fields — which deletes the \
             values of removed fields and the grants of deleted bundles — also through \
             configuration import and export (`bundle.*`).",
        )
        .restricted(),
        Permission::new(PROVIDER, CONFIG_ADMINISTER, "Administer site configuration")
            .description(
                "Change the site name and front page, and use configuration export and \
                 import (`system.site`). Content structure and plugin settings in an archive \
                 also need their own permissions.",
            )
            .restricted(),
        Permission::new(
            PROVIDER,
            ASSISTANT_USE,
            "Use the plugin-authoring assistant",
        )
        .description("Send instructions to the configured AI model provider (incurs cost).")
        .restricted(),
        Permission::new(PROVIDER, PLUGIN_ADMINISTER, "Administer plugins")
            .description(
                "Install, enable (granting capabilities), disable and uninstall plugins, and \
                 change plugin settings — including secrets such as API tokens — also through \
                 configuration import and export (`plugin.*`).",
            )
            .restricted(),
        Permission::new(PROVIDER, JOBS_ADMINISTER, "Administer background jobs")
            .description(
                "See every queued, running and finished background job (its type, queue, \
                 attempts, error and summary — never its payload), retry, cancel and delete \
                 jobs, and see the schedules. Jobs send email and run maintenance, so this \
                 reaches everything they do.",
            )
            .restricted(),
        Permission::new(PROVIDER, CACHE_ADMINISTER, "Administer the cache")
            .description(
                "See what the cache holds and clear every cache on every instance: the \
                 site is slower until it warms up again.",
            )
            .restricted(),
        Permission::new(PROVIDER, MAIL_ADMINISTER, "Administer outbound mail")
            .description(
                "See how mail is sent and the state of the mail queue, and stop or allow mail to \
                 an address (the suppression list). Mail carries account links, so this \
                 reaches every address the site writes to.",
            )
            .restricted(),
        Permission::new(PROVIDER, AUDIT_VIEW, "View the audit log")
            .description(
                "Read every recorded change of accounts, credentials, roles, permissions and \
                 configuration: who made it, from where, and what changed.",
            )
            .restricted(),
    ]
}
