//! Sessions: a thin, secure-by-default setup over `tower-sessions`, plus typed helpers for
//! the session keys this crate owns (signed-in user, flash messages, flashed validation
//! errors and old input, the intended URL and the CSRF token).

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::{Error, Result, Text, ValidationErrors};
use corlith_db::{Db, SqlxPool};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::task::JoinHandle;
use tower_sessions::cookie::time;
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store::{self, ExpiredDeletion};
use tower_sessions::{Expiry, SessionManagerLayer, SessionStore};
pub use tower_sessions::{MemoryStore, Session};
pub use tower_sessions_sqlx_store::{MySqlStore, PostgresStore, SqliteStore};
use uuid::Uuid;

use crate::headers::SESSION_COOKIE;
use crate::url::{BaseUrl, local_path};

const USER_ID: &str = "corlith.user_id";
const FLASH: &str = "corlith.flash";
const ERRORS: &str = "corlith.errors";
const OLD_INPUT: &str = "corlith.old_input";
const INTENDED: &str = "corlith.intended";
const CLEAR_HISTORY: &str = "corlith.clear_history";
pub(crate) const CSRF_TOKEN: &str = "corlith.csrf_token";

/// Session cookie and lifetime policy.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub base_url: BaseUrl,
    /// Sessions expire after this long without a request.
    pub inactivity: Duration,
}

impl SessionConfig {
    pub const DEFAULT_INACTIVITY: Duration = Duration::from_secs(2 * 60 * 60);

    pub fn new(base_url: BaseUrl) -> Self {
        Self {
            base_url,
            inactivity: Self::DEFAULT_INACTIVITY,
        }
    }
}

/// The session layer: cookie `corlith_session`, `HttpOnly`, `SameSite=Lax`, `Secure` on
/// https, expiring after [`SessionConfig::inactivity`].
pub fn layer<Store: SessionStore + Clone>(
    store: Store,
    config: &SessionConfig,
) -> SessionManagerLayer<Store> {
    let inactivity = time::Duration::try_from(config.inactivity).unwrap_or(time::Duration::HOUR);
    SessionManagerLayer::new(store)
        .with_name(SESSION_COOKIE)
        .with_http_only(true)
        .with_same_site(tower_sessions::cookie::SameSite::Lax)
        .with_secure(config.base_url.is_https())
        .with_path("/")
        .with_expiry(Expiry::OnInactivity(inactivity))
}

/// The session table on MySQL / MariaDB (SQLite's store uses the same name by default).
pub const SESSION_TABLE: &str = "tower_sessions";

/// A session store in the application's database, whichever backend it is: the
/// `tower-sessions-sqlx-store` store for that backend. Build it with [`store_for`].
#[derive(Debug, Clone)]
pub enum DbSessionStore {
    /// `tower_sessions.session` (a schema of its own).
    Postgres(PostgresStore),
    /// `<current database>.tower_sessions`.
    MySql(MySqlStore),
    /// `tower_sessions`.
    Sqlite(SqliteStore),
}

/// The session store for `db`, with its table created if missing (idempotent).
///
/// On MySQL and MariaDB the store is pointed at the database `db` is connected to; by
/// default it would create and use a separate `tower_sessions` database, which would be
/// shared by every application (and every test database) on the server.
pub async fn store_for(db: &Db) -> Result<DbSessionStore> {
    store_for_role(db, None).await
}

/// [`store_for`] for an application running as a low-privilege role: the table is created
/// on `owner` (the schema owner's connection, which may run DDL) when given, and the store
/// itself uses `db`.
pub async fn store_for_role(db: &Db, owner: Option<&Db>) -> Result<DbSessionStore> {
    if let Some(owner) = owner {
        Box::pin(store_for_role(owner, None)).await?;
    }
    let migrate = owner.is_none();
    let schema = |error: String| Error::storage(format!("session schema: {error}"));
    let migrated =
        |error: corlith_db::sqlx::Error| Error::storage(format!("session schema: {error}"));
    let pool = db.sqlx_pool().ok_or_else(|| {
        Error::internal("sessions need the database pool, not a transaction's handle")
    })?;
    Ok(match pool {
        SqlxPool::Postgres(pool) => {
            let store = PostgresStore::new(pool.clone());
            if migrate {
                store.migrate().await.map_err(migrated)?;
            }
            DbSessionStore::Postgres(store)
        }
        SqlxPool::MySql(pool) => {
            let database = pool
                .connect_options()
                .get_database()
                .map(str::to_owned)
                .ok_or_else(|| {
                    Error::config("the MySQL database URL must name a database for sessions")
                })?;
            let store = MySqlStore::new(pool.clone())
                .with_schema_name(database)
                .map_err(schema)?
                .with_table_name(SESSION_TABLE)
                .map_err(schema)?;
            if migrate {
                store.migrate().await.map_err(migrated)?;
            }
            DbSessionStore::MySql(store)
        }
        SqlxPool::Sqlite(pool) => {
            let store = SqliteStore::new(pool.clone())
                .with_table_name(SESSION_TABLE)
                .map_err(schema)?;
            if migrate {
                store.migrate().await.map_err(migrated)?;
            }
            DbSessionStore::Sqlite(store)
        }
    })
}

