//! Sessions: a thin, secure-by-default setup over `tower-sessions`, plus typed helpers for
//! the session keys this crate owns (signed-in user, flash messages, flashed validation
//! errors and old input, the intended URL and the CSRF token).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::{Error, Result, Text, ValidationErrors};
use corlith_db::schema::{Column, Type};
use corlith_db::sea_query::{self, Expr, ExprTrait, Query, TableRef};
use corlith_db::sqlx::types::chrono;
use corlith_db::{AddedColumn, Backend, Db, SqlxPool};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
pub use tower_sessions::Session;
use tower_sessions::cookie::time;
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store::{self, ExpiredDeletion};
use tower_sessions::{Expiry, SessionManagerLayer, SessionStore};
use tower_sessions_sqlx_store::{MySqlStore, PostgresStore, SqliteStore};
use uuid::Uuid;

use crate::error::HttpError;
use crate::headers::SESSION_COOKIE;
use crate::url::{BaseUrl, local_path};

const USER_ID: &str = "corlith.user_id";
/// When the person signed in, for the list of their sessions.
const SIGNED_IN_AT: &str = "corlith.signed_in_at";
const FLASH: &str = "corlith.flash";
const ERRORS: &str = "corlith.errors";
const OLD_INPUT: &str = "corlith.old_input";
const INTENDED: &str = "corlith.intended";
/// Until when, in seconds, the session is kept for [`INTENDED`]'s sake ([`keep_intended`]).
const INTENDED_UNTIL: &str = "corlith.intended_until";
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

/// How long an answer to a request that names a session replaced by another one leaves the
/// browser's cookies alone ([`change_id`]): longer than an answer is under way, and short, since a
/// browser that never got the new session's cookies cannot start another one before it is over.
pub const REPLACED_FOR: Duration = Duration::from_secs(10);

/// How long the store remembers that somebody ended a session ([`end_stored`]): longer than any
/// work goes on that the session began.
pub const ENDED_FOR: Duration = Duration::from_secs(24 * 60 * 60);

tokio::task_local! {
    /// Whether the last write of the running request found no session to write to.
    static GONE: Cell<bool>;
    /// Whether the running request names a session that was replaced a moment ago.
    static REPLACED: Cell<bool>;
    /// Set around a delete that gives the session another id: the store is to remember it.
    static REPLACING: ();
}

/// Said by a store after each write: whether the session's row is there (`create`, `save`) or was
/// (`delete`). `SessionStore` has no way to answer that, and an error would turn a page that was
/// made correctly into a failure.
fn note(there: bool) {
    // Outside `watch` (a command, a test of a store) nobody asks.
    let _ = GONE.try_with(|gone| gone.set(!there));
}

/// Run `work`; whether its last write to the session store found the session gone: ended by
/// another request since this one read it.
async fn watch<T>(work: impl Future<Output = T>) -> (T, bool) {
    GONE.scope(Cell::new(false), async {
        let done = work.await;
        (done, GONE.with(Cell::get))
    })
    .await
}

/// Run `request`; whether its answer is to leave the browser's session cookies as they are, since
/// another request's answer decides what the browser holds: the session was ended while this one
/// ran ([`watch`]), or replaced a moment before it came (sixty-third review BD3).
pub(crate) async fn overtaken<T>(request: impl Future<Output = T>) -> (T, bool) {
    let ((done, gone), replaced) = REPLACED
        .scope(Cell::new(false), async {
            let watched = watch(request).await;
            (watched, REPLACED.with(Cell::get))
        })
        .await;
    (done, gone || replaced)
}

/// Whether the running request names a session replaced a moment ago; nobody asks outside one.
fn note_replaced(replaced: bool) {
    let _ = REPLACED.try_with(|cell| cell.set(replaced));
}

/// Whether the session being deleted is to be remembered as replaced.
fn is_replacing() -> bool {
    REPLACING.try_with(|()| ()).is_ok()
}

/// What a store remembers of the replaced session stored under `key`: that there was one. It is a
/// record of its own, under another key and with nothing in it, so the session itself is gone for
/// whoever still loads or saves it; it neither says what came instead nor can be used as a session.
fn replaced(key: &Id) -> Record {
    Record {
        id: digest(b"corlith-replaced-session:", key),
        data: HashMap::new(),
        expiry_date: time::OffsetDateTime::now_utc() + REPLACED_FOR,
    }
}

/// What the store remembers of the session stored under `key` when somebody ended it: a record like
/// [`replaced`]'s. One its own browser signed out of leaves nothing behind.
fn ended(key: &Id) -> Record {
    Record {
        id: digest(b"corlith-ended-session:", key),
        data: HashMap::new(),
        expiry_date: time::OffsetDateTime::now_utc() + ENDED_FOR,
    }
}

/// Sessions in this process's memory, for tests and the testing builder: gone when it stops.
/// Like [`DbSessionStore`], `save` never brings back a session that was deleted, and one that was
/// replaced is remembered for [`REPLACED_FOR`].
#[derive(Debug, Clone, Default)]
pub struct MemoryStore(Arc<Mutex<HashMap<Id, Record>>>);

