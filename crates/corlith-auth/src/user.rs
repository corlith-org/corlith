//! User accounts and credential checks.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use corlith_core::{Error, Result, ValidationErrors, msg};
use corlith_db::sea_query::{Expr, ExprTrait, Func, JoinType, Order, Query, SelectStatement};
use corlith_db::{Db, Dialect, Timestamp, Tx, frag};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::account::SelfServiceConfig;
use crate::db::{self, UniqueField, built};
use crate::fair::HashClaim;
use crate::notify::AccountNotifier;
use crate::password::{PasswordHashing, Verification, check_password};
use crate::throttle::{self, Admission, ClientAdmission, Limit};
use crate::{ANONYMOUS_ROLE, AUTHENTICATED_ROLE};

/// Columns selected into a [`User`].
pub(crate) const USER_COLUMNS: [&str; 7] = [
    "id",
    "username",
    "email",
    "status",
    "created_at",
    "updated_at",
    "last_login_at",
];

pub const USERNAME_MIN_LEN: usize = 3;
pub const USERNAME_MAX_LEN: usize = 60;
const EMAIL_MAX_LEN: usize = 254;
/// The width of `users.email_folded` (see `schema`).
const EMAIL_FOLDED_MAX_LEN: usize = 768;
const DEFAULT_PAGE_SIZE: i64 = 50;
const MAX_PAGE_SIZE: i64 = 500;

/// Whether an account may log in. Only [`Active`](Self::Active) accounts can.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UserStatus {
    #[default]
    Active,
    Blocked,
    /// A self-registration whose address is not confirmed yet
    /// ([`UserService::start_registration`]); it becomes active when the address is
    /// confirmed ([`UserService::verify_email`]).
    Pending,
}

impl UserStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Blocked => "blocked",
            Self::Pending => "pending",
        }
    }
}

impl TryFrom<String> for UserStatus {
    type Error = Error;

    fn try_from(value: String) -> Result<Self> {
        match value.as_str() {
            "active" => Ok(Self::Active),
            "blocked" => Ok(Self::Blocked),
            "pending" => Ok(Self::Pending),
            _ => Err(Error::invalid(
                "status",
                msg!("auth-status-invalid", value = value),
            )),
        }
    }
}

/// A user account. Deliberately has no password hash field: the hash never leaves the
/// database except inside [`UserService::authenticate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    #[sqlx(try_from = "String")]
    pub status: UserStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
}

impl User {
    pub fn is_active(&self) -> bool {
        self.status == UserStatus::Active
    }

    pub fn summary(&self) -> UserSummary {
        UserSummary {
            id: self.id,
            username: self.username.clone(),
            email: self.email.clone(),
        }
    }
}

/// The public face of a user, as carried in a [`Principal`](crate::Principal).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserSummary {
    pub id: Uuid,
    pub username: String,
    pub email: String,
}

/// A password hashed ahead of the authority gate's lock ([`UserService::prepare_password`],
/// [`UserService::prepare_reset`], [`UserService::prepare_verification`]): argon2 takes tens
/// of milliseconds, and the gate's lock must not be held for them (fifth review V5). The
/// service that stores it still applies the password policy to the plaintext it is given,
/// under the lock; the hash is only the expensive part, done earlier.
///
/// One prepared for a token redemption ([`UserService::prepare_verification`],
/// [`UserService::prepare_reset`]) also holds the claim on that token's redemption, released
/// when it is dropped.
pub struct PreparedPassword {
    hash: String,
    claim: Option<crate::account::TokenClaim>,
}

impl PreparedPassword {
    fn new(hash: String) -> Self {
        Self { hash, claim: None }
    }

    pub(crate) fn claimed(hash: String, claim: crate::account::TokenClaim) -> Self {
        Self {
            hash,
            claim: Some(claim),
        }
    }

    /// The hash, and the claim (to be held until the redemption is over).
    pub(crate) fn into_parts(self) -> (String, Option<crate::account::TokenClaim>) {
        (self.hash, self.claim)
    }
}

impl fmt::Debug for PreparedPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PreparedPassword([redacted])")
    }
}

/// Input for [`UserService::create`].
#[derive(Clone, Default)]
pub struct NewUser {
    pub username: String,
    pub email: String,
    pub password: String,
    pub status: UserStatus,
}

impl NewUser {
    pub fn new(
        username: impl Into<String>,
        email: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            username: username.into(),
            email: email.into(),
            password: password.into(),
            status: UserStatus::Active,
        }
    }
}

impl fmt::Debug for NewUser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewUser")
            .field("username", &self.username)
            .field("email", &self.email)
            .field("password", &"[redacted]")
            .field("status", &self.status)
            .finish()
    }
}

/// Input for [`UserService::update`]; `None` leaves a field unchanged.
#[derive(Debug, Clone, Default)]
pub struct UserUpdate {
    pub username: Option<String>,
    pub email: Option<String>,
    pub status: Option<UserStatus>,
}

/// Filter and page for [`UserService::list`].
#[derive(Debug, Clone)]
pub struct UserQuery {
    /// Case-insensitive substring of username or email.
    pub search: Option<String>,
    pub status: Option<UserStatus>,
    /// Clamped to `1..=500`.
    pub limit: i64,
    pub offset: i64,
}

impl Default for UserQuery {
    fn default() -> Self {
        Self {
            search: None,
            status: None,
            limit: DEFAULT_PAGE_SIZE,
            offset: 0,
        }
    }
}

/// One page of users plus the number matching the filter overall.
#[derive(Debug, Clone, Serialize)]
pub struct UserList {
    pub users: Vec<User>,
    pub total: i64,
}

/// Login throttling limits. See [`UserService::authenticate_detailed`] for the design.
#[derive(Debug, Clone)]
pub struct ThrottleConfig {
    /// Failures for one account (whether its username or its email was typed) or, when the
    /// identifier matches no account, for that identifier (trimmed and lowercased), before
    /// further attempts are refused without checking the password.
    pub max_failures_per_identifier: i64,
    /// Failures from one client IP, across all identifiers. This is the primary defence
    /// against both guessing and lockout abuse: it bounds how many accounts one address
    /// can lock out per window to `max_failures_per_ip / max_failures_per_identifier`.
    pub max_failures_per_ip: i64,
    /// Failures from one client network (an IPv4 /24, an IPv6 /48) together, across all
    /// identifiers (ninth review Z4): the per-IP limit counts an IPv6 /64, and one /48 holds
    /// 65,536 of them, so without this one network could keep password hashing busy (and
    /// logins answering "busy") for as long as it liked. At least `max_failures_per_ip`
    /// whatever is set.
    pub max_failures_per_network: i64,
    /// How long a failure counts (a sliding window).
    pub window: Duration,
}

impl Default for ThrottleConfig {
    fn default() -> Self {
        Self {
            max_failures_per_identifier: 5,
            max_failures_per_ip: 50,
            max_failures_per_network: 500,
            window: Duration::from_secs(15 * 60),
        }
    }
}

