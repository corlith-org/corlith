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
//! * Two-step sign-in ([`UserService::check_second_step`] and the writers beside it): RFC 6238
//!   authenticator codes and one-time recovery codes, secrets sealed under a [`TwoStepKey`],
//!   and the roles that require it ([`RoleService::set_two_step_required`]).
//!
//! The threat model (enumeration, throttling, lockout, tokens) is written up in the
//! crate's `README.md`.
//!
//! This crate knows nothing about HTTP or sessions: the HTTP layer keeps only a user id and
//! asks [`AccessService::principal_for`] for the principal on each request.

mod access;
mod account;
mod address;
mod db;
mod fair;
mod gate;
mod loan;
mod notify;
mod password;
mod role;
mod schema;
mod sealing;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod throttle;
mod token;
mod two_step;
mod user;

use corlith_core::{Permission, msg};

pub use crate::access::{AccessService, Principal};
pub use crate::account::{
    RequestEffect, RequestOutcome, Requested, SelfServiceConfig, SignUp, Standing, TOKEN_BUSY,
    TOKEN_THROTTLED, pending_username, token_busy, token_throttled, validate_sign_up_email,
};
pub use crate::address::{AddressAsk, AddressConfirmed, AwaitedAddress};
pub use crate::fair::{FAIR_SHARE_WINDOW, FairShare, HashClaim};
pub use crate::gate::{Authorized, GateMint};
pub use crate::loan::RoleLoan;
pub use crate::loan::TABLE as ROLE_LOANS_TABLE;
pub use crate::notify::{AccountNotice, AccountNotifier};
pub use crate::password::{
    DEFAULT_HASHING_MAX_WAIT, HASHING_BUSY, HashingStats, PASSWORD_MAX_LEN, PASSWORD_MIN_LEN,
    PasswordHashing, Verification, is_hashing_busy, validate_password,
};
pub use crate::role::{NewRole, PermissionMatrix, Role, RoleService, RoleUpdate};
pub use crate::schema::SCHEMA;
pub use crate::sealing::SealingKey;
pub use crate::token::{SecretToken, TokenPurpose};
pub use crate::two_step::{
    AUTHENTICATOR_LOCKED as TWO_STEP_AUTHENTICATOR_LOCKED, DIGITS as TWO_STEP_DIGITS,
    ENROLMENT_TABLE as TWO_STEP_ENROLMENT_TABLE, EnrolmentCode, EnrolmentSource,
    FAILURE_DAY as TWO_STEP_FAILURE_DAY, INVALID_CODE as TWO_STEP_INVALID_CODE,
    MAX_AUTHENTICATOR_FAILURES_PER_DAY, MAX_SETUP_FAILURES as TWO_STEP_MAX_SETUP_FAILURES,
    METHODS_TABLE as TWO_STEP_METHODS_TABLE, NO_SETUP as TWO_STEP_NO_SETUP, RECOVERY_CODE_COUNT,
    RECOVERY_TABLE as TWO_STEP_RECOVERY_TABLE, ROLES_TABLE as TWO_STEP_ROLES_TABLE, RecoveryCodes,
    SETUP_LIFETIME as TWO_STEP_SETUP_LIFETIME, SecondStep, SecondStepProof, Secret, SetupCheck,
    TwoStepKey, TwoStepSetup, TwoStepStatus, authenticator_locked as two_step_authenticator_locked,
    invalid_code as two_step_invalid_code, no_setup as two_step_no_setup, normalise_recovery_code,
    time_step,
};
pub use crate::user::{
    AuthConfig, Confirmation, LOGIN_BUSY_RETRY, LoginOutcome, NewUser, PreparedPassword,
    RESERVED_USERNAME_PREFIX, ThrottleConfig, USERNAME_MAX_LEN, USERNAME_MIN_LEN, User, UserList,
    UserQuery, UserService, UserStatus, UserSummary, UserUpdate, fold_identifier, same_address,
    validate_email, validate_username,
};

/// The provider name used for this module's migrations and permissions.
pub const PROVIDER: &str = "auth";

/// Built-in role every visitor without a session holds.
pub const ANONYMOUS_ROLE: &str = "anonymous";
/// Built-in role every logged-in user holds implicitly.
pub const AUTHENTICATED_ROLE: &str = "authenticated";
/// Built-in role that holds every permission.
pub const ADMINISTRATOR_ROLE: &str = "administrator";

/// Who may reset another account's two-step sign-in (restricted).
pub const TWO_STEP_RESET: &str = "user.two_step.reset";

/// The permissions this module declares.
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::new(
            PROVIDER,
            "user.administer",
            msg!("auth-permission-user-administer"),
        )
        .description(msg!("auth-permission-user-administer-description"))
        .restricted(),
        Permission::new(PROVIDER, "user.view", msg!("auth-permission-user-view")),
        Permission::new(
            PROVIDER,
            "role.administer",
            msg!("auth-permission-role-administer"),
        )
        .description(msg!("auth-permission-role-administer-description"))
        .restricted(),
        Permission::new(
            PROVIDER,
            "admin.access",
            msg!("auth-permission-admin-access"),
        ),
        Permission::new(
            PROVIDER,
            TWO_STEP_RESET,
            msg!("auth-permission-two-step-reset"),
        )
        .description(msg!("auth-permission-two-step-reset-description"))
        .restricted(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_constants_match_the_catalogue() {
        for (constant, message) in [
            (TOKEN_BUSY, token_busy()),
            (TOKEN_THROTTLED, token_throttled()),
            (
                TWO_STEP_AUTHENTICATOR_LOCKED,
                two_step_authenticator_locked(),
            ),
            (TWO_STEP_INVALID_CODE, two_step_invalid_code()),
            (TWO_STEP_NO_SETUP, two_step_no_setup()),
        ] {
            assert_eq!(corlith_core::Text::from(message).as_str(), constant);
        }
    }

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
        assert_eq!(
            restricted,
            ["role.administer", "user.administer", TWO_STEP_RESET]
        );
        assert!(registry.contains("user.view") && registry.contains("admin.access"));
    }

    #[test]
    fn migrations_belong_to_this_provider() {
        assert!(SCHEMA.iter().all(|m| m.provider == PROVIDER));
    }
}