#[async_trait]
impl SessionStore for MemoryStore {
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        let mut records = self.0.lock().await;
        while records.contains_key(&record.id) {
            record.id = Id::default();
        }
        records.insert(record.id, record.clone());
        note(true);
        Ok(())
    }

    async fn save(&self, record: &Record) -> session_store::Result<()> {
        let mut records = self.0.lock().await;
        let stored = records.get_mut(&record.id);
        note(stored.is_some());
        if let Some(stored) = stored {
            *stored = record.clone();
        }
        Ok(())
    }

    async fn load(&self, id: &Id) -> session_store::Result<Option<Record>> {
        let records = self.0.lock().await;
        let live = |record: &&Record| record.expiry_date > time::OffsetDateTime::now_utc();
        let found = records.get(id).filter(live).cloned();
        if found.is_none() {
            note_replaced(records.get(&replaced(id).id).filter(live).is_some());
        }
        Ok(found)
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        let mut records = self.0.lock().await;
        if is_replacing() {
            let replaced = replaced(id);
            records.insert(replaced.id, replaced);
        }
        note(records.remove(id).is_some());
        Ok(())
    }
}

/// The session layer: cookie `corlith_session`, `HttpOnly`, `SameSite=Lax`, `Secure` on
/// https, expiring after [`SessionConfig::inactivity`]. Use a store of this module
/// ([`DbSessionStore`], [`MemoryStore`]): one whose `save` writes a deleted session anew undoes a
/// sign-out.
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

/// A session store in the application's database, whichever backend it is, in the table of the
/// `tower-sessions-sqlx-store` store for that backend: `tower_sessions.session` on Postgres (a
/// schema of its own), [`SESSION_TABLE`] elsewhere. Build it with [`store_for`].
///
/// Every statement goes through [`Db`], none through the libraries' stores and the raw pool: a
/// session is read for almost every request, so it is what a visitor who goes away cuts off
/// most, and on MySQL and MariaDB only [`Db`] knows of a statement that was cut off
/// (sixty-first review BB1).
#[derive(Clone)]
pub struct DbSessionStore(Db);

impl std::fmt::Debug for DbSessionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} session store", self.0.dialect())
    }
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
    let pool = db.sqlx_pool().ok_or_else(|| {
        Error::internal("sessions need the database pool, not a transaction's handle")
    })?;
    if owner.is_none() {
        create_table(pool).await?;
        let column = match db.backend() {
            Backend::Postgres => OWNER_COLUMN,
            Backend::MySql | Backend::MariaDb | Backend::Sqlite => OWNER_COLUMN_ELSEWHERE,
        };
        db.ensure_column(&column).await?;
    }
    Ok(DbSessionStore(db.clone()))
}

/// Our own column of the session table: whose session it is ([`owner_of`]), so that an account's
/// are found without reading everybody's.
const OWNER: &str = "user_id";
const OWNER_COLUMN: AddedColumn = AddedColumn {
    schema: Some("tower_sessions"),
    table: "session",
    ..OWNER_COLUMN_ELSEWHERE
};
const OWNER_COLUMN_ELSEWHERE: AddedColumn = AddedColumn {
    schema: None,
    table: SESSION_TABLE,
    column: Column::new(OWNER, Type::Text { max: Some(36) }).nullable(),
    index: "session_user_id_idx",
    then: &["id"],
};

/// What [`OWNER`] holds for `record`: the account signed in on it, or nothing between the quotes
/// where nobody is. `NULL` is only in a row an earlier version of Corlith wrote.
fn owner_of(record: &Record) -> String {
    record
        .data
        .get(USER_ID)
        .and_then(Value::as_str)
        .and_then(|user| Uuid::try_parse(user).ok())
        .map(|user| user.to_string())
        .unwrap_or_default()
}

/// Create the session table if it is missing, as the libraries' stores define it.
async fn create_table(pool: SqlxPool<'_>) -> Result<()> {
    let schema = |error: String| Error::storage(format!("session schema: {error}"));
    let migrated =
        |error: corlith_db::sqlx::Error| Error::storage(format!("session schema: {error}"));
    match pool {
        SqlxPool::Postgres(pool) => PostgresStore::new(pool.clone()).migrate().await,
        SqlxPool::MySql(pool) => {
            let database = pool
                .connect_options()
                .get_database()
                .map(str::to_owned)
                .ok_or_else(|| {
                    Error::config("the MySQL database URL must name a database for sessions")
                })?;
            MySqlStore::new(pool.clone())
                .with_schema_name(database)
                .map_err(schema)?
                .with_table_name(SESSION_TABLE)
                .map_err(schema)?
                .migrate()
                .await
        }
        SqlxPool::Sqlite(pool) => {
            SqliteStore::new(pool.clone())
                .with_table_name(SESSION_TABLE)
                .map_err(schema)?
                .migrate()
                .await
        }
    }
    .map_err(migrated)
}