/// The key a session is stored under: a SHA-256 digest of its id (truncated to the id's
/// 128 bits), so the session table never holds a usable cookie value. A reader of the
/// database (a backup, a leaked file, a co-tenant of the host) cannot hijack sessions from
/// it (third review T11); the session id itself is 128 random bits, so the digest needs no
/// salt to resist guessing.
pub fn stored_id(id: &Id) -> Id {
    use sha2::{Digest, Sha256};
    let digest = Sha256::new()
        .chain_update(b"corlith-session-id:")
        .chain_update(id.0.to_le_bytes())
        .finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Id(i128::from_le_bytes(bytes))
}

/// `record` as stored: under [`stored_id`].
fn at_rest(record: &Record) -> Record {
    Record {
        id: stored_id(&record.id),
        data: record.data.clone(),
        expiry_date: record.expiry_date,
    }
}

impl DbSessionStore {
    async fn create_stored(&self, record: &mut Record) -> session_store::Result<()> {
        match self {
            Self::Postgres(store) => store.create(record).await,
            Self::MySql(store) => store.create(record).await,
            Self::Sqlite(store) => store.create(record).await,
        }
    }
}

#[async_trait]
impl SessionStore for DbSessionStore {
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        loop {
            let mut stored = at_rest(record);
            let key = stored.id;
            self.create_stored(&mut stored).await?;
            if stored.id == key {
                return Ok(());
            }
            // The digest collided and the store chose another key, which no id maps to:
            // drop that row and try a fresh id.
            self.delete_stored(&stored.id).await?;
            record.id = Id::default();
        }
    }

    async fn save(&self, record: &Record) -> session_store::Result<()> {
        let stored = at_rest(record);
        match self {
            Self::Postgres(store) => store.save(&stored).await,
            Self::MySql(store) => store.save(&stored).await,
            Self::Sqlite(store) => store.save(&stored).await,
        }
    }

    async fn load(&self, id: &Id) -> session_store::Result<Option<Record>> {
        let key = stored_id(id);
        let loaded = match self {
            Self::Postgres(store) => store.load(&key).await,
            Self::MySql(store) => store.load(&key).await,
            Self::Sqlite(store) => store.load(&key).await,
        }?;
        Ok(loaded.map(|record| Record { id: *id, ..record }))
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.delete_stored(&stored_id(id)).await
    }
}

impl DbSessionStore {
    async fn delete_stored(&self, key: &Id) -> session_store::Result<()> {
        match self {
            Self::Postgres(store) => store.delete(key).await,
            Self::MySql(store) => store.delete(key).await,
            Self::Sqlite(store) => store.delete(key).await,
        }
    }
}

#[async_trait]
impl ExpiredDeletion for DbSessionStore {
    async fn delete_expired(&self) -> session_store::Result<()> {
        match self {
            Self::Postgres(store) => store.delete_expired().await,
            Self::MySql(store) => store.delete_expired().await,
            Self::Sqlite(store) => store.delete_expired().await,
        }
    }
}

/// Spawn a task deleting expired sessions every `period`. Abort the handle to stop it.
pub fn spawn_cleanup<Store>(store: Store, period: Duration) -> JoinHandle<()>
where
    Store: ExpiredDeletion + Clone + 'static,
{
    tokio::spawn(async move {
        if let Err(error) = store.continuously_delete_expired(period).await {
            tracing::error!(%error, "expired session cleanup stopped");
        }
    })
}

fn session_error(error: tower_sessions::session::Error) -> Error {
    Error::internal(format!("session: {error}"))
}

pub(crate) async fn get<T: serde::de::DeserializeOwned>(
    session: &Session,
    key: &str,
) -> Result<Option<T>> {
    session.get(key).await.map_err(session_error)
}

