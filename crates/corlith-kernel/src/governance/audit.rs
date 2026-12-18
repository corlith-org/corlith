//! The audit log of authority changes: one record per change, written under the gate's
//! lock in the change's own transaction, never changed or deleted afterwards.
//!
//! * **Append-only in the database.** Triggers refuse `UPDATE` and `DELETE` of a record on
//!   every backend (and `TRUNCATE` on Postgres), as for the publisher ledger; SQLite
//!   connections run with `recursive_triggers`, so `INSERT OR REPLACE` cannot delete
//!   around them. Under the hardened runtime role (`corlith db harden`) the application
//!   cannot drop those triggers either (Postgres, MySQL/MariaDB).
//! * **A hash chain.** Every record carries its position (`seq`, 1, 2, …), the hash of
//!   the record before it and its own hash: SHA-256 over its canonical content and that
//!   previous hash. [`verify_audit_chain`] (`corlith audit verify`, and the audit page)
//!   recomputes the chain and reports the first record that was changed, a missing record
//!   or a record added outside the chain. Someone able to rewrite the table *and*
//!   recompute every later hash is caught only by comparing the chain's head with one
//!   noted outside the database: verification reports it for that purpose.
//! * **Where from.** A request-path record names the client address and a digest of the
//!   session ([`super::Origin`]).
//!
//! Records written before the chain existed (`seq` empty) are reported as such; one with
//! a later time than the first chained record is reported as added outside the chain.

use corlith_core::{Error, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Func, Order, Query};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Timestamp};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{Actor, ActorKind, GovernanceLock, Source, Target, truncate};
use crate::context::AppContext;

pub mod actions;

/// The audit log table (kernel schema).
pub const AUDIT_TABLE: &str = "authority_audit";

/// An audit action: its name, stored with each record, and who may read its records' targets
/// and summaries. Only the table in [`actions`] makes one, so nothing is recorded under an
/// action that is not classified there (twenty-seventh review T1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditAction {
    name: &'static str,
    readers: Readers,
}

impl AuditAction {
    /// The name stored with each record (`user.update`).
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Who may read its records' targets and summaries.
    pub const fn readers(&self) -> Readers {
        self.readers
    }
}

impl std::fmt::Display for AuditAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

/// Who may read the target and summary of an audit action's records (see [`actions`]). Every
/// reader of the log holds `audit.view`; who, when, where from and which action are shown to
/// all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readers {
    /// Every holder of `audit.view`.
    Auditors,
    /// Holders of `audit.view` who also hold one of these permissions: the records may carry
    /// what some visitors or accounts are kept from (addresses, menu link titles, private
    /// files' names), which these permissions already show their holders elsewhere.
    Holders(&'static [&'static str]),
    /// Holders of `audit.view` with full authority (an administrator role) only: the records
    /// carry what an operation's error said, which may be anything the operation touched
    /// (thirtieth review W6).
    Administrators,
}

impl Readers {
    /// Whether `principal` may read the records' targets and summaries.
    fn admit(self, principal: &corlith_auth::Principal) -> bool {
        match self {
            Self::Auditors => true,
            Self::Holders(permissions) => permissions
                .iter()
                .any(|permission| principal.can(permission)),
            Self::Administrators => principal.is_admin,
        }
    }
}

/// The `prev_hash` of the first record of the chain.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// One audit record.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuditEntry {
    pub id: Uuid,
    /// Its position in the hash chain (`None`: written before the chain existed).
    pub seq: Option<i64>,
    pub at: chrono::DateTime<chrono::Utc>,
    pub source: String,
    pub actor_kind: String,
    pub actor_id: Option<String>,
    pub actor_name: String,
    pub action: String,
    pub target_kind: String,
    pub target: String,
    pub summary: Value,
    /// The target and summary are hidden from this reader ([`audit_log_for`]): `target` is
    /// empty and `summary` is `null` because of who reads, not because of what was recorded
    /// (twenty-seventh review T7).
    pub redacted: bool,
    /// The client address of a request-path change, when known.
    pub ip: Option<String>,
    /// A digest of the session of a request-path change (never the session id).
    pub session: Option<String>,
}

/// Filter and page of [`audit_log`].
#[derive(Debug, Clone, Default)]
pub struct AuditQuery {
    /// Exact action (`user.update`), or an action family ending in `.` (`user.`).
    pub action: Option<String>,
    pub source: Option<Source>,
    /// Case-sensitive substring of the actor's name or the target.
    pub search: Option<String>,
    pub limit: u64,
    pub offset: u64,
}