/// Configuration for [`UserService`].
#[derive(Debug, Clone, Default)]
pub struct AuthConfig {
    pub hashing: PasswordHashing,
    pub throttle: ThrottleConfig,
}

/// What a login is told to wait when password hashing was busy (eighth review Y7).
pub const LOGIN_BUSY_RETRY: Duration = Duration::from_secs(5);

/// The outcome of [`UserService::confirm_password`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmation {
    Confirmed,
    WrongPassword,
    /// Too many recent failures; the password was not checked. Retry after this long.
    Throttled(Duration),
}

/// What a login attempt came to. See [`UserService::authenticate_detailed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginOutcome {
    /// The credentials are good.
    Success {
        user: User,
        /// The account's credential epoch at login. Store it in the session and resolve
        /// the session with [`AccessService::principal_for_session`](crate::AccessService::principal_for_session),
        /// so a later password change or reset ends the session.
        credential_epoch: i64,
    },
    /// Unknown account, wrong password, blocked account or unconfirmed registration —
    /// deliberately not told apart.
    Failed,
    /// Too many recent failures for this account or identifier, or from this address. The
    /// password was not checked. Unknown identifiers are throttled exactly like accounts,
    /// so this reveals nothing about whether an account exists.
    Throttled {
        /// When another attempt will be considered (whole seconds, at least one).
        retry_after: Duration,
    },
}

/// A user row as stored. Timestamps decode through [`Timestamp`], which reads the same on
/// every backend.
#[derive(sqlx::FromRow)]
pub(crate) struct UserRow {
    id: Uuid,
    username: String,
    email: String,
    status: String,
    created_at: Timestamp,
    updated_at: Timestamp,
    last_login_at: Option<Timestamp>,
}

impl TryFrom<UserRow> for User {
    type Error = Error;

    fn try_from(row: UserRow) -> Result<Self> {
        Ok(Self {
            id: row.id,
            username: row.username,
            email: row.email,
            status: UserStatus::try_from(row.status)?,
            created_at: row.created_at.as_datetime(),
            updated_at: row.updated_at.as_datetime(),
            last_login_at: row.last_login_at.map(|at| at.as_datetime()),
        })
    }
}

/// A user row with its credentials. Private to this module.
#[derive(sqlx::FromRow)]
struct Credentials {
    #[sqlx(flatten)]
    user: UserRow,
    password_hash: String,
    credential_epoch: i64,
}

impl Credentials {
    /// Only active accounts log in. A pending sign-up has its own status (it is never
    /// active), so a changed, not yet re-confirmed address does not lock its owner out.
    fn may_log_in(&self) -> bool {
        self.user.status == UserStatus::Active.as_str()
    }
}

/// `SELECT <user columns> FROM users`.
pub(crate) fn select_users() -> SelectStatement {
    Query::select()
        .columns(USER_COLUMNS)
        .from("users")
        .to_owned()
}

/// The folded form of a username or email address: **the one rule** for "the same
/// identifier", stored in `users.*_folded` (where every uniqueness check and lookup
/// compares bytewise, so all backends agree) and used for every other comparison of
/// addresses (throttling keys, sign-up matching).
///
/// The rule: Unicode compatibility normalization (NFKC), then full case folding
/// (approximated portably as lowercasing, uppercasing and lowercasing again, which maps
/// `ß`/`ẞ` to `ss`, `ſ` to `s`, final sigma to sigma and the Kelvin sign to `k`), then
/// NFKC again so the result is stable. Fullwidth letters, ligatures and other
/// compatibility characters therefore fold to their plain forms: `Ｋevin@ex.com`,
/// `\u{212A}evin@ex.com` and `KEVIN@EX.COM` are all `kevin@ex.com`. Applying it twice
/// gives the same result.
pub fn fold_identifier(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let compatible: String = text.nfkc().collect();
    compatible
        .to_lowercase()
        .to_uppercase()
        .to_lowercase()
        .nfkc()
        .collect()
}

/// Whether `one` and `other` are one e-mail address, written with other letter case at most: the one
/// comparison for whether an account's address changes, whether its confirmation goes, its sessions
/// end and its owner is told (seventy-seventh review BR5). ASCII letters alone: any other variant
/// that sign-in takes for the same ([`fold_identifier`]) may be another mailbox, so it is a change.
pub fn same_address(one: &str, other: &str) -> bool {
    one.trim().eq_ignore_ascii_case(other.trim())
}

pub(crate) fn fold(text: &str) -> String {
    fold_identifier(text)
}

/// User accounts: CRUD, role assignment, authentication and (with
/// [`with_self_service`](Self::with_self_service)) self-registration and password reset.
#[derive(Debug, Clone)]
pub struct UserService {
    pub(crate) db: Db,
    pub(crate) config: AuthConfig,
    pub(crate) self_service: SelfServiceConfig,
    pub(crate) notifier: Option<Arc<dyn AccountNotifier>>,
    /// The mint whose witnesses this service admits ([`Self::bound_to`]).
    pub(crate) mint: Option<crate::gate::MintId>,
    /// Tokens being redeemed in this process (shared by clones and [`Self::on`]).
    pub(crate) redeeming: crate::account::Redeeming,
}

impl UserService {
    /// A service over `db`.
    pub fn new(db: Db, config: AuthConfig) -> Self {
        Self {
            db,
            config,
            self_service: SelfServiceConfig::default(),
            notifier: None,
            mint: None,
            redeeming: crate::account::Redeeming::default(),
        }
    }

    /// This service on another handle of the database, e.g. a [`corlith_db::Scope`]'s, so
    /// its reads and writes join that transaction.
    pub fn on(&self, db: Db) -> Self {
        Self {
            db,
            config: self.config.clone(),
            self_service: self.self_service.clone(),
            notifier: self.notifier.clone(),
            mint: self.mint.clone(),
            redeeming: self.redeeming.clone(),
        }
    }

    /// This service admitting witnesses of `mint` only (see [`crate::GateMint`]); refused
    /// if it is bound already.
    pub fn bound_to(mut self, mint: &crate::GateMint) -> Result<Self> {
        crate::gate::bind(&mut self.mint, mint)?;
        Ok(self)
    }

    /// Whether `password` is the current password of the active account `id` (for
    /// re-confirming a signed-in user). Costs one hash computation whether or not the
    /// account exists or has a usable password; keeps no failure count of its own (the
    /// caller budgets attempts) and does not touch the login throttle.
    pub async fn verify_password(&self, id: Uuid, password: &str) -> Result<bool> {
        let hash: Option<(String,)> = self
            .db
            .fetch_optional(
                &Query::select()
                    .column("password_hash")
                    .from("users")
                    .and_where(Expr::col("id").eq(id))
                    .and_where(Expr::col("status").eq(UserStatus::Active.as_str()))
                    .to_owned(),
            )
            .await?;
        let hash = hash.map(|(hash,)| hash);
        // An unusable hash costs as much as a real check (the hashing service's own rule).
        // The account holds only its share of hashing (tenth review A1).
        let claim = HashClaim::new().account(account_key(id));
        let verified = self
            .config
            .hashing
            .verify_as(&claim, password, hash.as_deref().unwrap_or(""))
            .await?;
        Ok(hash.is_some() && verified != Verification::Invalid)
    }