pub(crate) async fn insert(session: &Session, key: &str, value: impl Serialize) -> Result<()> {
    session.insert(key, value).await.map_err(session_error)
}

async fn take<T: serde::de::DeserializeOwned>(session: &Session, key: &str) -> Result<Option<T>> {
    session.remove(key).await.map_err(session_error)
}

/// Sign `user` in. The session id is cycled (preventing session fixation) and the CSRF
/// token rotated; the new token reaches the client on this response.
pub async fn login(session: &Session, user: Uuid) -> Result<()> {
    session.cycle_id().await.map_err(session_error)?;
    insert(session, USER_ID, user).await?;
    clear_history(session).await?;
    crate::csrf::rotate(session).await.map(drop)
}

/// Sign out: everything the session held is destroyed, and its id with it. What is left is one
/// with nobody in it, under a new id (whoever knew the old one knows nothing of it), given a new
/// CSRF token on the same response; its first page clears the browser's history state
/// ([`clear_history`]).
pub async fn logout(session: &Session) -> Result<()> {
    session.clear().await;
    // Not `flush`: it deletes the stored session too, but what is written afterwards would be
    // stored under the same id again.
    session.cycle_id().await.map_err(session_error)?;
    clear_history(session).await
}

/// Ask the next page rendered for this session to clear the browser's history state
/// (Inertia's `clearHistory`: the key of encrypted history is replaced, so pages kept by the
/// browser — secrets and recovery codes included — can no longer be restored without asking
/// the server again). Set at every sign-in and sign-out (fifteenth review F5).
pub async fn clear_history(session: &Session) -> Result<()> {
    insert(session, CLEAR_HISTORY, true).await
}

/// Read and clear the request of [`clear_history`].
pub(crate) async fn take_clear_history(session: &Session) -> Result<bool> {
    Ok(take::<bool>(session, CLEAR_HISTORY).await?.unwrap_or(false))
}

/// The signed-in user, if any.
pub async fn current_user_id(session: &Session) -> Result<Option<Uuid>> {
    get(session, USER_ID).await
}

/// Severity of a flash message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FlashLevel {
    Success,
    Info,
    Warning,
    Error,
}

/// A one-time message shown on the next rendered page. A message of the interface catalogue
/// is kept as one in the session and shown in the language of the page that shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flash {
    pub level: FlashLevel,
    #[serde(with = "corlith_i18n::stored")]
    pub message: Text,
}

impl Flash {
    pub fn new(level: FlashLevel, message: impl Into<Text>) -> Self {
        Self {
            level,
            message: message.into(),
        }
    }

    pub fn success(message: impl Into<Text>) -> Self {
        Self::new(FlashLevel::Success, message)
    }

    pub fn info(message: impl Into<Text>) -> Self {
        Self::new(FlashLevel::Info, message)
    }

    pub fn warning(message: impl Into<Text>) -> Self {
        Self::new(FlashLevel::Warning, message)
    }

    pub fn error(message: impl Into<Text>) -> Self {
        Self::new(FlashLevel::Error, message)
    }
}

/// Queue a flash message for the next rendered page.
pub async fn flash(session: &Session, message: Flash) -> Result<()> {
    let mut messages: Vec<Flash> = get(session, FLASH).await?.unwrap_or_default();
    messages.push(message);
    insert(session, FLASH, messages).await
}

/// Read and clear queued flash messages.
pub async fn take_flash(session: &Session) -> Result<Vec<Flash>> {
    Ok(take(session, FLASH).await?.unwrap_or_default())
}

/// Validation errors carried across a redirect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlashedErrors {
    /// The `X-Inertia-Error-Bag` of the failed request, if any.
    pub bag: Option<String>,
    pub errors: ValidationErrors,
}

#[derive(Serialize, Deserialize)]
struct StoredErrors {
    bag: Option<String>,
    errors: BTreeMap<String, StoredMessages>,
}

