//! Shared setup for the integration tests.
#![allow(dead_code)] // Each test binary uses a different subset.

use std::sync::Arc;

use argon2::Params;
use corlith_auth::testing::RecordingNotifier;
use corlith_auth::{
    AccessService, AuthConfig, NewUser, PasswordHashing, RoleService, SelfServiceConfig,
    ThrottleConfig, User, UserService,
};
use corlith_core::{Permission, PermissionRegistry};
use corlith_db::sea_query::{Expr, ExprTrait, Func, Query, Value};
use corlith_db::{Db, Timestamp};

pub const PASSWORD: &str = "correct horse battery staple";

/// Apply this crate's schema.
pub async fn migrate(db: &Db) {
    db.migrate(corlith_auth::SCHEMA)
        .await
        .expect("auth migrations apply");
}

/// The current time moved `seconds` into the past, as stored.
pub fn ago(seconds: i64) -> Timestamp {
    Timestamp::from_datetime(chrono::Utc::now() - chrono::TimeDelta::seconds(seconds))
        .expect("in range")
}

/// Hashing cheap enough for tests. Never use these parameters outside tests.
pub fn cheap_hashing() -> PasswordHashing {
    PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("valid params")
}

pub fn config(throttle: ThrottleConfig) -> AuthConfig {
    AuthConfig {
        hashing: cheap_hashing(),
        throttle,
    }
}

/// A migrated database with services wired to cheap hashing, default throttling and a
/// recording notifier for the self-service flows.
pub struct Harness {
    pub db: Db,
    pub users: UserService,
    pub roles: RoleService,
    pub access: AccessService,
    pub registry: Arc<PermissionRegistry>,
    pub notifier: RecordingNotifier,
}

impl Harness {
    pub async fn new(db: Db) -> Self {
        Self::with_throttle(db, ThrottleConfig::default()).await
    }

    pub async fn with_throttle(db: Db, throttle: ThrottleConfig) -> Self {
        Self::with_config(db, throttle, SelfServiceConfig::default()).await
    }

    pub async fn with_self_service(db: Db, self_service: SelfServiceConfig) -> Self {
        Self::with_config(db, ThrottleConfig::default(), self_service).await
    }

    pub async fn with_config(
        db: Db,
        throttle: ThrottleConfig,
        self_service: SelfServiceConfig,
    ) -> Self {
        migrate(&db).await;
        let registry = Arc::new(PermissionRegistry::new());
        for permission in corlith_auth::permissions() {
            registry.register(permission).expect("registers");
        }
        for (id, title) in [
            ("content.view", "View content"),
            ("content.edit", "Edit content"),
        ] {
            registry
                .register(Permission::new("content", id, title))
                .expect("registers");
        }
        let notifier = RecordingNotifier::new();
        Self {
            users: UserService::new(db.clone(), config(throttle))
                .with_self_service(self_service, Arc::new(notifier.clone())),
            notifier,
            roles: RoleService::new(db.clone(), registry.clone()),
            access: AccessService::new(db.clone()),
            registry,
            db,
        }
    }

    /// Create an active user with [`PASSWORD`].
    pub async fn user(&self, username: &str) -> User {
        self.users
            .create(
                &corlith_auth::testing::authorized(),
                NewUser::new(username, format!("{username}@example.com"), PASSWORD),
            )
            .await
            .expect("creates user")
    }

    /// Argon2 computations so far by this harness's user service.
    pub fn hashing_stats(&self) -> corlith_auth::HashingStats {
        self.users.config().hashing.stats()
    }

    /// Move every recorded throttling attempt `seconds` into the past (time bound from
    /// Rust, like the service's own timestamps).
    pub async fn age_attempts(&self, seconds: i64) {
        self.set_all("login_attempts", "attempted_at", ago(seconds))
            .await;
    }

    /// `UPDATE table SET column = value` on every row.
    pub async fn set_all(
        &self,
        table: &'static str,
        column: &'static str,
        value: impl Into<Value>,
    ) {
        self.db
            .execute(&Query::update().table(table).value(column, value).to_owned())
            .await
            .expect("updates");
    }

    /// Rows of `table` where `column = value`, or all rows without a condition.
    pub async fn count(&self, table: &'static str, condition: Option<(&'static str, &str)>) -> i64 {
        let mut select = Query::select()
            .expr(Func::count(Expr::val(1)))
            .from(table)
            .to_owned();
        if let Some((column, value)) = condition {
            select.and_where(Expr::col(column).eq(value));
        }
        let (count,): (i64,) = self.db.fetch_one(&select).await.expect("counts");
        count
    }

    pub async fn stored_hash(&self, user: &User) -> String {
        let (hash,): (String,) = self
            .db
            .fetch_one(
                &Query::select()
                    .column("password_hash")
                    .from("users")
                    .and_where(Expr::col("id").eq(user.id))
                    .to_owned(),
            )
            .await
            .expect("hash");
        hash
    }
}

/// The self-service requests as an application's gate runs them (with the test witness),
/// answering what the requester sees.
pub(crate) trait SelfService {
    async fn request_registration(
        &self,
        sign_up: corlith_auth::SignUp,
        ip: Option<std::net::IpAddr>,
    ) -> corlith_core::Result<corlith_auth::RequestOutcome>;

    async fn request_password_reset(
        &self,
        email: &str,
        ip: Option<std::net::IpAddr>,
    ) -> corlith_core::Result<corlith_auth::RequestOutcome>;
}

impl SelfService for UserService {
    async fn request_registration(
        &self,
        sign_up: corlith_auth::SignUp,
        ip: Option<std::net::IpAddr>,
    ) -> corlith_core::Result<corlith_auth::RequestOutcome> {
        self.start_registration(&corlith_auth::testing::authorized(), sign_up, ip, None)
            .await
            .map(|requested| requested.outcome)
    }

    async fn request_password_reset(
        &self,
        email: &str,
        ip: Option<std::net::IpAddr>,
    ) -> corlith_core::Result<corlith_auth::RequestOutcome> {
        self.start_password_reset(&corlith_auth::testing::authorized(), email, ip, None)
            .await
            .map(|requested| requested.outcome)
    }
}
