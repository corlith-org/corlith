//! Identity and authorization.
//!
//! * [`UserService`] manages accounts and authenticates credentials (argon2id hashing via
//!   [`PasswordHashing`], uniform failures, throttling via [`ThrottleConfig`]).
//! * [`RoleService`] manages roles and their permission grants, validated against the
//!   [`PermissionRegistry`](corlith_core::PermissionRegistry).
//! * [`AccessService`] resolves a user id (or none) to a [`Principal`], the object every
//!   access check runs against.
//! * Self-service sign-up with email verification and password reset
//!   ([`UserService::start_registration`], [`UserService::start_password_reset`]) use
//!   single-use hashed tokens delivered through an [`AccountNotifier`]. With feature
//!   `testing`, `testing::RecordingNotifier` records them for tests.
//!
//! The threat model (enumeration, throttling, lockout, tokens) is written up in the
//! crate's `README.md`.
//!
//! This crate knows nothing about HTTP or sessions: the HTTP layer keeps only a user id and
//! asks [`AccessService::principal_for`] for the principal on each request.

mod access;
mod account;
mod db;
mod fair;
mod gate;
mod notify;
mod password;
mod role;
mod schema;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod throttle;
mod token;
mod user;

use corlith_core::Permission;

pub use crate::access::{AccessService, Principal};
pub use crate::account::{
    RequestEffect, RequestOutcome, Requested, SelfServiceConfig, SignUp, TOKEN_BUSY,
    TOKEN_THROTTLED, pending_username, validate_sign_up_email,
};
pub use crate::fair::{FAIR_SHARE_WINDOW, FairShare, HashClaim};
pub use crate::gate::{Authorized, GateMint};
pub use crate::notify::{AccountNotice, AccountNotifier};
pub use crate::password::{
    DEFAULT_HASHING_MAX_WAIT, HASHING_BUSY, HashingStats, PASSWORD_MAX_LEN, PASSWORD_MIN_LEN,
    PasswordHashing, Verification, is_hashing_busy, validate_password,
};
pub use crate::role::{NewRole, PermissionMatrix, Role, RoleService, RoleUpdate};
pub use crate::schema::SCHEMA;
pub use crate::token::{SecretToken, TokenPurpose};
pub use crate::user::{
    AuthConfig, Confirmation, LOGIN_BUSY_RETRY, LoginOutcome, NewUser, PreparedPassword,
    RESERVED_USERNAME_PREFIX, ThrottleConfig, USERNAME_MAX_LEN, USERNAME_MIN_LEN, User, UserList,
    UserQuery, UserService, UserStatus, UserSummary, UserUpdate, fold_identifier, validate_email,
    validate_username,
};

/// The provider name used for this module's migrations and permissions.
pub const PROVIDER: &str = "auth";

/// Built-in role every visitor without a session holds.
pub const ANONYMOUS_ROLE: &str = "anonymous";
/// Built-in role every logged-in user holds implicitly.
pub const AUTHENTICATED_ROLE: &str = "authenticated";
/// Built-in role that holds every permission.
pub const ADMINISTRATOR_ROLE: &str = "administrator";

/// The permissions this module declares.
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::new(PROVIDER, "user.administer", "Administer users")
            .description(
                "Create, edit, block and delete user accounts, set their passwords and \
                 addresses, and assign roles — limited to accounts and roles whose \
                 permissions the holder has and that carry no restricted permission.",
            )
            .restricted(),
        Permission::new(PROVIDER, "user.view", "View user accounts"),
        Permission::new(
            PROVIDER,
            "role.administer",
            "Administer roles and permissions",
        )
        .description(
            "Create, change and delete roles and change which permissions each role holds — \
             limited to permissions the holder has and that are not restricted.",
        )
        .restricted(),
        Permission::new(PROVIDER, "admin.access", "Use the administration interface"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declares_its_permissions() {
        let registry = corlith_core::PermissionRegistry::new();
        for permission in permissions() {
            assert_eq!(permission.provider, PROVIDER);
            registry.register(permission).expect("valid id");
        }
        let restricted: Vec<_> = registry
            .all()
            .into_iter()
            .filter(|p| p.restricted)
            .map(|p| p.id)
            .collect();
        assert_eq!(restricted, ["role.administer", "user.administer"]);
        assert!(registry.contains("user.view") && registry.contains("admin.access"));
    }

    #[test]
    fn migrations_belong_to_this_provider() {
        assert!(SCHEMA.iter().all(|m| m.provider == PROVIDER));
    }
}