#[derive(Serialize, Deserialize)]
struct StoredMessages(#[serde(with = "corlith_i18n::stored::list")] Vec<Text>);

/// Flash validation errors (optionally for a named error bag) for the next page.
pub async fn flash_errors(
    session: &Session,
    errors: &ValidationErrors,
    bag: Option<&str>,
) -> Result<()> {
    let stored = StoredErrors {
        bag: bag.map(str::to_owned),
        errors: errors
            .iter()
            .map(|(field, messages)| (field.to_owned(), StoredMessages(messages.to_vec())))
            .collect(),
    };
    insert(session, ERRORS, stored).await
}

/// Read and clear flashed validation errors.
pub async fn take_errors(session: &Session) -> Result<Option<FlashedErrors>> {
    let Some(stored) = take::<StoredErrors>(session, ERRORS).await? else {
        return Ok(None);
    };
    let mut errors = ValidationErrors::new();
    for (field, StoredMessages(messages)) in stored.errors {
        for message in messages {
            errors.add(field.clone(), message);
        }
    }
    Ok(Some(FlashedErrors {
        bag: stored.bag,
        errors,
    }))
}

/// Words that mark an input field whose value must never be echoed back or stored in the
/// session (credentials, tokens, secrets, card and identity numbers).
const SENSITIVE_WORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "pwd",
    "token",
    "secret",
    "api_key",
    "apikey",
    "private_key",
    "credential",
    "otp",
    "cvv",
    "cvc",
    "card_number",
    "ssn",
];
/// Most top-level fields kept as old input; the rest are dropped.
pub const MAX_OLD_INPUT_FIELDS: usize = 100;
/// Longest text value kept as old input; longer values are dropped, not truncated.
pub const MAX_OLD_INPUT_VALUE_BYTES: usize = 8 * 1024;

/// Whether an input field must never be echoed back.
fn is_sensitive(field: &str) -> bool {
    let field = field.to_ascii_lowercase().replace('-', "_");
    SENSITIVE_WORDS.iter().any(|word| field.contains(word))
}

/// Remove sensitive fields at any depth and over-long text values, in place. Returns
/// whether `value` itself should be kept.
fn scrub(value: &mut Value) -> bool {
    match value {
        Value::String(text) => text.len() <= MAX_OLD_INPUT_VALUE_BYTES,
        Value::Array(items) => {
            items.retain_mut(scrub);
            true
        }
        Value::Object(fields) => {
            fields.retain(|field, value| !is_sensitive(field) && scrub(value));
            true
        }
        _ => true,
    }
}

/// Flash submitted input so a re-rendered form can be refilled. Sensitive fields (named like
/// a password, token, secret, key, card or identity number — at any nesting depth) are
/// dropped, as are text values over [`MAX_OLD_INPUT_VALUE_BYTES`] and fields beyond the
/// first [`MAX_OLD_INPUT_FIELDS`], which bounds what a request can put in the session.
pub async fn flash_old_input(session: &Session, input: Map<String, Value>) -> Result<()> {
    let mut input = Value::Object(input.into_iter().take(MAX_OLD_INPUT_FIELDS).collect());
    scrub(&mut input);
    let Value::Object(input) = input else {
        return Ok(());
    };
    insert(session, OLD_INPUT, input).await
}

/// Read and clear flashed input.
pub async fn take_old_input(session: &Session) -> Result<Map<String, Value>> {
    Ok(take(session, OLD_INPUT).await?.unwrap_or_default())
}

/// Remember where an unauthenticated visitor was going. Only same-origin paths are
/// stored; anything else is ignored.
pub async fn set_intended(session: &Session, path: &str) -> Result<()> {
    match local_path(path) {
        Some(path) => insert(session, INTENDED, path).await,
        None => Ok(()),
    }
}