/// End every session kept in `db`, the pool of whoever owns the schema: nobody stays signed in.
pub async fn end_all(db: &Db) -> Result<()> {
    store_for(db).await?;
    let all = Query::delete().from_table(table(db)).to_owned();
    db.execute(&all).await.map(drop)
}

/// The key a session is stored under: a SHA-256 digest of its id (truncated to the id's
/// 128 bits), so the session table never holds a usable cookie value. A reader of the
/// database (a backup, a leaked file, a co-tenant of the host) cannot hijack sessions from
/// it (third review T11); the session id itself is 128 random bits, so the digest needs no
/// salt to resist guessing.
pub fn stored_id(id: &Id) -> Id {
    digest(b"corlith-session-id:", id)
}

/// The key `session` is stored under ([`stored_id`]): it names the session and cannot be used as
/// one. For work that goes on after the request and is to end with the session ([`was_ended`]).
pub fn stored_key(session: &Session) -> Option<String> {
    session.id().map(|id| stored_id(&id).to_string())
}

/// SHA-256 of `purpose` and `id`, truncated to an id's 128 bits.
fn digest(purpose: &[u8], id: &Id) -> Id {
    use sha2::{Digest, Sha256};
    let digest = Sha256::new()
        .chain_update(purpose)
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

/// Where the store of `db` keeps its rows.
fn table(db: &Db) -> TableRef {
    match db.backend() {
        Backend::Postgres => ("tower_sessions", "session").into(),
        Backend::MySql | Backend::MariaDb | Backend::Sqlite => SESSION_TABLE.into(),
    }
}

/// `at` as a bind value (on SQLite it becomes text in the order of time, as the store's own is).
fn expiry_value(at: time::OffsetDateTime) -> session_store::Result<sea_query::Value> {
    chrono::DateTime::from_timestamp(at.unix_timestamp(), at.nanosecond())
        .map(sea_query::Value::from)
        .ok_or_else(|| session_store::Error::Encode("the session's end is out of range".to_owned()))
}

/// `record` as the column `data` holds it.
fn encoded(record: &Record) -> session_store::Result<Vec<u8>> {
    rmp_serde::to_vec(record).map_err(|error| session_store::Error::Encode(error.to_string()))
}

fn backend_error(error: Error) -> session_store::Error {
    session_store::Error::Backend(error.to_string())
}

impl DbSessionStore {
    /// Write the row `stored`, unless there is one under its key: whether it was written.
    async fn insert(&self, stored: &Record) -> session_store::Result<bool> {
        let Self(db) = self;
        let statement = Query::insert()
            .into_table(table(db))
            .columns(["id", "data", "expiry_date", OWNER])
            .values([
                stored.id.to_string().into(),
                encoded(stored)?.into(),
                expiry_value(stored.expiry_date)?.into(),
                owner_of(stored).into(),
            ])
            .map_err(|error| session_store::Error::Backend(error.to_string()))?
            .to_owned();
        match db.execute(&statement).await {
            Ok(_) => Ok(true),
            // The key, the table's only constraint, is taken.
            Err(Error::Conflict(_)) => Ok(false),
            Err(error) => Err(backend_error(error)),
        }
    }

    /// What is stored under `key` and has not ended.
    async fn load_stored(&self, key: &Id) -> session_store::Result<Option<Record>> {
        let Self(db) = self;
        let statement = Query::select()
            .column("data")
            .from(table(db))
            .and_where(Expr::col("id").eq(key.to_string()))
            .and_where(Expr::col("expiry_date").gt(expiry_value(time::OffsetDateTime::now_utc())?))
            .to_owned();
        let row: Option<(Vec<u8>,)> = db.fetch_optional(&statement).await.map_err(backend_error)?;
        row.map(|(data,)| {
            rmp_serde::from_slice(&data)
                .map_err(|error| session_store::Error::Decode(error.to_string()))
        })
        .transpose()
    }

    /// Delete the row under `key`; whether there was one.
    async fn delete_stored(&self, key: &Id) -> session_store::Result<bool> {
        let Self(db) = self;
        let statement = Query::delete()
            .from_table(table(db))
            .and_where(Expr::col("id").eq(key.to_string()))
            .to_owned();
        let deleted = db.execute(&statement).await.map_err(backend_error)?;
        Ok(deleted > 0)
    }
}

/// `save` only ever changes a row that exists: a session ended while a request that had read it
/// was still running stays ended (forty-eighth review AO1). The libraries' own stores would write
/// the row anew.
#[async_trait]
impl SessionStore for DbSessionStore {
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        // Another session may have this id.
        while !self.insert(&at_rest(record)).await? {
            record.id = Id::default();
        }
        note(true);
        Ok(())
    }

    async fn save(&self, record: &Record) -> session_store::Result<()> {
        let stored = at_rest(record);
        let Self(db) = self;
        let statement = Query::update()
            .table(table(db))
            .value("data", encoded(&stored)?)
            .value("expiry_date", expiry_value(stored.expiry_date)?)
            .value(OWNER, owner_of(&stored))
            .and_where(Expr::col("id").eq(stored.id.to_string()))
            .to_owned();
        // The rows found, also on MySQL and MariaDB when nothing in them changes: sqlx connects
        // with `CLIENT_FOUND_ROWS`.
        let found = db.execute(&statement).await.map_err(backend_error)?;
        note(found > 0);
        Ok(())
    }

    async fn load(&self, id: &Id) -> session_store::Result<Option<Record>> {
        let key = stored_id(id);
        if let Some(stored) = self.load_stored(&key).await? {
            return Ok(Some(Record { id: *id, ..stored }));
        }
        note_replaced(self.load_stored(&replaced(&key).id).await?.is_some());
        Ok(None)
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        let key = stored_id(id);
        if is_replacing() {
            // First, so that there is no moment at which the session is neither there nor
            // remembered. One there already is another sign-in's, made at the same time.
            self.insert(&replaced(&key)).await?;
        }
        let was_there = self.delete_stored(&key).await?;
        note(was_there);
        Ok(())
    }
}

