//! Permission ids the admin checks. Those declared elsewhere are re-exported names for
//! readability; the admin module declares the rest (see [`declared`]).
//!
//! The descriptions state each permission's real reach, configuration import and export
//! included (see `corlith_kernel::config_transfer` for which namespace each one owns).

use corlith_core::{Permission, msg};
use serde::Serialize;

use crate::PROVIDER;

/// **How every page names a permission** (seventeenth review H6, nineteenth review): its key,
/// its title in the viewer's language (a catalogue's or an override's wording), and its title
/// as declared (the framework's English or the package manifest's: what was reviewed), so a
/// retitled permission is never shown under its new wording alone. The grant matrix, the API
/// token scopes and the text-format page all use it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PermissionName {
    pub id: String,
    pub title: String,
    pub declared_title: String,
}

impl PermissionName {
    pub(crate) fn of(permission: &Permission) -> Self {
        Self {
            id: permission.id.clone(),
            title: permission.title.current(),
            declared_title: permission.title.as_str().to_owned(),
        }
    }
}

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
            msg!("admin-permission-structure-administer"),
        )
        .description(msg!("admin-permission-structure-administer-description"))
        .restricted(),
        Permission::new(
            PROVIDER,
            CONFIG_ADMINISTER,
            msg!("admin-permission-config-administer"),
        )
        .description(msg!("admin-permission-config-administer-description"))
        .restricted(),
        Permission::new(
            PROVIDER,
            ASSISTANT_USE,
            msg!("admin-permission-assistant-use"),
        )
        .description(msg!("admin-permission-assistant-use-description"))
        .restricted(),
        Permission::new(
            PROVIDER,
            PLUGIN_ADMINISTER,
            msg!("admin-permission-plugin-administer"),
        )
        .description(msg!("admin-permission-plugin-administer-description"))
        .restricted(),
        Permission::new(
            PROVIDER,
            JOBS_ADMINISTER,
            msg!("admin-permission-jobs-administer"),
        )
        .description(msg!("admin-permission-jobs-administer-description"))
        .restricted(),
        Permission::new(
            PROVIDER,
            CACHE_ADMINISTER,
            msg!("admin-permission-cache-administer"),
        )
        .description(msg!("admin-permission-cache-administer-description"))
        .restricted(),
        Permission::new(
            PROVIDER,
            MAIL_ADMINISTER,
            msg!("admin-permission-mail-administer"),
        )
        .description(msg!("admin-permission-mail-administer-description"))
        .restricted(),
        Permission::new(PROVIDER, AUDIT_VIEW, msg!("admin-permission-audit-view"))
            .description(msg!("admin-permission-audit-view-description"))
            .restricted(),
    ]
}