    /// Re-confirm the password of signed-in account `id` (step-up before a sensitive
    /// change), at most `max_failures` failures per `window`. Each attempt is recorded
    /// *before* the counts are read (the login throttle's rule), so concurrent attempts
    /// — on any number of server instances — can never be admitted past the limit; a
    /// success clears the account's step-up failures. Does not touch the login throttle.
    pub async fn confirm_password(
        &self,
        id: Uuid,
        password: &str,
        max_failures: i64,
        window: Duration,
    ) -> Result<Confirmation> {
        let limit = Limit {
            action: throttle::STEP_UP,
            max_per_key: max_failures,
            max_per_ip: i64::MAX,
            window,
        };
        let key = account_key(id);
        let now = Utc::now();
        let attempt = match throttle::admit(&self.db, &limit, &key, None, now).await? {
            Admission::Admitted(attempt) => attempt,
            Admission::Throttled(retry_after) => return Ok(Confirmation::Throttled(retry_after)),
        };
        let verified = match self.verify_password(id, password).await {
            // Eighth review Y7: nothing was checked, so the attempt is not a failure.
            Err(error) if crate::password::is_hashing_busy(&error) => {
                throttle::forget(&self.db, attempt).await?;
                return Ok(Confirmation::Throttled(LOGIN_BUSY_RETRY));
            }
            verified => verified?,
        };
        if verified {
            throttle::clear(&self.db, throttle::STEP_UP, &key).await?;
            return Ok(Confirmation::Confirmed);
        }
        // The recorded attempt stays: it is the failure.
        throttle::prune(&self.db, &limit, now).await?;
        Ok(Confirmation::WrongPassword)
    }

    /// Enable the self-service flows ([`start_registration`](Self::start_registration),
    /// [`start_password_reset`](Self::start_password_reset)), delivering their
    /// messages through `notifier`. Without it those flows fail with a configuration error.
    pub fn with_self_service(
        mut self,
        config: SelfServiceConfig,
        notifier: Arc<dyn AccountNotifier>,
    ) -> Self {
        self.self_service = config;
        self.notifier = Some(notifier);
        self
    }

    pub fn config(&self) -> &AuthConfig {
        &self.config
    }

    /// Hash `password` now, to be stored later by [`create_prepared`](Self::create_prepared) or
    /// [`set_password_prepared`](Self::set_password_prepared) (the caller has checked the policy;
    /// the storing call checks it again). Takes no lock and writes nothing.
    pub async fn prepare_password(&self, password: &str) -> Result<PreparedPassword> {
        self.config
            .hashing
            .hash(password)
            .await
            .map(PreparedPassword::new)
    }

    pub fn self_service_config(&self) -> &SelfServiceConfig {
        &self.self_service
    }

    /// Create an account directly (the administrative path: admin interface, CLI). The
    /// account is active at once and its email counts as verified.
    ///
    /// A duplicate username or email is reported precisely as a field error, which is
    /// right for administrators but would let anyone probe for accounts: public sign-up
    /// must use [`start_registration`](Self::start_registration) instead.
    pub async fn create(&self, gate: &crate::Authorized, new: NewUser) -> Result<User> {
        self.create_with(gate, new, None).await
    }

    /// [`create`](Self::create) with the password hashed ahead ([`prepare_password`](Self::prepare_password)).
    pub async fn create_prepared(
        &self,
        gate: &crate::Authorized,
        new: NewUser,
        prepared: PreparedPassword,
    ) -> Result<User> {
        self.create_with(gate, new, Some(prepared)).await
    }

    async fn create_with(
        &self,
        gate: &crate::Authorized,
        new: NewUser,
        prepared: Option<PreparedPassword>,
    ) -> Result<User> {
        gate.admitted_by(self.mint.as_ref())?;
        let username = new.username.trim();
        let email = new.email.trim();
        let mut errors = ValidationErrors::new();
        check_username(&mut errors, username);
        check_email(&mut errors, email);
        check_password(&mut errors, &new.password, username, email);
        errors.into_result()?;

        let hash = match prepared {
            Some(prepared) => prepared.into_parts().0,
            None => self.config.hashing.hash(&new.password).await?,
        };
        let now = Timestamp::now();
        let id = Uuid::now_v7();
        let mut tx = self.db.begin_write().await?;
        tx.execute(
            &Query::insert()
                .into_table("users")
                .columns([
                    "id",
                    "username",
                    "username_folded",
                    "email",
                    "email_folded",
                    "password_hash",
                    "status",
                    "created_at",
                    "updated_at",
                    "email_verified_at",
                ])
                .values([
                    id.into(),
                    username.into(),
                    fold(username).into(),
                    email.into(),
                    fold(email).into(),
                    hash.into(),
                    new.status.as_str().into(),
                    now.into(),
                    now.into(),
                    now.into(),
                ])
                .map_err(built)?
                .to_owned(),
        )
        .await
        .map_err(map_unique)?;
        let user = fetch_user(&mut tx, id).await?;
        tx.commit().await?;
        Ok(user)
    }

    pub async fn get(&self, id: Uuid) -> Result<User> {
        self.find_one(Expr::col("id").eq(id))
            .await?
            .ok_or_else(|| Error::not_found("user"))
    }

    /// Case-insensitive lookup.
    pub async fn find_by_username(&self, username: &str) -> Result<Option<User>> {
        self.find_one(Expr::col("username_folded").eq(fold(username.trim())))
            .await
    }

    /// Case-insensitive lookup.
    pub async fn find_by_email(&self, email: &str) -> Result<Option<User>> {
        self.find_one(Expr::col("email_folded").eq(fold(email.trim())))
            .await
    }

    async fn find_one(&self, condition: Expr) -> Result<Option<User>> {
        let row: Option<UserRow> = self
            .db
            .fetch_optional(&select_users().and_where(condition).to_owned())
            .await?;
        row.map(User::try_from).transpose()
    }