/// Read and clear the intended path, re-validated so a tampered store cannot produce an
/// open redirect.
pub async fn take_intended(session: &Session) -> Result<Option<String>> {
    let stored: Option<String> = take(session, INTENDED).await?;
    Ok(stored.filter(|path| local_path(path).is_some()))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn session() -> Session {
        Session::new(None, Arc::new(MemoryStore::default()), None)
    }

    #[tokio::test]
    async fn login_cycles_id_and_logout_destroys() {
        let session = session();
        session.insert("x", 1).await.expect("insert");
        session.save().await.expect("save");
        let before = session.id();
        let user = Uuid::now_v7();
        login(&session, user).await.expect("login");
        session.save().await.expect("save");
        assert_ne!(session.id(), before);
        assert_eq!(current_user_id(&session).await.expect("read"), Some(user));
        assert!(crate::csrf::token(&session).await.expect("read").is_some());
        logout(&session).await.expect("logout");
        assert_eq!(current_user_id(&session).await.expect("read"), None);
        assert!(session.id().is_none());
    }

    /// Review 46 AM3: what is kept after a sign-out is stored under a new id.
    #[tokio::test]
    async fn logout_ends_the_id() {
        let store = Arc::new(MemoryStore::default());
        let first = Session::new(None, store.clone(), None);
        login(&first, Uuid::now_v7()).await.expect("login");
        first.save().await.expect("save");
        let old = first.id().expect("an id");
        // The request that signs out: once with the session read before, once without.
        for read in [true, false] {
            let session = Session::new(Some(old), store.clone(), None);
            if read {
                current_user_id(&session).await.expect("read");
            }
            logout(&session).await.expect("logout");
            flash(&session, Flash::success("Goodbye"))
                .await
                .expect("flash");
            session.save().await.expect("save");
            assert_ne!(session.id(), Some(old), "read before: {read}");
            assert!(store.load(&old).await.expect("load").is_none());
            first.save().await.expect("back for the next round");
        }
    }

    #[tokio::test]
    async fn flash_is_read_once() {
        let session = session();
        flash(&session, Flash::success("a")).await.expect("flash");
        flash(&session, Flash::error("b")).await.expect("flash");
        let messages = take_flash(&session).await.expect("take");
        assert_eq!(messages, [Flash::success("a"), Flash::error("b")]);
        assert!(take_flash(&session).await.expect("take").is_empty());
        assert_eq!(Flash::info("i").level, FlashLevel::Info);
        assert_eq!(Flash::warning("w").level, FlashLevel::Warning);
        assert_eq!(
            serde_json::to_value(Flash::warning("w")).expect("json"),
            serde_json::json!({ "level": "warning", "message": "w" })
        );
    }

    #[tokio::test]
    async fn errors_and_old_input_round_trip_once() {
        let session = session();
        let mut errors = ValidationErrors::new();
        errors.add("title", "is required").add("title", "is short");
        flash_errors(&session, &errors, Some("create"))
            .await
            .expect("flash");
        let taken = take_errors(&session).await.expect("take").expect("present");
        assert_eq!(taken.bag.as_deref(), Some("create"));
        assert_eq!(taken.errors, errors);
        assert!(take_errors(&session).await.expect("take").is_none());

        let mut input = Map::new();
        input.insert("title".into(), "Hello".into());
        input.insert("Password".into(), "hunter2".into());
        input.insert("_token".into(), "t".into());
        input.insert("api_secret".into(), "s".into());
        input.insert(
            "profile".into(),
            serde_json::json!({
                "name": "Ada",
                "new-password": "x",
                "billing": { "card_number": "4111", "city": "Paris" },
                "keys": [{ "apiKey": "k", "label": "l" }, "plain"],
                "bio": "b".repeat(MAX_OLD_INPUT_VALUE_BYTES + 1)
            }),
        );
        input.insert("count".into(), 3.into());
        flash_old_input(&session, input).await.expect("flash");
        let old = take_old_input(&session).await.expect("take");
        assert_eq!(
            Value::Object(old),
            serde_json::json!({
                "title": "Hello",
                "count": 3,
                "profile": {
                    "name": "Ada",
                    "billing": { "city": "Paris" },
                    "keys": [{ "label": "l" }, "plain"]
                }
            })
        );
        assert!(take_old_input(&session).await.expect("take").is_empty());

        let many: Map<String, Value> = (0..MAX_OLD_INPUT_FIELDS + 50)
            .map(|index| (format!("f{index:03}"), Value::from(index)))
            .collect();
        flash_old_input(&session, many).await.expect("flash");
        assert_eq!(
            take_old_input(&session).await.expect("take").len(),
            MAX_OLD_INPUT_FIELDS
        );
    }

    #[tokio::test]
    async fn intended_accepts_only_local_paths() {
        let session = session();
        set_intended(&session, "//evil.example/")
            .await
            .expect("ignored");
        assert_eq!(take_intended(&session).await.expect("take"), None);
        set_intended(&session, "/admin?x=1").await.expect("set");
        assert_eq!(
            take_intended(&session).await.expect("take").as_deref(),
            Some("/admin?x=1")
        );
        // A value planted directly in the store is still re-validated.
        insert(&session, INTENDED, "https://evil.example")
            .await
            .expect("plant");
        assert_eq!(take_intended(&session).await.expect("take"), None);
    }

    #[test]
    fn config_defaults() {
        let base = BaseUrl::parse("https://x.example").expect("valid");
        let config = SessionConfig::new(base);
        assert_eq!(config.inactivity, SessionConfig::DEFAULT_INACTIVITY);
        let _layer = layer(MemoryStore::default(), &config);
    }
}