#[async_trait]
impl ExpiredDeletion for DbSessionStore {
    async fn delete_expired(&self) -> session_store::Result<()> {
        let Self(db) = self;
        let statement = Query::delete()
            .from_table(table(db))
            .and_where(Expr::col("expiry_date").lt(expiry_value(time::OffsetDateTime::now_utc())?))
            .to_owned();
        db.execute(&statement).await.map_err(backend_error)?;
        Ok(())
    }
}

/// A session of an account, as its row says.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredSession {
    /// The key its row is stored under ([`stored_id`]): it names the session and cannot be used
    /// as one.
    pub key: String,
    pub expires_at: chrono::DateTime<chrono::Utc>,
    /// When its person signed in; `None` for one from before that was kept.
    pub signed_in_at: Option<chrono::DateTime<chrono::Utc>>,
    /// What it holds under the key asked for.
    pub marked: Option<Value>,
}

/// How many session rows are read at once.
const SESSION_BATCH: u64 = 500;

/// The stored sessions with `user` signed in that have not run out, each with what it holds under
/// `marker`. They are found by the index of [`OWNER`]; rows an earlier version of Corlith wrote do
/// not say there whose they are (until their next request), so those are read one after another as
/// well. `most` rows are read at most (sixty-eighth review BI8), and whether that was all of them
/// is answered too.
pub async fn stored_sessions(
    db: &Db,
    user: Uuid,
    marker: &str,
    most: u64,
) -> Result<(Vec<StoredSession>, bool)> {
    let now = expiry_value(time::OffsetDateTime::now_utc())
        .map_err(|error| Error::internal(error.to_string()))?;
    let mut found = Vec::new();
    let mut left = most;
    for of in [
        Expr::col(OWNER).eq(user.to_string()),
        Expr::col(OWNER).is_null(),
    ] {
        let mut after: Option<String> = None;
        loop {
            // One more than may be read says whether there are more.
            let batch = Ord::min(left.saturating_add(1), SESSION_BATCH);
            let mut select = Query::select();
            select
                .columns(["id", "data"])
                .from(table(db))
                .and_where(of.clone())
                .and_where(Expr::col("expiry_date").gt(now.clone()))
                .order_by("id", sea_query::Order::Asc)
                .limit(batch);
            if let Some(after) = &after {
                select.and_where(Expr::col("id").gt(after.as_str()));
            }
            let rows: Vec<(String, Vec<u8>)> = db.fetch_all(&select).await?;
            let more = u64::try_from(rows.len()).unwrap_or(u64::MAX) >= batch;
            after = rows.last().map(|(key, _)| key.clone());
            for (key, data) in rows {
                if left == 0 {
                    return Ok((found, false));
                }
                left -= 1;
                if let Some(record) = of_user(&data, user) {
                    found.push(stored_session(key, &record, marker));
                }
            }
            if !more {
                break;
            }
        }
    }
    Ok((found, true))
}

fn stored_session(key: String, record: &Record, marker: &str) -> StoredSession {
    let at = |seconds| chrono::DateTime::from_timestamp(seconds, 0);
    StoredSession {
        key,
        expires_at: at(record.expiry_date.unix_timestamp()).unwrap_or_default(),
        signed_in_at: record
            .data
            .get(SIGNED_IN_AT)
            .and_then(Value::as_i64)
            .and_then(at),
        marked: record.data.get(marker).cloned(),
    }
}

/// The session in `data`, if `user` is signed in on it. A row that cannot be read is nobody's.
fn of_user(data: &[u8], user: Uuid) -> Option<Record> {
    let record: Record = rmp_serde::from_slice(data).ok()?;
    let signed_in = record.data.get(USER_ID)?.as_str()?;
    (Uuid::try_parse(signed_in).ok()? == user).then_some(record)
}