    /// Re-store the folded email of accounts whose address is not plain ASCII, so rows
    /// written under an earlier folding rule compare by [`fold_identifier`]. Idempotent;
    /// run at startup. Returns how many rows changed. A row whose re-folded address now
    /// equals another account's is left as it is and reported in the log.
    pub async fn refold_identifiers(&self) -> Result<u64> {
        let dialect = self.db.dialect();
        let non_ascii = match dialect {
            Dialect::Postgres => "(octet_length(email) <> char_length(email))",
            Dialect::MySql => "(length(email) <> char_length(email))",
            Dialect::Sqlite => "(length(CAST(email AS BLOB)) <> length(email))",
        };
        let rows: Vec<(Uuid, String, String)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["id", "email", "email_folded"])
                    .from("users")
                    .and_where(frag(dialect, non_ascii, Vec::<String>::new())?)
                    .to_owned(),
            )
            .await?;
        let mut changed = 0;
        for (id, email, stored) in rows {
            let folded = fold(&email);
            if folded == stored {
                continue;
            }
            let updated = self
                .db
                .execute(
                    &Query::update()
                        .table("users")
                        .value("email_folded", folded)
                        .and_where(Expr::col("id").eq(id))
                        .to_owned(),
                )
                .await;
            match updated {
                Ok(_) => changed += 1,
                Err(error) => {
                    tracing::error!(%id, %error, "an account's address could not be re-folded");
                }
            }
        }
        Ok(changed)
    }

    /// Users ordered by username (case-insensitively), filtered and paged.
    pub async fn list(&self, query: &UserQuery) -> Result<UserList> {
        let filter = self.list_filter(query)?;
        let mut select = select_users();
        if let Some(filter) = filter.clone() {
            select.and_where(filter);
        }
        let limit = query.limit.clamp(1, MAX_PAGE_SIZE);
        let offset = Ord::max(query.offset, 0);
        let rows: Vec<UserRow> = self
            .db
            .fetch_all(
                &select
                    .order_by("username_folded", Order::Asc)
                    .order_by("username", Order::Asc)
                    .order_by("id", Order::Asc)
                    .limit(u64::try_from(limit).unwrap_or(1))
                    .offset(u64::try_from(offset).unwrap_or(0))
                    .to_owned(),
            )
            .await?;
        let users = rows
            .into_iter()
            .map(User::try_from)
            .collect::<Result<Vec<_>>>()?;
        let mut count = Query::select()
            .expr(Func::count(Expr::col("id")))
            .from("users")
            .to_owned();
        if let Some(filter) = filter {
            count.and_where(filter);
        }
        let (total,): (i64,) = self.db.fetch_one(&count).await?;
        Ok(UserList { users, total })
    }

    /// The `WHERE` condition of [`list`](Self::list): a case-insensitive substring of the
    /// username or email (no pattern syntax, so input matches literally) and a status.
    fn list_filter(&self, query: &UserQuery) -> Result<Option<Expr>> {
        let mut conditions = Vec::new();
        if let Some(needle) = query
            .search
            .as_deref()
            .map(str::trim)
            .filter(|search| !search.is_empty())
        {
            let needle = fold(needle);
            let dialect = self.db.dialect();
            let sql = match dialect {
                Dialect::Postgres => {
                    "(strpos(username_folded, ?) > 0 OR strpos(email_folded, ?) > 0)"
                }
                Dialect::MySql | Dialect::Sqlite => {
                    "(instr(username_folded, ?) > 0 OR instr(email_folded, ?) > 0)"
                }
            };
            conditions.push(frag(dialect, sql, [needle.clone(), needle])?);
        }
        if let Some(status) = query.status {
            conditions.push(Expr::col("status").eq(status.as_str()));
        }
        Ok(conditions.into_iter().reduce(|all, next| all.and(next)))
    }

    /// Change an account's username, email or status.
    ///
    /// An account change that alters what the account's sessions or links stand for ends
    /// them, in the same transaction as the change: a new email address or a new status
    /// bumps the credential epoch (ending every session, so blocking and then unblocking
    /// never revives an old session) and deletes every outstanding token (reset and
    /// verification links), and a new email address also clears its verification (the
    /// confirmation was of the old address, so a reset link is never sent to the new one
    /// until it is confirmed) and the choice of update emails, which was made for the old one.
    pub async fn update(
        &self,
        gate: &crate::Authorized,
        id: Uuid,
        update: UserUpdate,
    ) -> Result<User> {
        gate.admitted_by(self.mint.as_ref())?;
        let username = update.username.as_deref().map(str::trim);
        let email = update.email.as_deref().map(str::trim);
        let mut errors = ValidationErrors::new();
        if let Some(username) = username {
            check_username_shape(&mut errors, username);
        }
        if let Some(email) = email {
            check_email(&mut errors, email);
        }
        errors.into_result()?;

        let mut tx = self.db.begin_write().await?;
        let current = fetch_user(&mut tx, id).await?;
        // The reserved placeholder shape (eighth review Y8): only an unconfirmed sign-up keeps
        // its own, unchanged.
        if let Some(username) = username
            && is_reserved_username(username)
            && username != current.username
        {
            let mut errors = ValidationErrors::new();
            check_username(&mut errors, username);
            return Err(errors.into());
        }
        let email_changed = email.is_some_and(|email| !same_address(email, &current.email));
        let status_changed = update.status.is_some_and(|status| status != current.status);

        let mut statement = Query::update();
        statement
            .table("users")
            .value("updated_at", Timestamp::now())
            .and_where(Expr::col("id").eq(id));
        if let Some(username) = username {
            statement
                .value("username", username)
                .value("username_folded", fold(username));
        }
        if let Some(email) = email {
            statement
                .value("email", email)
                .value("email_folded", fold(email));
        }
        if email_changed {
            statement.values(not_confirmed(Timestamp::now()));
        }
        if let Some(status) = update.status {
            statement.value("status", status.as_str());
        }
        // Matched rows, also on MySQL (sqlx connects with CLIENT_FOUND_ROWS).
        let matched = tx.execute(&statement).await.map_err(map_unique)?;
        if matched == 0 {
            return Err(Error::not_found("user"));
        }
        if email_changed || status_changed {
            end_credentials(&mut tx, id).await?;
        }
        if status_changed && update.status == Some(UserStatus::Active) {
            // Whoever becomes active without having confirmed their address chose nothing about
            // update emails: an earlier version let whoever typed the address choose.
            tx.execute(
                &Query::update()
                    .table("users")
                    .values(updates_choice(false, Timestamp::now()))
                    .and_where(Expr::col("id").eq(id))
                    .and_where(Expr::col("email_verified_at").is_null())
                    .to_owned(),
            )
            .await?;
        }
        let user = fetch_user(&mut tx, id).await?;
        tx.commit().await?;
        Ok(user)
    }

    /// Replace the password after checking it against the policy. Like a reset, this
    /// voids outstanding reset tokens and bumps the credential epoch, ending sessions that
    /// are resolved with [`AccessService::principal_for_session`](crate::AccessService::principal_for_session).
    pub async fn set_password(
        &self,
        gate: &crate::Authorized,
        id: Uuid,
        password: &str,
    ) -> Result<()> {
        self.set_password_with(gate, id, password, None).await
    }

    /// [`set_password`](Self::set_password) with the password hashed ahead
    /// ([`prepare_password`](Self::prepare_password)); the policy is still checked on `password`.
    pub async fn set_password_prepared(
        &self,
        gate: &crate::Authorized,
        id: Uuid,
        password: &str,
        prepared: PreparedPassword,
    ) -> Result<()> {
        self.set_password_with(gate, id, password, Some(prepared))
            .await
    }

    async fn set_password_with(
        &self,
        gate: &crate::Authorized,
        id: Uuid,
        password: &str,
        prepared: Option<PreparedPassword>,
    ) -> Result<()> {
        gate.admitted_by(self.mint.as_ref())?;
        let user = self.get(id).await?;
        validate_password_for(&user, password)?;
        let hash = match prepared {
            Some(prepared) => prepared.into_parts().0,
            None => self.config.hashing.hash(password).await?,
        };
        let mut tx = self.db.begin_write().await?;
        store_password(&mut tx, id, &hash, Timestamp::now()).await?;
        tx.commit().await
    }

    /// The account's current credential epoch (see [`LoginOutcome::Success`]).
    pub async fn credential_epoch(&self, id: Uuid) -> Result<i64> {
        let (epoch,): (i64,) = self
            .db
            .fetch_optional(
                &Query::select()
                    .column("credential_epoch")
                    .from("users")
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await?
            .ok_or_else(|| Error::not_found("user"))?;
        Ok(epoch)
    }

    /// End every session of the account (those resolved with
    /// [`AccessService::principal_for_session`](crate::AccessService::principal_for_session))
    /// by bumping its credential epoch, and void a sign-in link it was given and one that waits
    /// to confirm an address (it is bound to the epoch). Returns the new epoch.
    pub async fn end_sessions(&self, gate: &crate::Authorized, id: Uuid) -> Result<i64> {
        gate.admitted_by(self.mint.as_ref())?;
        let links = [
            crate::TokenPurpose::SignIn.as_str(),
            crate::TokenPurpose::SignInRecovery.as_str(),
            crate::TokenPurpose::ConfirmAddress.as_str(),
        ];
        self.db
            .execute(
                &Query::delete()
                    .from_table("user_tokens")
                    .and_where(Expr::col("user_id").eq(id))
                    .and_where(Expr::col("purpose").is_in(links))
                    .to_owned(),
            )
            .await?;
        let updated = self
            .db
            .execute(
                &Query::update()
                    .table("users")
                    .value("credential_epoch", Expr::col("credential_epoch").add(1))
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await?;
        if updated == 0 {
            return Err(Error::not_found("user"));
        }
        self.credential_epoch(id).await
    }

    /// When the account's email address was confirmed; `None` while a self-registration
    /// awaits confirmation (such an account cannot log in).
    pub async fn email_verified_at(&self, id: Uuid) -> Result<Option<DateTime<Utc>>> {
        let (at,): (Option<Timestamp>,) = self
            .db
            .fetch_optional(
                &Query::select()
                    .column("email_verified_at")
                    .from("users")
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await?
            .ok_or_else(|| Error::not_found("user"))?;
        Ok(at.map(|at| at.as_datetime()))
    }

    /// Whether the account wants emails about updates of the product and its security. Default
    /// off, and off again when an administrator gives the account another address. Nothing sends
    /// those messages yet; whatever does must ask too that the address is confirmed.
    pub async fn updates_opt_in(&self, id: Uuid) -> Result<bool> {
        Ok(self.updates_choice(id).await?.0)
    }

    /// [`updates_opt_in`](Self::updates_opt_in), and since when: `None` when it wants none, and for a
    /// choice that an earlier version stored without its time.
    pub async fn updates_choice(&self, id: Uuid) -> Result<(bool, Option<DateTime<Utc>>)> {
        let (opt_in, at): (bool, Option<Timestamp>) = self
            .db
            .fetch_optional(
                &Query::select()
                    .columns(["updates_opt_in", "updates_opt_in_at"])
                    .from("users")
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await?
            .ok_or_else(|| Error::not_found("user"))?;
        Ok((opt_in, at.map(|at| at.as_datetime())))
    }

    /// Store what the account itself says about update emails: that it wants them, as of now, or
    /// that it does not. Saying the same again changes nothing. It gives no authority, so it does
    /// not go through the gate; whoever calls it asks that it is the account that speaks.
    pub async fn choose_updates(&self, id: Uuid, wanted: bool) -> Result<()> {
        self.db
            .execute(
                &Query::update()
                    .table("users")
                    .values(updates_choice(wanted, Timestamp::now()))
                    .and_where(Expr::col("id").eq(id))
                    .and_where(Expr::col("updates_opt_in").eq(!wanted))
                    .to_owned(),
            )
            .await
            .map(drop)
    }

    pub async fn delete(&self, gate: &crate::Authorized, id: Uuid) -> Result<()> {
        gate.admitted_by(self.mint.as_ref())?;
        let deleted = self
            .db
            .execute(
                &Query::delete()
                    .from_table("users")
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await?;
        if deleted == 0 {
            return Err(Error::not_found("user"));
        }
        Ok(())
    }

    /// Replace the user's explicitly assigned roles. `anonymous` and `authenticated` are
    /// implicit and cannot be assigned.
    pub async fn assign_roles<I, S>(
        &self,
        gate: &crate::Authorized,
        id: Uuid,
        roles: I,
    ) -> Result<()>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        gate.admitted_by(self.mint.as_ref())?;
        let roles: Vec<String> = roles
            .into_iter()
            .map(Into::into)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let existing: BTreeSet<String> = if roles.is_empty() {
            BTreeSet::new()
        } else {
            let rows: Vec<(String,)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .column("name")
                        .from("roles")
                        .and_where(Expr::col("name").is_in(roles.iter().map(String::as_str)))
                        .to_owned(),
                )
                .await?;
            rows.into_iter().map(|(name,)| name).collect()
        };
        let mut errors = ValidationErrors::new();
        for role in &roles {
            if role == ANONYMOUS_ROLE || role == AUTHENTICATED_ROLE {
                errors.add("roles", msg!("auth-roles-implicit", role = role));
            } else if !existing.contains(role) {
                errors.add("roles", msg!("auth-roles-missing", role = role));
            }
        }
        errors.into_result()?;
        self.get(id).await?;

        let mut tx = self.db.begin_write().await?;
        let current: BTreeSet<String> = tx
            .fetch_all::<(String,)>(
                &Query::select()
                    .column("role")
                    .from("user_roles")
                    .and_where(Expr::col("user_id").eq(id))
                    .to_owned(),
            )
            .await?
            .into_iter()
            .map(|(role,)| role)
            .collect();
        if current != roles.iter().cloned().collect::<BTreeSet<_>>() {
            // What the account may do changed: its sessions and links end with it.
            end_credentials(&mut tx, id).await?;
        }
        tx.execute(
            &Query::delete()
                .from_table("user_roles")
                .and_where(Expr::col("user_id").eq(id))
                .to_owned(),
        )
        .await?;
        if !roles.is_empty() {
            let mut insert = Query::insert();
            insert.into_table("user_roles").columns(["user_id", "role"]);
            for role in &roles {
                insert
                    .values([id.into(), role.as_str().into()])
                    .map_err(built)?;
            }
            tx.execute(&insert).await?;
        }
        tx.commit().await
    }

    /// Explicitly assigned roles, by name. Excludes the implicit `authenticated` role.
    pub async fn roles_of(&self, id: Uuid) -> Result<Vec<String>> {
        let rows: Vec<(String,)> = self
            .db
            .fetch_all(
                &Query::select()
                    .column("role")
                    .from("user_roles")
                    .and_where(Expr::col("user_id").eq(id))
                    .order_by("role", Order::Asc)
                    .to_owned(),
            )
            .await?;
        Ok(rows.into_iter().map(|(role,)| role).collect())
    }

    /// Public summaries of the users with these ids, keyed by id; unknown ids are skipped.
    pub async fn summaries(&self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, UserSummary>> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let rows: Vec<(Uuid, String, String)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["id", "username", "email"])
                    .from("users")
                    .and_where(Expr::col("id").is_in(ids.iter().copied()))
                    .to_owned(),
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|(id, username, email)| {
                (
                    id,
                    UserSummary {
                        id,
                        username,
                        email,
                    },
                )
            })
            .collect())
    }

    /// Explicitly assigned roles of each of these users (as [`roles_of`](Self::roles_of)),
    /// keyed by id. Users without roles map to an empty list.
    pub async fn roles_of_many(&self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, Vec<String>>> {
        let mut roles: BTreeMap<Uuid, Vec<String>> =
            ids.iter().map(|id| (*id, Vec::new())).collect();
        if ids.is_empty() {
            return Ok(roles);
        }
        let rows: Vec<(Uuid, String)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["user_id", "role"])
                    .from("user_roles")
                    .and_where(Expr::col("user_id").is_in(ids.iter().copied()))
                    .order_by("role", Order::Asc)
                    .to_owned(),
            )
            .await?;
        for (id, role) in rows {
            roles.entry(id).or_default().push(role);
        }
        Ok(roles)
    }

    /// Ids of active users holding at least one administrator role.
    pub async fn active_admin_ids(&self) -> Result<Vec<Uuid>> {
        let rows: Vec<(Uuid,)> = self
            .db
            .fetch_all(
                &Query::select()
                    .distinct()
                    .column(("u", "id"))
                    .from_as("users", "u")
                    .join_as(
                        JoinType::InnerJoin,
                        "user_roles",
                        "ur",
                        Expr::col(("ur", "user_id")).equals(("u", "id")),
                    )
                    .join_as(
                        JoinType::InnerJoin,
                        "roles",
                        "r",
                        Expr::col(("r", "name")).equals(("ur", "role")),
                    )
                    .and_where(Expr::col(("r", "is_admin")).eq(true))
                    .and_where(Expr::col(("u", "status")).eq(UserStatus::Active.as_str()))
                    .order_by(("u", "id"), Order::Asc)
                    .to_owned(),
            )
            .await?;
        Ok(rows.into_iter().map(|(id,)| id).collect())
    }

    /// Check credentials. `identifier` is a username or an email address (they cannot
    /// collide: usernames may not contain `@`).
    ///
    /// Every failure — unknown account, wrong password, blocked or unconfirmed account,
    /// throttled — is the same [`Error::Unauthenticated`]. Use
    /// [`authenticate_detailed`](Self::authenticate_detailed) to tell a throttled attempt
    /// apart (the two share all behaviour otherwise).
    pub async fn authenticate(
        &self,
        identifier: &str,
        password: &str,
        client_ip: Option<IpAddr>,
    ) -> Result<User> {
        match self
            .authenticate_detailed(identifier, password, client_ip)
            .await?
        {
            LoginOutcome::Success { user, .. } => Ok(user),
            LoginOutcome::Failed | LoginOutcome::Throttled { .. } => Err(Error::Unauthenticated),
        }
    }

    /// Check credentials, reporting a throttled attempt separately so the interface can
    /// say "too many attempts, try again in N seconds".
    ///
    /// # Enumeration
    ///
    /// Unknown accounts, wrong passwords and blocked or unconfirmed accounts all give
    /// [`LoginOutcome::Failed`], and each costs exactly one Argon2 computation (a dummy one
    /// when there is no usable hash), so neither the result nor the work done reveals
    /// whether an account exists. Failures count against the *account* when the
    /// identifier names one, whichever of its username or email was typed, and otherwise
    /// against the identifier trimmed and lowercased; both buckets lock out after the same
    /// number of failures for the same time, so [`LoginOutcome::Throttled`] does not
    /// reveal existence either. (One residual signal is accepted: someone who already
    /// holds both a username and an email can learn whether they belong to the same
    /// account by exhausting one and trying the other — at the cost of locking it out and
    /// spending their per-IP budget.)
    ///
    /// # Lockout trade-off
    ///
    /// Per-account limits stop distributed guessing but let anyone who knows a username
    /// lock its owner out. The consequence is bounded rather than prevented:
    ///
    /// * the lockout lasts at most [`ThrottleConfig::window`] after the last counted
    ///   failure, and refused attempts are not recorded, so it cannot be extended by
    ///   hammering — only by more failures, each of which counts against the sender's
    ///   address;
    /// * the per-IP limit is the primary defence: one address can lock out at most
    ///   `max_failures_per_ip / max_failures_per_identifier` accounts per window;
    /// * the owner can always escape with a password reset, which clears the account's
    ///   failures ([`reset_password`](Self::reset_password));
    /// * a throttled attempt never checks the password, so lockout never helps guessing.
    ///
    /// A determined attacker with many addresses can keep one account locked; that is the
    /// accepted price of not allowing unbounded distributed guessing.
    ///
    /// # Concurrency
    ///
    /// The limit holds under concurrent attempts (record first, count second; see the
    /// `throttle` module). On success the account's failures are cleared,
    /// `last_login_at` is stamped and a hash weaker than the configuration is upgraded.
    pub async fn authenticate_detailed(
        &self,
        identifier: &str,
        password: &str,
        client_ip: Option<IpAddr>,
    ) -> Result<LoginOutcome> {
        let typed = fold(identifier.trim());
        let mut select = select_users();
        let found: Option<Credentials> = self
            .db
            .fetch_optional(
                select
                    .columns(["password_hash", "credential_epoch"])
                    .and_where(
                        Expr::col("username_folded")
                            .eq(typed.as_str())
                            .or(Expr::col("email_folded").eq(typed.as_str())),
                    ),
            )
            .await?;
        let key = match &found {
            Some(found) => account_key(found.user.id),
            None => typed,
        };

        let now = Utc::now();
        let limit = self.credential_limit(throttle::LOGIN);
        // The client's network as a whole too (ninth review Z4), counted like the rest: a
        // failure stays, anything else is forgotten.
        let network_limit = self.network_limit(throttle::LOGIN_NETWORK);
        let attempt =
            match throttle::admit_client(&self.db, &limit, &network_limit, &key, client_ip, now)
                .await?
            {
                ClientAdmission::Admitted(attempt) => attempt,
                ClientAdmission::Throttled(retry_after) => {
                    return Ok(LoginOutcome::Throttled { retry_after });
                }
            };

        let hashing = &self.config.hashing;
        // The client, its network and the account each hold only their share of hashing,
        // charged whatever the outcome (tenth review A1): a success clears the failure
        // counts above, never this budget.
        let claim = HashClaim::new().client(client_ip).account(key.clone());
        let verified = match &found {
            Some(found) => {
                hashing
                    .verify_as(&claim, password, &found.password_hash)
                    .await
            }
            None => hashing
                .dummy_verify_as(&claim, password)
                .await
                .map(|()| Verification::Invalid),
        };
        let verified = match verified {
            Ok(verified) => verified,
            // Eighth review Y7: no hashing permit came free in time. Nothing was checked, for
            // an account or an unknown name alike, so the attempt counts against nobody and
            // the answer is the same: retry shortly.
            Err(error) if crate::password::is_hashing_busy(&error) => {
                attempt.forget(&self.db).await?;
                tracing::warn!("login answered busy: password hashing is saturated");
                return Ok(LoginOutcome::Throttled {
                    retry_after: LOGIN_BUSY_RETRY,
                });
            }
            Err(error) => return Err(error),
        };
        let found = match found {
            Some(found) if verified != Verification::Invalid && found.may_log_in() => found,
            _ => {
                // The attempt stays recorded: it is the failure.
                attempt
                    .failed(&self.db, &limit, &network_limit, now)
                    .await?;
                return Ok(LoginOutcome::Failed);
            }
        };

        let id = found.user.id;
        attempt.succeeded(&self.db, throttle::LOGIN, &key).await?;
        if verified == Verification::ValidNeedsRehash {
            // A busy rehash is left for a later login: the password was checked.
            match hashing
                .upgrade_as(&claim, password, &found.password_hash)
                .await
            {
                Ok(upgraded) => {
                    // Only replace the hash that was verified: a concurrent password change
                    // wins.
                    self.db
                        .execute(
                            &Query::update()
                                .table("users")
                                .value("password_hash", upgraded)
                                .and_where(Expr::col("id").eq(id))
                                .and_where(
                                    Expr::col("password_hash").eq(found.password_hash.as_str()),
                                )
                                .to_owned(),
                        )
                        .await?;
                }
                Err(error) if crate::password::is_hashing_busy(&error) => {
                    tracing::info!("password rehash deferred: hashing is busy");
                }
                Err(error) => return Err(error),
            }
        }
        self.signed_in(id, Timestamp::saturating(now)).await?;
        Ok(LoginOutcome::Success {
            user: self.get(id).await?,
            credential_epoch: found.credential_epoch,
        })
    }

    /// Stamp account `id` as last signed in at `now`.
    pub(crate) async fn signed_in(&self, id: Uuid, now: Timestamp) -> Result<()> {
        self.db
            .execute(
                &Query::update()
                    .table("users")
                    .value("last_login_at", now)
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await
            .map(drop)
    }

    /// The per-network budget of failures of `action` (ninth review Z4).
    pub(crate) fn network_limit(&self, action: &'static str) -> Limit {
        let throttle = &self.config.throttle;
        Limit {
            action,
            max_per_key: std::cmp::max(
                throttle.max_failures_per_network,
                throttle.max_failures_per_ip,
            ),
            max_per_ip: i64::MAX,
            window: throttle.window,
        }
    }

    /// The per-key and per-client budget of failed credential checks of `action` (passwords
    /// at login, second-step codes).
    pub(crate) fn credential_limit(&self, action: &'static str) -> Limit {
        let throttle = &self.config.throttle;
        Limit {
            action,
            max_per_key: throttle.max_failures_per_identifier,
            max_per_ip: throttle.max_failures_per_ip,
            window: throttle.window,
        }
    }
}

