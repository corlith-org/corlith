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
//! * **Where from.** A request-path record names the client address, a digest of the session
//!   or the API token's id (never its secret: [`super::Origin`]), and — for a change whose
//!   source names its kind, an import — the front it came through. Every record is written in
//!   the third form (`corlith-audit-v3`), which hashes the token, the front and its own name
//!   whatever they hold. Older records carrying neither a token nor a front were hashed in the
//!   first form, which covers neither; one carrying either, in the second (`corlith-audit-v2`).
//! * **Which form.** Each record names the form its hash was computed in (`form`; records
//!   written before it was stored derive it from their columns, as they were hashed). The
//!   columns decide which forms a record may be in, not the stored name: a record named in the
//!   first or second form must be the one its token and front allow, so a token or a front
//!   written into a first-form record breaks the chain (thirty-ninth review AF1). A form this
//!   version does not know is the row's own word: verification fails at that record — changed,
//!   or written by a newer version — and goes on checking the records after it against its
//!   stored hash (thirty-ninth review AF2). It concludes nothing from other rows of the same
//!   database: it lists the kernel migrations the ledger names that this version does not know,
//!   says the ledger does not show a newer version, and points to the head kept outside the
//!   database (fortieth review AG2). Forms never go back along the chain: after a record in the
//!   third form, a record in the first or second (or with no form stored) is a break, whatever
//!   its hash (fortieth review AG1). A version from before the form was stored reads a newer
//!   chain's later forms as changed records: verify a chain with the version that wrote it, or
//!   a newer one.
//!
//! Records written before the chain existed (`seq` empty) are reported as such; one with
//! a later time than the first chained record is reported as added outside the chain.

use std::collections::BTreeSet;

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
/// reader of the log holds `audit.view`; who, when, where from (address, session digest, token
/// id, front) and which action are shown to all of them.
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
    /// The id of the API token a request-path change was made with (never its secret): two
    /// tokens of one account are told apart (thirty-seventh review AD6).
    pub token: Option<String>,
    /// The front a change came through when its source names the kind of change
    /// (`import`): `cli`, `admin`, `api` or `agent`.
    pub front: Option<String>,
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

/// Every column of a record.
#[derive(sqlx::FromRow)]
struct AuditRow {
    id: Uuid,
    seq: Option<i64>,
    at: Timestamp,
    source: String,
    actor_kind: String,
    actor_id: Option<String>,
    actor_name: String,
    action: String,
    target_kind: String,
    target: String,
    summary: Json<Value>,
    ip: Option<String>,
    session: Option<String>,
    token: Option<String>,
    front: Option<String>,
    prev_hash: Option<String>,
    hash: Option<String>,
    form: Option<String>,
}

impl AuditRow {
    /// What the hash covers of this record, at position `seq` after `prev_hash`.
    fn content<'a>(&'a self, seq: i64, prev_hash: &'a str) -> Content<'a> {
        Content {
            seq,
            id: self.id,
            at: &self.at,
            source: &self.source,
            actor_kind: &self.actor_kind,
            actor_id: self.actor_id.as_deref(),
            actor_name: &self.actor_name,
            action: &self.action,
            target_kind: &self.target_kind,
            target: &self.target,
            summary: &self.summary.0,
            ip: self.ip.as_deref(),
            session: self.session.as_deref(),
            token: self.token.as_deref(),
            front: self.front.as_deref(),
            prev_hash,
        }
    }
}

const COLUMNS: [&str; 18] = [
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
    "token",
    "front",
    "prev_hash",
    "hash",
    "form",
];

/// The first form of a record's hash: fifteen fields.
const FORM_V1: &str = "corlith-audit-v1";
/// The second: the first's, then the token and the front (thirty-seventh review AD6), for a
/// record naming either.
const FORM_V2: &str = "corlith-audit-v2";
/// The third, which every record is written in from this version on: the second's fields
/// whatever the token and the front hold, under its own name, so no column's coverage depends on
/// another column or on the stored form (thirty-ninth review AF1).
const FORM_V3: &str = "corlith-audit-v3";
/// Every form this version verifies.
const FORMS: [&str; 3] = [FORM_V1, FORM_V2, FORM_V3];