/// One page of audit records, newest first, and how many match.
#[derive(Debug, Clone, Serialize)]
pub struct AuditPage {
    pub entries: Vec<AuditEntry>,
    pub total: u64,
}

/// Every column of a record, in [`COLUMNS`] order.
type AuditRow = (
    Uuid,
    Option<i64>,
    Timestamp,
    String,
    String,
    Option<String>,
    String,
    String,
    String,
    String,
    Json<Value>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

const COLUMNS: [&str; 15] = [
    "id",
    "seq",
    "at",
    "source",
    "actor_kind",
    "actor_id",
    "actor_name",
    "action",
    "target_kind",
    "target",
    "summary",
    "ip",
    "session",
    "prev_hash",
    "hash",
];

/// What the hash covers of one record.
struct Content<'a> {
    seq: i64,
    id: Uuid,
    at: &'a Timestamp,
    source: &'a str,
    actor_kind: &'a str,
    actor_id: Option<&'a str>,
    actor_name: &'a str,
    action: &'a str,
    target_kind: &'a str,
    target: &'a str,
    summary: &'a Value,
    ip: Option<&'a str>,
    session: Option<&'a str>,
    prev_hash: &'a str,
}

impl Content<'_> {
    /// SHA-256 (hex) of the record's canonical JSON: every field in a fixed order, object
    /// keys sorted (so a database that reorders JSON keys reads back the same hash).
    fn hash(&self) -> String {
        let canonical = json!([
            "corlith-audit-v1",
            self.seq,
            self.id.to_string(),
            self.at.to_text(),
            self.source,
            self.actor_kind,
            self.actor_id,
            self.actor_name,
            self.action,
            self.target_kind,
            self.target,
            sorted(self.summary),
            self.ip,
            self.session,
            self.prev_hash,
        ]);
        hex::encode(Sha256::digest(canonical.to_string().as_bytes()))
    }
}

/// `value` with every object's keys in sorted order.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            Value::Object(
                keys.into_iter()
                    .map(|key| (key.clone(), sorted(&map[key])))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