/// End the session stored under `key`, if it is one of `user`'s: whether it was. A request that
/// read it before cannot bring it back ([`DbSessionStore`]'s `save`). That it was ended is
/// remembered ([`ENDED_FOR`]) with the deletion: `db` is to be a transaction.
pub async fn end_stored(db: &Db, user: Uuid, key: &str) -> Result<bool> {
    let row: Option<(Vec<u8>,)> = db
        .fetch_optional(
            &Query::select()
                .column("data")
                .from(table(db))
                .and_where(Expr::col("id").eq(key))
                .to_owned(),
        )
        .await?;
    if row.and_then(|(data,)| of_user(&data, user)).is_none() {
        return Ok(false);
    }
    let deleted = db
        .execute(
            &Query::delete()
                .from_table(table(db))
                .and_where(Expr::col("id").eq(key))
                .to_owned(),
        )
        .await?;
    if deleted == 0 {
        return Ok(false);
    }
    DbSessionStore(db.clone())
        .insert(&ended(&parse_key(key)?))
        .await
        .map_err(|error| Error::storage(format!("session: {error}")))?;
    Ok(true)
}

fn parse_key(key: &str) -> Result<Id> {
    key.parse()
        .map_err(|_| Error::internal("that is no session's key"))
}

/// Whether somebody ended the session stored under `key` ([`end_stored`]). Not so for one that its
/// own browser signed out of or signed in anew from, nor for one that ran out: nobody took those
/// away.
pub async fn was_ended(db: &Db, key: &str) -> Result<bool> {
    DbSessionStore(db.clone())
        .load_stored(&ended(&parse_key(key)?).id)
        .await
        .map(|found| found.is_some())
        .map_err(|error| Error::storage(format!("session: {error}")))
}