/// The throttling key of an account's login failures. Typed identifiers that match no
/// account are used as keys as they are (trimmed, lowercased); one that happens to equal
/// an account key matches no account itself (it has no `@` and usernames have no `:`), so
/// it only counts against that account as typing its username would.
pub(crate) fn account_key(id: Uuid) -> String {
    format!("user:{id}")
}

/// One user by id, inside a transaction.
pub(crate) async fn fetch_user(tx: &mut Tx, id: Uuid) -> Result<User> {
    let row: UserRow = tx
        .fetch_optional(&select_users().and_where(Expr::col("id").eq(id)).to_owned())
        .await?
        .ok_or_else(|| Error::not_found("user"))?;
    User::try_from(row)
}

/// What is stored of a choice about update emails, made at `now`.
pub(crate) fn updates_choice(wanted: bool, now: Timestamp) -> [(&'static str, Expr); 2] {
    [
        ("updates_opt_in", Expr::val(wanted)),
        ("updates_opt_in_at", Expr::val(wanted.then_some(now))),
    ]
}

/// What is stored of an account, at `now`, whose address is not confirmed any more: the one place
/// that takes a confirmation back. Whoever chose update emails chose them for the address they had
/// confirmed (eighty-fourth review CA4).
fn not_confirmed(now: Timestamp) -> [(&'static str, Expr); 3] {
    let [opt_in, since] = updates_choice(false, now);
    let nothing = Expr::val(Option::<Timestamp>::None);
    [("email_verified_at", nothing), opt_in, since]
}

/// Store a new password hash: bumps the credential epoch (ending sessions) and voids
/// every outstanding token of the account.
pub(crate) async fn store_password(
    tx: &mut Tx,
    id: Uuid,
    hash: &str,
    now: Timestamp,
) -> Result<()> {
    tx.execute(
        &Query::update()
            .table("users")
            .value("password_hash", hash)
            .value("updated_at", now)
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await?;
    end_credentials(tx, id).await
}

/// End what the account's existing credentials stand for: bump its credential epoch (no
/// session issued before resolves any more) and delete every outstanding token (reset and
/// verification links). Runs in the caller's transaction, with the change that needs it.
pub(crate) async fn end_credentials(tx: &mut Tx, id: Uuid) -> Result<()> {
    tx.execute(
        &Query::update()
            .table("users")
            .value("credential_epoch", Expr::col("credential_epoch").add(1))
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await?;
    tx.execute(
        &Query::delete()
            .from_table("user_tokens")
            .and_where(Expr::col("user_id").eq(id))
            .to_owned(),
    )
    .await?;
    Ok(())
}

pub(crate) fn validate_password_for(user: &User, password: &str) -> Result<()> {
    let mut errors = ValidationErrors::new();
    check_password(&mut errors, password, &user.username, &user.email);
    errors.into_result()
}

/// Duplicate usernames and emails (compared case-insensitively) become field errors.
fn map_unique(error: Error) -> Error {
    db::map_unique(
        error,
        &[
            UniqueField {
                constraint: "users_username_key",
                field: "username",
                message: msg!("auth-already-taken"),
            },
            UniqueField {
                constraint: "users_email_key",
                field: "email",
                message: msg!("auth-already-in-use"),
            },
        ],
    )
}

/// The prefix of the placeholder username an unconfirmed sign-up carries
/// (`pending-<hex>`, [`pending_username`](crate::account::pending_username)): reserved, in
/// any case, so no account can be created, renamed or confirmed with a name that passes for
/// an unconfirmed sign-up (eighth review Y8).
pub const RESERVED_USERNAME_PREFIX: &str = "pending-";

/// Usernames: 3 to 60 characters of `A-Z a-z 0-9 . _ -`, not starting with
/// [`RESERVED_USERNAME_PREFIX`]. Errors are keyed `username`.
pub fn validate_username(username: &str) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    check_username(&mut errors, username);
    errors
}

/// A pragmatic shape check: one `@`, non-empty local part, a dotted domain, no whitespace.
/// Errors are keyed `email`.
pub fn validate_email(email: &str) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    check_email(&mut errors, email);
    errors
}

pub(crate) fn check_username(errors: &mut ValidationErrors, username: &str) {
    check_username_shape(errors, username);
    if is_reserved_username(username) {
        errors.add(
            "username",
            msg!("auth-username-reserved", prefix = RESERVED_USERNAME_PREFIX),
        );
    }
}

/// Whether `username` has the reserved placeholder shape ([`RESERVED_USERNAME_PREFIX`]).
pub(crate) fn is_reserved_username(username: &str) -> bool {
    username
        .get(..RESERVED_USERNAME_PREFIX.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(RESERVED_USERNAME_PREFIX))
}

/// Length and characters only.
fn check_username_shape(errors: &mut ValidationErrors, username: &str) {
    let length = username.chars().count();
    if !(USERNAME_MIN_LEN..=USERNAME_MAX_LEN).contains(&length) {
        errors.add(
            "username",
            msg!(
                "auth-username-length",
                min = USERNAME_MIN_LEN,
                max = USERNAME_MAX_LEN
            ),
        );
    }
    if !username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        errors.add("username", msg!("auth-username-characters"));
    }
}

pub(crate) fn check_email(errors: &mut ValidationErrors, email: &str) {
    let well_formed = email.len() <= EMAIL_MAX_LEN
        && !email.chars().any(|c| c.is_whitespace() || c.is_control())
        && match email.split_once('@') {
            Some((local, domain)) => {
                !local.is_empty()
                    && !domain.contains('@')
                    && domain.contains('.')
                    && domain.split('.').all(|label| !label.is_empty())
            }
            None => false,
        }
        // The folded form must fit its column (compatibility normalization can expand).
        && fold(email).chars().count() <= EMAIL_FOLDED_MAX_LEN;
    if !well_formed {
        errors.add("email", msg!("auth-email-invalid"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames() {
        for ok in ["bob", "Jane.Doe_99-x", &"a".repeat(USERNAME_MAX_LEN)] {
            assert!(validate_username(ok).is_empty(), "{ok}");
        }
        assert_eq!(
            validate_username("ab").get("username"),
            ["must be 3 to 60 characters"]
        );
        assert_eq!(validate_username(&"a".repeat(61)).get("username").len(), 1);
        for bad in ["bob smith", "bob@example.com", "bøb", "<script>"] {
            assert_eq!(
                validate_username(bad).get("username"),
                ["may contain only letters, digits, dots, underscores and hyphens"],
                "{bad}"
            );
        }
        assert_eq!(validate_username("").get("username").len(), 1);
    }

    #[test]
    fn emails() {
        for ok in ["a@b.co", "first.last+tag@sub.example.org"] {
            assert!(validate_email(ok).is_empty(), "{ok}");
        }
        let too_long = format!("{}@example.com", "a".repeat(250));
        for bad in [
            "",
            "plain",
            "@example.com",
            "a@localhost",
            "a@@example.com",
            "a@b@example.com",
            "a@example..com",
            "a@.example.com",
            "a@example.com.",
            "a b@example.com",
            "a@exa\nmple.com",
            &too_long,
        ] {
            assert_eq!(
                validate_email(bad).get("email"),
                ["must be a valid email address"],
                "{bad:?}"
            );
        }
    }

    #[test]
    fn status_round_trips() {
        for status in [UserStatus::Active, UserStatus::Blocked] {
            assert_eq!(
                UserStatus::try_from(status.as_str().to_owned()).expect("known"),
                status
            );
        }
        assert!(matches!(
            UserStatus::try_from("gone".to_owned()),
            Err(Error::Validation(_))
        ));
        assert_eq!(
            serde_json::to_string(&UserStatus::Blocked).expect("serializes"),
            "\"blocked\""
        );
    }

    #[test]
    fn folds_with_full_unicode_lowercasing() {
        assert_eq!(fold("Alice@Example.COM"), "alice@example.com");
        assert_eq!(fold("ÉLODIE@exämple.org"), "élodie@exämple.org");
    }

    #[test]
    fn folding_covers_case_and_compatibility_variants() {
        // Kelvin sign, fullwidth letters, a ligature, sharp s and long s, decomposed
        // accents: every variant folds to the plain form, and folding is idempotent.
        for (variant, plain) in [
            ("\u{212A}evin@example.com", "kevin@example.com"),
            ("\u{FF2B}EVIN@\u{FF45}xample.com", "kevin@example.com"),
            ("\u{FB00}@example.com", "ff@example.com"),
            ("STRAẞE@example.com", "strasse@example.com"),
            ("straße@example.com", "strasse@example.com"),
            ("\u{017F}am@example.com", "sam@example.com"),
            ("e\u{0301}lodie@example.com", "élodie@example.com"),
        ] {
            assert_eq!(fold(variant), plain, "{variant}");
            assert_eq!(fold(&fold(variant)), fold(variant), "{variant}");
        }
        assert_eq!(fold_identifier("Bob"), "bob");
    }

    #[test]
    fn addresses_whose_folded_form_overflows_are_refused() {
        // U+FDFA expands to 18 characters under compatibility normalization.
        let long = format!("{}@example.com", "\u{FDFA}".repeat(60));
        assert!(long.len() <= EMAIL_MAX_LEN);
        assert_eq!(validate_email(&long).get("email").len(), 1);
    }

    #[test]
    fn new_user_debug_redacts_password() {
        let new = NewUser::new("bob", "bob@example.com", "hunter2hunter2");
        let debug = format!("{new:?}");
        assert!(!debug.contains("hunter2"), "{debug}");
        assert!(debug.contains("[redacted]"));
    }

    #[test]
    fn defaults() {
        let throttle = ThrottleConfig::default();
        assert_eq!(throttle.max_failures_per_identifier, 5);
        assert_eq!(throttle.window, Duration::from_secs(900));
        let query = UserQuery::default();
        assert_eq!((query.limit, query.offset), (DEFAULT_PAGE_SIZE, 0));
    }
}