impl GovernanceLock {
    /// Write an audit record in the lock's transaction, chained to the record before it.
    pub(crate) async fn record(
        &self,
        actor: &Actor,
        action: AuditAction,
        target: Target,
        summary: Value,
    ) -> Result<()> {
        let action = action.name();
        let (actor_id, actor_name) = match &actor.kind {
            ActorKind::User(id) => (
                Some(id.to_string()),
                match self.users.get(*id).await {
                    Ok(user) => user.username,
                    Err(_) => id.to_string(),
                },
            ),
            ActorKind::Plugin(id) => (Some(id.to_string()), format!("plugin {id}")),
            ActorKind::Anonymous => (None, "anonymous".to_owned()),
            ActorKind::Operator => (None, "operator".to_owned()),
            ActorKind::System => (None, "system".to_owned()),
            ActorKind::TokenHolder => (None, "self-service".to_owned()),
        };
        self.actions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(action.to_owned());
        let actor_kind = match actor.kind {
            ActorKind::User(_) => "user",
            ActorKind::Anonymous => "anonymous",
            ActorKind::Operator => "operator",
            ActorKind::System => "system",
            ActorKind::Plugin(_) => "plugin",
            ActorKind::TokenHolder => "token",
        };
        let db = self.db();
        // The lock serializes every writer, so the head read here is the head.
        let head: Option<(i64, Option<String>)> = db
            .fetch_optional(
                &Query::select()
                    .columns(["seq", "hash"])
                    .from(AUDIT_TABLE)
                    .and_where(Expr::col("seq").is_not_null())
                    .order_by("seq", Order::Desc)
                    .limit(1)
                    .to_owned(),
            )
            .await?;
        let (seq, prev_hash) = match head {
            Some((seq, hash)) => (seq + 1, hash.unwrap_or_else(|| GENESIS.to_owned())),
            None => (1, GENESIS.to_owned()),
        };
        let id = Uuid::now_v7();
        let at = Timestamp::now();
        let actor_name = truncate(&actor_name, 128);
        let target_name = truncate(&target.name, 255);
        let ip = actor.origin.ip.as_deref().map(|ip| truncate(ip, 64));
        let session = actor.origin.session.as_deref().map(|s| truncate(s, 32));
        let hash = Content {
            seq,
            id,
            at: &at,
            source: actor.source.as_str(),
            actor_kind,
            actor_id: actor_id.as_deref(),
            actor_name: &actor_name,
            action,
            target_kind: target.kind,
            target: &target_name,
            summary: &summary,
            ip: ip.as_deref(),
            session: session.as_deref(),
            prev_hash: &prev_hash,
        }
        .hash();
        db.execute(
            &Query::insert()
                .into_table(AUDIT_TABLE)
                .columns(COLUMNS)
                .values([
                    id.into(),
                    seq.into(),
                    at.into(),
                    actor.source.as_str().into(),
                    actor_kind.into(),
                    actor_id.into(),
                    actor_name.into(),
                    action.into(),
                    target.kind.into(),
                    target_name.into(),
                    summary.into(),
                    ip.into(),
                    session.into(),
                    prev_hash.into(),
                    hash.into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await
        .map(drop)
    }
}

/// `column` starts with `prefix` (a literal match: no pattern syntax).
fn sql_starts_with(db: &Db, column: &'static str, prefix: &str) -> Result<Expr> {
    let length = i32::try_from(prefix.chars().count()).unwrap_or(i32::MAX);
    corlith_db::frag_with(
        db.dialect(),
        "(substr(?, 1, ?) = ?)",
        [Expr::col(column), Expr::val(length), Expr::val(prefix)],
    )
}

/// `column` contains `needle` (a literal match: no pattern syntax).
fn sql_contains(db: &Db, column: &'static str, needle: &str) -> Result<Expr> {
    let sql = match db.dialect() {
        corlith_db::Dialect::Postgres => "(strpos(?, ?) > 0)",
        corlith_db::Dialect::MySql | corlith_db::Dialect::Sqlite => "(instr(?, ?) > 0)",
    };
    corlith_db::frag_with(db.dialect(), sql, [Expr::col(column), Expr::val(needle)])
}

fn entry(row: AuditRow) -> AuditEntry {
    let (
        id,
        seq,
        at,
        source,
        actor_kind,
        actor_id,
        actor_name,
        action,
        target_kind,
        target,
        summary,
        ip,
        session,
        _,
        _,
    ) = row;
    AuditEntry {
        id,
        seq,
        at: at.as_datetime(),
        source,
        actor_kind,
        actor_id,
        actor_name,
        action,
        target_kind,
        target,
        summary: summary.0,
        redacted: false,
        ip,
        session,
    }
}

/// Read the audit log (see [`AuditQuery`]) whole, as stored: the operator's view (command line,
/// tests). Every door that shows records to a person reads them with [`audit_log_for`].
pub async fn audit_log(ctx: &AppContext, query: &AuditQuery) -> Result<AuditPage> {
    read_log(ctx, query, &Searched::all()).await
}

/// Read the audit log (see [`AuditQuery`]) as `reader` may see it — decided here, once, for
/// every record and every column, by the record's action as classified in [`actions`]
/// (twenty-sixth review S1, twenty-seventh review T1), and for the records of
/// [`actions::CONFIG_TRANSLATION_UPDATE`] by their target as well ([`actions::readers_of`],
/// twenty-ninth review V3). A record the reader may not read is listed with who, when, where
/// from and what action, marked `redacted`, its target empty and its summary `null`; and the
/// search never matches such a record's target, so neither the records found nor their count
/// nor the paging tell whether a hidden address was there. A record of an action the table does
/// not know is hidden from every reader without [`actions::UNCLASSIFIED_READERS`].
pub async fn audit_log_for(
    ctx: &AppContext,
    reader: &corlith_auth::Principal,
    query: &AuditQuery,
) -> Result<AuditPage> {
    let searched = if query
        .search
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        Searched::by(&ctx.db, reader).await?
    } else {
        Searched::all()
    };
    let mut page = read_log(ctx, query, &searched).await?;
    for entry in &mut page.entries {
        if !actions::readers_of(&entry.action, &entry.target).admit(reader) {
            entry.target = String::new();
            entry.summary = Value::Null;
            entry.redacted = true;
        }
    }
    Ok(page)
}

/// Whose targets the search may look into.
struct Searched {
    actions: SearchedActions,
    /// Targets of [`actions::CONFIG_TRANSLATION_UPDATE`] records the reader may not read.
    hidden_translations: Vec<String>,
}

/// The actions whose records' targets the search may look into.
enum SearchedActions {
    /// Every record's.
    All,
    /// Every record's except those of these actions.
    Except(Vec<&'static str>),
    /// Only those of these actions (the reader may not read unknown actions' records).
    Only(Vec<&'static str>),
}

impl Searched {
    fn all() -> Self {
        Self {
            actions: SearchedActions::All,
            hidden_translations: Vec::new(),
        }
    }

    async fn by(db: &Db, reader: &corlith_auth::Principal) -> Result<Self> {
        let (readable, hidden): (Vec<&AuditAction>, Vec<&AuditAction>) = actions::ALL
            .iter()
            .partition(|action| action.readers.admit(reader));
        let names = |list: Vec<&AuditAction>| list.into_iter().map(AuditAction::name).collect();
        let actions = if !Readers::Holders(actions::UNCLASSIFIED_READERS).admit(reader) {
            SearchedActions::Only(names(readable))
        } else if hidden.is_empty() {
            SearchedActions::All
        } else {
            SearchedActions::Except(names(hidden))
        };
        // The translation records decided by their target: one row per overlay ever recorded.
        let translation = actions::CONFIG_TRANSLATION_UPDATE.name();
        let targets: Vec<(String,)> = db
            .fetch_all(
                &Query::select()
                    .distinct()
                    .column("target")
                    .from(AUDIT_TABLE)
                    .and_where(Expr::col("action").eq(translation))
                    .to_owned(),
            )
            .await?;
        let hidden_translations = targets
            .into_iter()
            .map(|(target,)| target)
            .filter(|target| !actions::readers_of(translation, target).admit(reader))
            .collect();
        Ok(Self {
            actions,
            hidden_translations,
        })
    }

    /// The condition under which a record's target may be searched.
    fn condition(&self) -> Option<Expr> {
        let actions = match &self.actions {
            SearchedActions::All => None,
            SearchedActions::Except(hidden) => {
                Some(Expr::col("action").is_not_in(hidden.iter().copied()))
            }
            SearchedActions::Only(readable) => {
                Some(Expr::col("action").is_in(readable.iter().copied()))
            }
        };
        let translations = (!self.hidden_translations.is_empty()).then(|| {
            Expr::col("action")
                .eq(actions::CONFIG_TRANSLATION_UPDATE.name())
                .and(Expr::col("target").is_in(self.hidden_translations.iter().cloned()))
                .not()
        });
        match (actions, translations) {
            (Some(actions), Some(translations)) => Some(actions.and(translations)),
            (one, other) => one.or(other),
        }
    }
}

/// Read the log; the search looks into the targets that `searched` admits only.
async fn read_log(ctx: &AppContext, query: &AuditQuery, searched: &Searched) -> Result<AuditPage> {
    let db = &ctx.db;
    let mut conditions = Vec::new();
    if let Some(action) = query.action.as_deref().filter(|a| !a.is_empty()) {
        conditions.push(match action.strip_suffix('.') {
            Some(family) => sql_starts_with(db, "action", &format!("{family}."))?,
            None => Expr::col("action").eq(action),
        });
    }
    if let Some(source) = query.source {
        conditions.push(Expr::col("source").eq(source.as_str()));
    }
    if let Some(search) = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut target = sql_contains(db, "target", search)?;
        if let Some(admitted) = searched.condition() {
            target = target.and(admitted);
        }
        conditions.push(sql_contains(db, "actor_name", search)?.or(target));
    }
    let filter = conditions.into_iter().reduce(|all, next| all.and(next));
    let mut select = Query::select();
    select
        .columns(COLUMNS)
        .from(AUDIT_TABLE)
        .order_by("at", Order::Desc)
        .order_by("id", Order::Desc)
        .limit(query.limit.clamp(1, 500))
        .offset(query.offset);
    let mut count = Query::select()
        .expr(Func::count(Expr::col("id")))
        .from(AUDIT_TABLE)
        .to_owned();
    if let Some(filter) = filter {
        select.and_where(filter.clone());
        count.and_where(filter);
    }
    let rows: Vec<AuditRow> = db.fetch_all(&select).await?;
    let (total,): (i64,) = db.fetch_one(&count).await?;
    Ok(AuditPage {
        entries: rows.into_iter().map(entry).collect(),
        total: u64::try_from(total).unwrap_or_default(),
    })
}

/// What [`verify_audit_chain`] found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChainReport {
    /// No record was changed, removed from the middle or added outside the chain.
    pub intact: bool,
    /// The first problem found, as a sentence.
    pub problem: Option<String>,
    /// Records in the chain.
    pub records: u64,
    /// Records written before the chain existed.
    pub unchained: u64,
    /// The last record's position and hash: note it outside the database to detect a
    /// rewrite of the whole chain later.
    pub head_seq: Option<i64>,
    pub head_hash: Option<String>,
}

/// Records read per query while verifying.
const VERIFY_BATCH: u64 = 500;

/// Recompute the audit log's hash chain (see the module documentation).
pub async fn verify_audit_chain(ctx: &AppContext) -> Result<ChainReport> {
    verify_on(&ctx.db).await
}

async fn verify_on(db: &Db) -> Result<ChainReport> {
    let mut report = ChainReport {
        intact: true,
        problem: None,
        records: 0,
        unchained: 0,
        head_seq: None,
        head_hash: None,
    };
    let fail = |report: &mut ChainReport, problem: String| {
        report.intact = false;
        report.problem = Some(problem);
    };
    let mut expected_seq = 1_i64;
    let mut prev = GENESIS.to_owned();
    let mut first_at: Option<Timestamp> = None;
    loop {
        let rows: Vec<AuditRow> = db
            .fetch_all(
                &Query::select()
                    .columns(COLUMNS)
                    .from(AUDIT_TABLE)
                    .and_where(Expr::col("seq").gte(expected_seq))
                    .order_by("seq", Order::Asc)
                    .limit(VERIFY_BATCH)
                    .to_owned(),
            )
            .await?;
        let read = rows.len();
        for row in rows {
            let (id, seq, at, source, kind, actor_id, name, action, target_kind, target) = (
                row.0, row.1, &row.2, &row.3, &row.4, &row.5, &row.6, &row.7, &row.8, &row.9,
            );
            let (summary, ip, session, prev_hash, hash) =
                (&row.10, &row.11, &row.12, &row.13, &row.14);
            let Some(seq) = seq else { continue };
            if seq != expected_seq {
                fail(
                    &mut report,
                    format!("record {expected_seq} of the chain is missing (deleted)"),
                );
                return Ok(report);
            }
            if prev_hash.as_deref() != Some(prev.as_str()) {
                fail(
                    &mut report,
                    format!(
                        "record {seq} does not follow record {} (the chain was broken)",
                        seq - 1
                    ),
                );
                return Ok(report);
            }
            let computed = Content {
                seq,
                id,
                at,
                source,
                actor_kind: kind,
                actor_id: actor_id.as_deref(),
                actor_name: name,
                action,
                target_kind,
                target,
                summary: &summary.0,
                ip: ip.as_deref(),
                session: session.as_deref(),
                prev_hash: &prev,
            }
            .hash();
            if hash.as_deref() != Some(computed.as_str()) {
                fail(
                    &mut report,
                    format!(
                        "record {seq} ({action} at {}) was changed after it was written",
                        at.to_text()
                    ),
                );
                return Ok(report);
            }
            if first_at.is_none() {
                first_at = Some(*at);
            }
            report.records += 1;
            report.head_seq = Some(seq);
            report.head_hash = Some(computed.clone());
            prev = computed;
            expected_seq += 1;
        }
        if read < usize::try_from(VERIFY_BATCH).unwrap_or(usize::MAX) {
            break;
        }
    }
    let (unchained,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("id")))
                .from(AUDIT_TABLE)
                .and_where(Expr::col("seq").is_null())
                .to_owned(),
        )
        .await?;
    report.unchained = u64::try_from(unchained).unwrap_or_default();
    if let Some(first) = first_at {
        let (late,): (i64,) = db
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::col("id")))
                    .from(AUDIT_TABLE)
                    .and_where(Expr::col("seq").is_null())
                    .and_where(Expr::col("at").gt(first))
                    .to_owned(),
            )
            .await?;
        if late > 0 {
            fail(
                &mut report,
                format!("{late} record(s) were added outside the chain"),
            );
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_covers_every_field_and_ignores_key_order() {
        let at = Timestamp::now();
        let id = Uuid::now_v7();
        let summary = json!({ "b": 1, "a": { "d": [1, 2], "c": null } });
        let reordered: Value =
            serde_json::from_str(r#"{"a":{"c":null,"d":[1,2]},"b":1}"#).expect("json");
        let content = |summary: &Value, name: &str, seq: i64| {
            Content {
                seq,
                id,
                at: &at,
                source: "admin",
                actor_kind: "user",
                actor_id: Some("x"),
                actor_name: name,
                action: "role.create",
                target_kind: "role",
                target: "editor",
                summary,
                ip: Some("203.0.113.9"),
                session: Some("abcd"),
                prev_hash: GENESIS,
            }
            .hash()
        };
        let base = content(&summary, "root", 1);
        assert_eq!(base.len(), 64);
        assert_eq!(base, content(&reordered, "root", 1));
        assert_ne!(base, content(&summary, "toor", 1));
        assert_ne!(base, content(&summary, "root", 2));
        assert_eq!(
            sorted(&json!([{"z": 1, "y": 2}])),
            json!([{"y": 2, "z": 1}])
        );
    }
}