/// Those of the sessions stored under `keys` that somebody ended ([`was_ended`]), asked for in one
/// statement; in none without keys.
pub async fn ended_among(db: &Db, keys: &[&str]) -> Result<BTreeSet<String>> {
    let mut asked = BTreeMap::new();
    for key in keys {
        asked.insert(ended(&parse_key(key)?).id.to_string(), *key);
    }
    if asked.is_empty() {
        return Ok(BTreeSet::new());
    }
    let now = expiry_value(time::OffsetDateTime::now_utc())
        .map_err(|error| Error::storage(format!("session: {error}")))?;
    let found: Vec<(String,)> = db
        .fetch_all(
            &Query::select()
                .column("id")
                .from(table(db))
                .and_where(Expr::col("id").is_in(asked.keys().map(String::as_str)))
                .and_where(Expr::col("expiry_date").gt(now))
                .to_owned(),
        )
        .await?;
    Ok(found
        .iter()
        .filter_map(|(id,)| asked.get(id))
        .map(|key| (*key).to_owned())
        .collect())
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

/// Delete the stored session, leaving what this request holds of it as it is: the first step of
/// every change of the id. `false` when another request had ended it since this one read it. When
/// this delete fails nothing has changed: the session, its id and its cookie are still good, and
/// the request can be made again (forty-eighth review AO2). A failure after it (storing the session
/// under its new id) is an error too, but the old session is gone by then.
pub async fn end(session: &Session) -> Result<bool> {
    // Read first: an id that names nothing is then known to be none, and what a sign-in carries
    // over is in hand.
    current_user_id(session).await?;
    if session.id().is_none() {
        return Ok(true);
    }
    let (deleted, gone) = watch(session.delete()).await;
    deleted.map_err(session_error)?;
    Ok(!gone)
}

/// Give the session a new id, under which the answer stores what it holds; the old one names
/// nothing afterwards. For a moment ([`REPLACED_FOR`]) the store remembers that it was replaced: a
/// request of the browser that left before the new cookie came still names it, and its answer must
/// not put a new, empty session in the place of this one (sixty-third review BD3). The CSRF token
/// goes with the id (fifteenth review F18): whoever knew the one or the other from before the
/// change knows nothing of the session after it. The new token reaches the client on this
/// response.
pub async fn change_id(session: &Session) -> Result<()> {
    end_replaced(session).await?;
    // Whatever this request named, what it gives the browser is this session.
    note_replaced(false);
    new_id(session).await?;
    crate::csrf::rotate(session).await.map(drop)
}

/// Begin again, with nobody signed in and nothing kept, for somebody else's sign-in in the same
/// browser: what [`logout`] leaves, under a new id, but the old session is remembered as replaced
/// ([`change_id`]), since a sign-in follows and not a sign-out (sixty-ninth review BJ9).
pub async fn start_over(session: &Session) -> Result<()> {
    end_replaced(session).await?;
    note_replaced(false);
    session.clear().await;
    new_id(session).await?;
    clear_history(session).await
}

/// [`end`] for a session that another one follows in the same browser: remembered as replaced.
pub async fn end_replaced(session: &Session) -> Result<bool> {
    REPLACING.scope((), end(session)).await
}

/// The second step, once [`end`] has deleted the stored session.
async fn new_id(session: &Session) -> Result<()> {
    // Deletes once more, now nothing: this request ended the session itself, so that is no sign
    // of another one, and an answer that keeps no session removes the cookies (fiftieth review
    // AQ7). Storing the session under the new id follows.
    let (cycled, _) = watch(session.cycle_id()).await;
    cycled.map_err(session_error)
}

/// Sign `user` in, under a new session id (preventing session fixation) and with a new CSRF
/// token ([`change_id`]).
pub async fn login(session: &Session, user: Uuid) -> Result<()> {
    change_id(session).await?;
    insert(session, USER_ID, user).await?;
    insert(session, SIGNED_IN_AT, chrono::Utc::now().timestamp()).await?;
    clear_history(session).await
}

/// When the person signed in on `session`; `None` for one from before that was kept.
pub async fn signed_in_at(session: &Session) -> Result<Option<chrono::DateTime<chrono::Utc>>> {
    let at: Option<i64> = get(session, SIGNED_IN_AT).await?;
    Ok(at.and_then(|at| chrono::DateTime::from_timestamp(at, 0)))
}

/// Sign out: everything the session held is destroyed, and its id with it. What is left is one
/// with nobody in it, under a new id (the old one names nothing, whatever requests that read it
/// before still do), given a new CSRF token on the same response; its first page clears the
/// browser's history state ([`clear_history`]). When that page is this request's own answer and
/// keeps nothing else, no session is stored and the answer removes both cookies.
///
/// `false` when another request ended the session first: this one goes on with nobody signed in
/// and sets no cookie, since the browser may hold a newer session by now ([`sign_out`] is for a
/// person who asked to be signed out).
pub async fn logout(session: &Session) -> Result<bool> {
    let ended = end(session).await?;
    session.clear().await;
    if ended {
        new_id(session).await?;
        clear_history(session).await?;
    }
    Ok(ended)
}

/// [`logout`] because the person asked for it. When another request ended the session first — a
/// sign-in from the same browser, say, which that browser then holds — signing out of this one
/// would leave them signed in without a word (fiftieth review AQ6). So it is refused as it would
/// have been a moment later, when the session was no longer found: [`HttpError::Csrf`], which the
/// site's client answers by sending the request once more with the cookies it has by then.
pub async fn sign_out(session: &Session) -> std::result::Result<(), HttpError> {
    if logout(session).await? {
        Ok(())
    } else {
        Err(HttpError::Csrf)
    }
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

/// Keep the session for `time` from now, for a visitor who is to come back before they sign in,
/// by a link in a mail say, if it knows where they were going: longer than
/// [`SessionConfig::inactivity`]. It ends sooner for whoever signs in, as every session does.
///
/// This is where the page belongs, and not in the mail: anybody can have a mail sent to another
/// person's address, and that person must not be led to a page the sender chose (eighty-fourth
/// review BY4).
pub async fn keep_intended(session: &Session, time: Duration) -> Result<()> {
    if get::<String>(session, INTENDED).await?.is_none() {
        return Ok(());
    }
    let time = i64::try_from(time.as_secs()).unwrap_or(i64::MAX);
    let until = chrono::Utc::now().timestamp().saturating_add(time);
    insert(session, INTENDED_UNTIL, until).await
}

/// Give a session about to be saved the time [`keep_intended`] asked for, while nobody is signed
/// in on it. Said at every save, since each one gives the session its usual time anew.
pub(crate) async fn lengthen(session: &Session) -> Result<()> {
    let Some(until) = get::<i64>(session, INTENDED_UNTIL).await? else {
        return Ok(());
    };
    if current_user_id(session).await?.is_some() {
        return Ok(());
    }
    if let Ok(until) = time::OffsetDateTime::from_unix_timestamp(until)
        && until > session.expiry_date()
    {
        session.set_expiry(Some(Expiry::AtDateTime(until)));
    }
    Ok(())
}

/// Read and clear the intended path, re-validated so a tampered store cannot produce an
/// open redirect.
pub async fn take_intended(session: &Session) -> Result<Option<String>> {
    if get::<i64>(session, INTENDED_UNTIL).await?.is_some() {
        take::<i64>(session, INTENDED_UNTIL).await?;
    }
    let stored: Option<String> = take(session, INTENDED).await?;
    Ok(stored.filter(|path| local_path(path).is_some()))
}

#[cfg(test)]
mod tests {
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
        // The request that signs out: once with the session read before, once without.
        for read in [true, false] {
            let first = Session::new(None, store.clone(), None);
            login(&first, Uuid::now_v7()).await.expect("login");
            first.save().await.expect("save");
            let old = first.id().expect("an id");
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
        }
    }

    /// What every store of this module owes the rest: a session deleted stays deleted, whatever
    /// is saved afterwards, and each write says whether the session was there (forty-eighth
    /// review AO1, AO6).
    async fn a_deleted_session_stays_deleted<S: SessionStore + Clone>(store: S) {
        let hour = time::Duration::HOUR;
        let mut record = Record {
            id: Id::default(),
            data: HashMap::from([("n".to_owned(), Value::from(1))]),
            expiry_date: time::OffsetDateTime::now_utc() + hour,
        };
        let (created, gone) = watch(store.create(&mut record)).await;
        created.expect("creates");
        assert!(!gone, "created");
        // Saving what is stored already changes nothing, and the session is still there.
        for _ in 0..2 {
            let (saved, gone) = watch(store.save(&record)).await;
            saved.expect("saves");
            assert!(!gone, "saved unchanged");
        }
        // A save changes what is held and when it ends.
        record.data.insert("n".to_owned(), Value::from(2));
        let load = || async { store.load(&record.id).await.expect("loads") };
        store.save(&record).await.expect("saves");
        assert_eq!(load().await.map(|r| r.data), Some(record.data.clone()));
        let mut past = record.clone();
        past.expiry_date -= hour * 2;
        store.save(&past).await.expect("saves");
        assert!(load().await.is_none(), "past its end");
        store.save(&record).await.expect("saves");
        assert!(load().await.is_some(), "renewed");

        let (deleted, gone) = watch(store.delete(&record.id)).await;
        deleted.expect("deletes");
        assert!(!gone, "it was there");
        assert!(load().await.is_none());
        let (saved, gone) = watch(store.save(&record)).await;
        saved.expect("a late save is no failure");
        assert!(gone, "nothing to save to");
        assert!(load().await.is_none(), "a late save brought it back");
        assert!(watch(store.delete(&record.id)).await.1, "already deleted");

        // Signing out, with the session read before and without.
        for read in [true, false] {
            let first = Session::new(None, Arc::new(store.clone()), None);
            login(&first, Uuid::now_v7()).await.expect("login");
            first.save().await.expect("save");
            let old = first.id().expect("an id");
            let session = Session::new(Some(old), Arc::new(store.clone()), None);
            if read {
                current_user_id(&session).await.expect("read");
            }
            logout(&session).await.expect("logout");
            session.save().await.expect("save");
            assert_ne!(session.id(), Some(old), "read before: {read}");
            assert!(store.load(&old).await.expect("load").is_none());
            first.save().await.expect("late");
            assert!(store.load(&old).await.expect("load").is_none());
        }
    }

    #[tokio::test]
    async fn a_session_deleted_from_memory_stays_deleted() {
        a_deleted_session_stays_deleted(MemoryStore::default()).await;
    }

    #[corlith_db::test]
    async fn a_session_deleted_from_the_database_stays_deleted(db: Db) {
        let store = store_for(&db).await.expect("store");
        a_deleted_session_stays_deleted(store.clone()).await;
        // The sweep reads the end a save wrote.
        let mut record = Record {
            id: Id::default(),
            data: HashMap::new(),
            expiry_date: time::OffsetDateTime::now_utc() - time::Duration::HOUR,
        };
        store.create(&mut record).await.expect("creates");
        record.expiry_date += time::Duration::HOUR * 2;
        store.save(&record).await.expect("saves");
        store.delete_expired().await.expect("sweeps");
        assert!(store.load(&record.id).await.expect("loads").is_some());
        record.expiry_date -= time::Duration::HOUR * 2;
        store.save(&record).await.expect("saves");
        store.delete_expired().await.expect("sweeps");
        assert!(watch(store.save(&record)).await.1, "swept");
    }

    /// Sixty-third review BD3: a session replaced by a sign-in is gone, and for a moment the store
    /// says of it that it was replaced. `ends` ends that moment.
    async fn a_replaced_session_is_remembered<S, F>(store: S, ends: impl Fn(Id) -> F)
    where
        S: SessionStore + Clone,
        F: Future<Output = ()>,
    {
        let named = |id: Id| Session::new(Some(id), Arc::new(store.clone()), None);
        let read = |id: Id| {
            let session = named(id);
            async move { overtaken(current_user_id(&session)).await }
        };
        let first = Session::new(None, Arc::new(store.clone()), None);
        flash(&first, Flash::success("kept")).await.expect("flash");
        first.save().await.expect("save");
        let old = first.id().expect("an id");
        assert!(!read(old).await.1, "it is there");
        let signed_in = named(old);
        let (done, left_alone) = overtaken(async {
            login(&signed_in, Uuid::now_v7()).await?;
            signed_in.save().await.map_err(session_error)
        })
        .await;
        done.expect("signs in");
        assert!(!left_alone, "a sign-in gives its own session");
        let new = signed_in.id().expect("an id");

        let (user, left_alone) = read(old).await;
        assert_eq!(user.expect("reads"), None, "it names nobody");
        assert!(left_alone, "replaced a moment ago");
        assert!(store.load(&old).await.expect("loads").is_none());
        // Whoever had read it before cannot bring it back.
        assert!(watch(first.save()).await.1, "nothing to save to");
        assert!(read(old).await.1, "still remembered");
        assert!(!read(new).await.1, "the new one is there");
        assert!(!read(Id::default()).await.1, "one that never was");

        // Signing in with it once more, where no token is asked for, is a sign-in all the same.
        let again = named(old);
        let (done, left_alone) = overtaken(login(&again, Uuid::now_v7())).await;
        done.expect("signs in");
        assert!(!left_alone, "its answer sets its cookies");

        ends(old).await;
        assert!(!read(old).await.1, "dead like any other");

        // Sixty-ninth review BJ9: somebody signed in who gives way to another account's sign-in.
        let first = Session::new(None, Arc::new(store.clone()), None);
        login(&first, Uuid::now_v7()).await.expect("signs in");
        first.save().await.expect("save");
        let old = first.id().expect("an id");
        let next = named(old);
        let (done, left_alone) = overtaken(async {
            start_over(&next).await?;
            insert(&next, "pending", 1).await?;
            next.save().await.map_err(session_error)
        })
        .await;
        done.expect("starts over");
        assert!(!left_alone, "its answer sets its cookies");
        assert_eq!(current_user_id(&next).await.expect("reads"), None);
        assert_ne!(next.id(), Some(old));
        assert!(store.load(&old).await.expect("loads").is_none());
        assert!(read(old).await.1, "replaced a moment ago");
        // One that is signed out of is not remembered: the browser is to drop it.
        logout(&signed_in).await.expect("logout");
        assert!(!read(new).await.1, "signed out");
    }

    #[tokio::test]
    async fn a_session_replaced_in_memory_is_remembered() {
        let store = MemoryStore::default();
        a_replaced_session_is_remembered(store.clone(), |old| {
            let store = store.clone();
            async move {
                let mut records = store.0.lock().await;
                let record = records.get_mut(&replaced(&old).id).expect("remembered");
                record.expiry_date -= time::Duration::HOUR;
            }
        })
        .await;
    }

    #[corlith_db::test]
    async fn a_session_replaced_in_the_database_is_remembered(db: Db) {
        let store = store_for(&db).await.expect("store");
        a_replaced_session_is_remembered(store.clone(), |old| {
            let store = store.clone();
            async move {
                let mut record = replaced(&stored_id(&old));
                assert!(record.data.is_empty());
                assert!(store.delete_stored(&record.id).await.expect("deletes"));
                record.expiry_date -= time::Duration::HOUR;
                assert!(store.insert(&record).await.expect("inserts"));
            }
        })
        .await;

        // Whenever the request that signs in is cut off, the session is there or remembered.
        for waits in 0.. {
            assert!(waits < 100, "it never ends");
            let mut record = Record {
                id: Id::default(),
                data: HashMap::new(),
                expiry_date: time::OffsetDateTime::now_utc() + time::Duration::HOUR,
            };
            store.create(&mut record).await.expect("creates");
            let ended = {
                let mut work = std::pin::pin!(REPLACING.scope((), store.delete(&record.id)));
                let mut waited = 0;
                std::future::poll_fn(|context| match work.as_mut().poll(context) {
                    std::task::Poll::Pending if waited < waits => {
                        waited += 1;
                        std::task::Poll::Pending
                    }
                    polled => std::task::Poll::Ready(polled.is_ready()),
                })
                .await
            };
            let (found, remembered) = overtaken(store.load(&record.id)).await;
            assert!(
                found.expect("loads").is_some() || remembered,
                "cut off at wait {waits}: neither"
            );
            if ended {
                break;
            }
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
        for planted in ["https://evil.example", "//evil.example", "/\\evil.example"] {
            insert(&session, INTENDED, planted).await.expect("plant");
            assert_eq!(take_intended(&session).await.expect("take"), None);
        }
    }

    #[tokio::test]
    async fn a_session_is_kept_longer_only_for_a_page_and_until_somebody_signs_in() {
        const DAY: Duration = Duration::from_secs(24 * 60 * 60);
        let left = |session: &Session| session.expiry_date() - time::OffsetDateTime::now_utc();
        let usual = time::Duration::hours(2);
        let new = || {
            let session = session();
            session.set_expiry(Some(Expiry::OnInactivity(usual)));
            session
        };
        // Nowhere to go: nothing to keep it for.
        let session = new();
        keep_intended(&session, DAY).await.expect("kept");
        lengthen(&session).await.expect("looked at");
        assert!(left(&session) <= usual);
        set_intended(&session, "/a").await.expect("set");
        keep_intended(&session, DAY).await.expect("kept");
        lengthen(&session).await.expect("lengthened");
        assert!(left(&session) > time::Duration::hours(23));
        // Never shorter than usual.
        let session = new();
        set_intended(&session, "/a").await.expect("set");
        keep_intended(&session, Duration::from_secs(60))
            .await
            .expect("kept");
        lengthen(&session).await.expect("looked at");
        assert!(left(&session) > time::Duration::hours(1));
        // A signed-in one has the usual time, and so has one that went on to its page.
        let session = new();
        set_intended(&session, "/a").await.expect("set");
        keep_intended(&session, DAY).await.expect("kept");
        login(&session, Uuid::now_v7()).await.expect("signed in");
        lengthen(&session).await.expect("looked at");
        assert!(left(&session) <= usual);
        assert_eq!(
            take_intended(&session).await.expect("take").as_deref(),
            Some("/a")
        );
        assert_eq!(
            get::<i64>(&session, INTENDED_UNTIL).await.expect("read"),
            None
        );
    }

    #[test]
    fn config_defaults() {
        let base = BaseUrl::parse("https://x.example").expect("valid");
        let config = SessionConfig::new(base);
        assert_eq!(config.inactivity, SessionConfig::DEFAULT_INACTIVITY);
        let _layer = layer(MemoryStore::default(), &config);
    }
}