/// How late a form is (fortieth review AG1): the first two were written side by side by the
/// versions before the third, as a record's columns derived; the third replaced both. Forms never
/// go back along the chain: a record in a form earlier than one before it is a break. (A form
/// this version does not know is reported on its own: it vouches for nothing, so it moves no
/// record's place in this order.)
fn generation(form: &str) -> u8 {
    match form {
        FORM_V1 | FORM_V2 => 0,
        _ => 1,
    }
}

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
    token: Option<&'a str>,
    front: Option<&'a str>,
    prev_hash: &'a str,
}

impl Content<'_> {
    /// The one of the first two forms this record's columns allow: the second for a record
    /// naming a token or a front, the first otherwise (as every record before them). A record
    /// that names no form is hashed in it, and one that names either of the two must name this
    /// one (thirty-ninth review AF1: the first form hashes neither column, so a record stored in
    /// it could otherwise take a token and a front without its hash changing).
    fn derived_form(&self) -> &'static str {
        if self.token.is_some() || self.front.is_some() {
            FORM_V2
        } else {
            FORM_V1
        }
    }

    /// SHA-256 (hex) of the record's canonical JSON in its [derived form](Self::derived_form).
    #[cfg(test)]
    fn hash(&self) -> String {
        self.hash_as(self.derived_form())
    }

    /// Whether this record may be hashed in `form` (one of [`FORMS`]): the third covers every
    /// column whatever it holds; the first two only as its columns derive.
    fn fits(&self, form: &str) -> bool {
        form == FORM_V3 || form == self.derived_form()
    }

    /// SHA-256 (hex) of the record's canonical JSON in `form` (one of [`FORMS`]): every field
    /// in a fixed order, object keys sorted (so a database that reorders JSON keys reads back
    /// the same hash).
    fn hash_as(&self, form: &str) -> String {
        let mut canonical = json!([
            FORM_V1,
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
        // The second and third forms (thirty-seventh review AD6, thirty-ninth review AF1) hash
        // the token and the front too, under their own names; the first hashes as every record
        // written before them did.
        if (form == FORM_V2 || form == FORM_V3)
            && let Value::Array(fields) = &mut canonical
        {
            fields[0] = json!(form);
            fields.extend([json!(self.token), json!(self.front)]);
        }
        hex::encode(Sha256::digest(canonical.to_string().as_bytes()))
    }
}

/// `summary` naming what the actor's call came from: the approval request it was asked for in
/// (`approval`, seventy-fifth review BP7), the site assistant's plan it was a step of
/// (`assistant_plan`). A part of the summary, which every form of the hash covers: a record
/// without one is what it always was.
fn with_origin(summary: Value, name: &str, id: Option<Uuid>) -> Value {
    match (summary, id) {
        (Value::Object(mut summary), Some(id)) => {
            summary.insert(name.to_owned(), json!(id));
            Value::Object(summary)
        }
        (summary, _) => summary,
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
    /// Write an audit record in the lock's transaction, chained to the record before it; for a
    /// change that undoes a recorded one, a second beside it that names that record
    /// ([`super::undo`]).
    pub(crate) async fn record(
        &self,
        actor: &Actor,
        action: AuditAction,
        target: Target,
        summary: Value,
    ) -> Result<()> {
        self.write_record(actor, action, target, summary).await?;
        match super::undo::undone() {
            None => Ok(()),
            Some((id, undone)) => {
                self.write_record(
                    actor,
                    actions::AUDIT_UNDO,
                    Target::of("audit", id.to_string()),
                    serde_json::json!({ "undoes": id, "action": undone }),
                )
                .await
            }
        }
    }

    async fn write_record(
        &self,
        actor: &Actor,
        action: AuditAction,
        target: Target,
        summary: Value,
    ) -> Result<()> {
        // A tool that only reads writes nothing through the gate (thirty-seventh review AD8):
        // every gate change records, so refusing the record rolls the change back.
        // A rehearsed change is rolled back whatever it records.
        if !super::accounts::rehearsing() {
            actor.refuse_read_only()?;
        }
        let summary = with_origin(summary, "approval", actor.approval());
        let summary = with_origin(summary, "assistant_plan", actor.assistant_plan());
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
        // An agent acts with its owner's account: the record names both, the agent first.
        let (actor_id, actor_name) = match actor.origin.agent {
            None => (actor_id, actor_name),
            Some(agent) => {
                let name = super::agents::name_of(&self.db(), agent)
                    .await?
                    .unwrap_or_else(|| agent.to_string());
                (
                    Some(agent.to_string()),
                    format!("{name} (agent of {actor_name})"),
                )
            }
        };
        self.actions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(action.name().to_owned());
        self.concerned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .recorded(action, &target.about);
        let action = action.name();
        let actor_kind = match actor.kind {
            _ if actor.origin.agent.is_some() => "agent",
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
        let token = actor.origin.token.map(|id| id.to_string());
        let front = actor.front.map(Source::as_str);
        let content = Content {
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
            token: token.as_deref(),
            front,
            prev_hash: &prev_hash,
        };
        let form = FORM_V3;
        let hash = content.hash_as(form);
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
                    token.into(),
                    front.into(),
                    prev_hash.into(),
                    hash.into(),
                    form.into(),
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
    AuditEntry {
        id: row.id,
        seq: row.seq,
        at: row.at.as_datetime(),
        source: row.source,
        actor_kind: row.actor_kind,
        actor_id: row.actor_id,
        actor_name: row.actor_name,
        action: row.action,
        target_kind: row.target_kind,
        target: row.target,
        summary: row.summary.0,
        redacted: false,
        ip: row.ip,
        session: row.session,
        token: row.token,
        front: row.front,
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
        redact(entry, reader);
    }
    Ok(page)
}

/// Record `id` of the audit log as `reader` may see it, by the rules of [`audit_log_for`]; not
/// found if there is none.
pub async fn audit_entry_for(
    ctx: &AppContext,
    reader: &corlith_auth::Principal,
    id: Uuid,
) -> Result<AuditEntry> {
    let row: Option<AuditRow> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(COLUMNS)
                .from(AUDIT_TABLE)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    let mut found = row
        .map(entry)
        .ok_or_else(|| Error::not_found("audit record"))?;
    redact(&mut found, reader);
    Ok(found)
}

/// Hide from `entry` what `reader` may not read of it.
fn redact(entry: &mut AuditEntry, reader: &corlith_auth::Principal) {
    if !actions::readers_of(&entry.action, &entry.target).admit(reader) {
        entry.target = String::new();
        entry.summary = Value::Null;
        entry.redacted = true;
    }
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

/// "Record `seq` was changed", as the report says it.
fn changed(seq: i64, action: &str, at: &Timestamp) -> String {
    format!(
        "record {seq} ({action} at {}) was changed after it was written",
        at.to_text()
    )
}

/// The first record of the chain naming a form this version does not know.
struct Unknown {
    seq: i64,
    action: String,
    at: Timestamp,
    form: String,
    /// A record in a form this version knows comes after it.
    followed: bool,
}

impl Unknown {
    /// What the report says of it, `unvouched` records in all not being verified.
    fn sentence(&self, unvouched: u64) -> String {
        let mut sentence = format!(
            "record {} ({} at {}) names a form this version does not know (`{}`), so {unvouched} \
             record(s) could not be verified: it was changed after it was written, or a newer \
             version of Corlith wrote it; nothing in the database tells which, since whoever can \
             change a record can change every row that would",
            self.seq,
            self.action,
            self.at.to_text(),
            self.form
        );
        if self.followed {
            sentence.push_str(
                "; records in a form this version knows follow it, so these are not the last \
                 records a newer version would leave",
            );
        }
        sentence
    }
}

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
    // The first record of a form this version does not know, and how many there are.
    let mut unknown: Option<Unknown> = None;
    let mut unvouched = 0_u64;
    // The latest form seen so far, and the first record in it (fortieth review AG1).
    let mut latest: Option<(u8, i64)> = None;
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
            let Some(seq) = row.seq else { continue };
            let (at, action) = (&row.at, &row.action);
            let broken = if seq != expected_seq {
                Some(format!(
                    "record {expected_seq} of the chain is missing (deleted)"
                ))
            } else if row.prev_hash.as_deref() != Some(prev.as_str()) {
                Some(format!(
                    "record {seq} does not follow record {} (the chain was broken)",
                    seq - 1
                ))
            } else {
                None
            };
            if let Some(problem) = broken {
                let problem = match &unknown {
                    Some(unknown) => {
                        format!("{problem}; before it, {}", unknown.sentence(unvouched))
                    }
                    None => problem,
                };
                fail(&mut report, problem);
                return Ok(report);
            }
            let content = row.content(seq, &prev);
            // The form named, held to what the record's columns allow (thirty-ninth review AF1);
            // none named: the one they derive.
            let form = match row.form.as_deref() {
                None => Some(content.derived_form()),
                Some(form) => FORMS.iter().copied().find(|known| *known == form),
            };
            let Some(form) = form else {
                // A form this version does not know: the row's own word, which whoever can write
                // the row chooses. The record is not vouched for, the records after it are still
                // checked against its stored hash, and the report says what the evidence allows
                // (thirty-ninth review AF2).
                let Some(stored) = row.hash.clone() else {
                    fail(&mut report, changed(seq, action, at));
                    return Ok(report);
                };
                if unknown.is_none() {
                    unknown = Some(Unknown {
                        seq,
                        action: action.clone(),
                        at: *at,
                        form: row.form.clone().unwrap_or_default(),
                        followed: false,
                    });
                }
                unvouched += 1;
                prev = stored;
                expected_seq += 1;
                continue;
            };
            if let Some(unknown) = &mut unknown {
                unknown.followed = true;
            }
            // Forms never go back along the chain (fortieth review AG1): after a record in a
            // form, none in an earlier one, whatever its hash says — a version that writes the
            // later form never writes the earlier.
            if let Some((seen, first)) = latest
                && generation(form) < seen
            {
                fail(
                    &mut report,
                    format!(
                        "record {seq} ({action} at {}) is in an older form than record {first} \
                         before it: it was changed after it was written, or a version older than \
                         the one that wrote record {first} appended it",
                        at.to_text()
                    ),
                );
                return Ok(report);
            }
            if latest.is_none_or(|(seen, _)| generation(form) > seen) {
                latest = Some((generation(form), seq));
            }
            let computed = content.hash_as(form);
            if !content.fits(form) || row.hash.as_deref() != Some(computed.as_str()) {
                let problem = changed(seq, action, at);
                let problem = match &unknown {
                    Some(unknown) => {
                        format!("{problem}; before it, {}", unknown.sentence(unvouched))
                    }
                    None => problem,
                };
                fail(&mut report, problem);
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
    if let Some(unknown) = &unknown {
        let mut problem = unknown.sentence(unvouched);
        if !unknown.followed {
            let known: BTreeSet<&str> = crate::system::SCHEMA
                .iter()
                .map(|migration| migration.name)
                .collect();
            let newer: Vec<String> = db
                .applied()
                .await?
                .into_iter()
                .filter(|(provider, name)| {
                    provider == crate::system::SYSTEM && !known.contains(name.as_str())
                })
                .map(|(_, name)| name)
                .collect();
            // What the ledger lists is reported, never concluded from (fortieth review AG2): it
            // is rows of the same database, which whoever rewrote the records could insert too.
            if newer.is_empty() {
                problem.push_str(
                    "; no migration this version does not know was applied to this database, so \
                     no newer version is known to have written to it",
                );
            } else {
                problem.push_str(&format!(
                    "; the migration ledger lists migrations this version does not know ({}), but \
                     the ledger is not protected against the same change, so this is consistent \
                     with a newer version and does not show one",
                    newer.join(", ")
                ));
            }
        }
        // The test that cannot be forged from inside the database.
        problem.push_str(&match (report.head_seq, &report.head_hash) {
            (Some(seq), Some(hash)) => format!(
                ". Compare the last verified head (record {seq}, {hash}) with the head noted \
                 outside the database, and check which versions of Corlith were deployed"
            ),
            _ => ". Compare with the head noted outside the database, and check which versions \
                  of Corlith were deployed"
                .to_owned(),
        });
        fail(&mut report, problem);
        return Ok(report);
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

/// Test hooks (`testing` feature only).
#[cfg(feature = "testing")]
pub mod testing {
    use super::*;

    /// Store every record of the chain as the versions before the third form wrote them: each
    /// hashed in the form its columns derive, that form's name stored, and every link
    /// recomputed — a chain an older version began (fortieth review AG1: older forms may stand
    /// only before the chain's first third-form record). The append-only guards must have been
    /// dropped.
    pub async fn restate_chain_in_older_forms(db: &Db) -> Result<()> {
        let rows: Vec<AuditRow> = db
            .fetch_all(
                &Query::select()
                    .columns(COLUMNS)
                    .from(AUDIT_TABLE)
                    .and_where(Expr::col("seq").is_not_null())
                    .order_by("seq", Order::Asc)
                    .to_owned(),
            )
            .await?;
        let mut prev = GENESIS.to_owned();
        for row in rows {
            let seq = row
                .seq
                .ok_or_else(|| Error::internal("the record is chained"))?;
            let content = row.content(seq, &prev);
            let form = content.derived_form();
            let hash = content.hash_as(form);
            db.execute(
                &Query::update()
                    .table(AUDIT_TABLE)
                    .value("prev_hash", prev.clone())
                    .value("hash", hash.clone())
                    .value("form", form)
                    .and_where(Expr::col("id").eq(row.id))
                    .to_owned(),
            )
            .await?;
            prev = hash;
        }
        Ok(())
    }

    /// Store the newest record of the chain as a version that wrote it in `form` would have:
    /// its hash computed in that form, which must be one this version verifies, and `form`
    /// stored as given — `None` as a version from before the form was stored wrote it, its
    /// hash then in the form its columns derive. Only the newest record, which no link follows.
    /// The append-only guards must have been dropped.
    pub async fn restate_newest(db: &Db, form: Option<&str>) -> Result<()> {
        let row: AuditRow = db
            .fetch_one(
                &Query::select()
                    .columns(COLUMNS)
                    .from(AUDIT_TABLE)
                    .and_where(Expr::col("seq").is_not_null())
                    .order_by("seq", Order::Desc)
                    .limit(1)
                    .to_owned(),
            )
            .await?;
        let seq = row
            .seq
            .ok_or_else(|| Error::internal("the newest record is chained"))?;
        let prev = row.prev_hash.clone().unwrap_or_default();
        let content = row.content(seq, &prev);
        let hashed_as = match form {
            None => content.derived_form(),
            Some(form) => FORMS.iter().find(|known| **known == form).ok_or_else(|| {
                Error::internal(format!("`{form}` is not a form this version verifies"))
            })?,
        };
        let hash = content.hash_as(hashed_as);
        db.execute(
            &Query::update()
                .table(AUDIT_TABLE)
                .value("hash", hash)
                .value("form", form.map(str::to_owned))
                .and_where(Expr::col("id").eq(row.id))
                .to_owned(),
        )
        .await
        .map(drop)
    }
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
                token: None,
                front: None,
                prev_hash: GENESIS,
            }
            .hash()
        };
        let base = content(&summary, "root", 1);
        assert_eq!(base.len(), 64);
        assert_eq!(base, content(&reordered, "root", 1));
        assert_ne!(base, content(&summary, "toor", 1));
        assert_ne!(base, content(&summary, "root", 2));
        // A record without a token or a front hashes as before they existed (the v1 form);
        // each of them, once given, is covered.
        let v1 = hex::encode(Sha256::digest(
            json!([
                "corlith-audit-v1",
                1,
                id.to_string(),
                at.to_text(),
                "admin",
                "user",
                "x",
                "root",
                "role.create",
                "role",
                "editor",
                sorted(&summary),
                "203.0.113.9",
                "abcd",
                GENESIS,
            ])
            .to_string()
            .as_bytes(),
        ));
        assert_eq!(base, v1);
        let with = |token: Option<&str>, front: Option<&str>| {
            Content {
                seq: 1,
                id,
                at: &at,
                source: "import",
                actor_kind: "user",
                actor_id: Some("x"),
                actor_name: "root",
                action: "role.create",
                target_kind: "role",
                target: "editor",
                summary: &summary,
                ip: None,
                session: None,
                token,
                front,
                prev_hash: GENESIS,
            }
            .hash()
        };
        let one = with(Some("token-one"), Some("api"));
        assert_ne!(one, with(Some("token-two"), Some("api")));
        assert_ne!(one, with(Some("token-one"), Some("agent")));
        assert_ne!(one, with(None, Some("api")));
        assert_eq!(
            sorted(&json!([{"z": 1, "y": 2}])),
            json!([{"y": 2, "z": 1}])
        );
    }
}
