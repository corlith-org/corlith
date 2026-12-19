//! Which stored files are in use (thirty-first review X3).
//!
//! **The rule.** A file is in use while a row of `file_references` names it; garbage
//! collection and deletion through the library apply that one rule (`corlith_media`'s
//! `unused`), and collection keeps any file it names, whatever its age. Every place that can
//! name a file records what it names there, at write time, in the writing transaction where
//! the place has one:
//!
//! | Place | Recorded by |
//! |---|---|
//! | An entity's file and image fields, and files inside structured values | the media entity hooks (`entity.saved`): rows per field, which may show the file |
//! | Anything else an entity's values name — formatted text, links, URLs, ids | the same hooks, through [`Namer`]: kept only |
//! | Its revisions (and a pending version) | the same hooks, at each save: kept while the entity exists, so a revision can be restored |
//! | Configuration documents (theme settings and their logo, site settings, placements and pieces, menus, listings, mail texts, overlays of configuration translation, imports) | [`ConfigStore::watch`](corlith_entity::ConfigStore::watch): every set, import, rename and removal, in its transaction |
//! | Key/value entries (plugins' data and settings) | [`KvStore::watch`](corlith_entity::KvStore::watch): every set and removal, in its transaction |
//! | Working copies | [`crate::editorial::working::save`], in its transaction; copies removed are forgotten before each collection |
//! | Redirects | [`crate::paths::changes::save_redirect`] and `delete_redirect`, in their transaction; removed ones forgotten before each collection |
//!
//! What a value names is read by one function, [`Namer::named`] ([`corlith_media::named`]):
//! a string that is a file's id, a URL addressing a file, and markup — read through the text
//! pipeline (formatted text as its format renders it, and as written).
//!
//! **Existing sites.** [`record_existing`] records what was stored before this rule existed
//! (values of every entity and every revision, configuration, key/value entries, working
//! copies, redirects) and then marks the site recorded ([`USES_VERSION`]); collection refuses
//! to run until it has ([`crate::media::MediaService::collect_garbage`]). The collection job
//! runs it first when it is needed, and `corlith db record-file-uses` runs it on demand.
//!
//! **Fail safe.** Before each collection, configuration is read again and recorded (a write
//! that did not pass the store is recorded then); a holder whose row is gone is forgotten only
//! by a statement that checks it is gone. A file that cannot be decided about is kept.
//!
//! [`PLACES`] classifies every stored text and JSON column of every table; the tripwire test
//! (`tests/file_uses.rs`) fails when a table or column is added without saying whether it
//! can name a file and, if it can, how that is recorded.

use std::collections::BTreeSet;

use async_trait::async_trait;
use corlith_core::{Identifier, Result};
use corlith_db::Tx;
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_db::sqlx::types::Json;
use corlith_entity::NamedValues;
use corlith_media::{FileStore, Markup};
use serde_json::Value;
use uuid::Uuid;

use crate::context::AppContext;
use crate::media::FILES_PATH;
use crate::text::{FormatsNow, TextService};

/// The version of what [`record_existing`] records; raised whenever a new place is recorded,
/// so existing sites record it once more before anything is collected.
pub const USES_VERSION: i64 = 1;
/// Where the recorded version is kept (the media module's key/value namespace).
pub(crate) const RECORDED_NAMESPACE: &str = "media";
pub(crate) const RECORDED_KEY: &str = "file_uses_recorded";
/// Rows read per batch while recording.
const BATCH: u64 = 200;

/// Reads what a stored value names ([`corlith_media::named_files`]), markup through the text
/// pipeline.
#[derive(Debug, Clone)]
pub struct Namer {
    formats: FormatsNow,
}

impl Namer {
    pub(crate) fn new(text: &TextService) -> Self {
        Self {
            formats: text.formats_now(),
        }
    }

    /// The URLs `markup` loads or links to: formatted text as its format renders it (when
    /// this process knows the format) and as written; any other markup as written.
    fn urls(&self, markup: Markup<'_>) -> Vec<String> {
        let (value, format) = match markup {
            Markup::Formatted { value, format } => (value, Some(format)),
            Markup::Raw(value) => (value, None),
        };
        let mut urls = corlith_text::urls_in(value).unwrap_or_default();
        if let Some(rendered) = format
            .and_then(|format| self.formats.get(format))
            .and_then(|format| format.render(value).ok())
            .and_then(|html| html.urls().ok())
        {
            urls.extend(rendered);
        }
        urls
    }

    /// Every file `value` may name (candidates: recording keeps those that exist).
    pub fn named(&self, value: &Value) -> Vec<Uuid> {
        corlith_media::named_files(value, FILES_PATH, &|markup| self.urls(markup))
            .into_iter()
            .collect()
    }
}

/// Records what configuration documents and key/value entries name, with their writes.
#[derive(Debug, Clone)]
pub(crate) struct Recorder {
    pub(crate) namer: Namer,
    pub(crate) files: FileStore,
}

#[async_trait]
impl NamedValues for Recorder {
    fn named(&self, data: &Value) -> Vec<Uuid> {
        self.namer.named(data)
    }

    async fn record(&self, tx: &mut Tx, holder: &str, named: &[Uuid]) -> Result<()> {
        self.files.record_held_in(tx, holder, named).await
    }
}

/// The holder name of working copy `id`.
pub fn working_copy_holder(id: Uuid) -> String {
    format!("working_copy:{}", id.hyphenated())
}

/// The holder name of redirect `id`.
pub fn redirect_holder(id: Uuid) -> String {
    format!("redirect:{}", id.hyphenated())
}

/// What [`record_existing`] read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recorded {
    pub entities: u64,
    pub revisions: u64,
    pub documents: u64,
    pub entries: u64,
    pub working_copies: u64,
    pub redirects: u64,
}

/// Whether what was stored before [`USES_VERSION`] has been recorded.
pub async fn recorded(ctx: &AppContext) -> Result<bool> {
    Ok(recorded_version(ctx).await? >= USES_VERSION)
}

async fn recorded_version(ctx: &AppContext) -> Result<i64> {
    let namespace = Identifier::new(RECORDED_NAMESPACE)?;
    Ok(ctx
        .kv
        .namespace(namespace)
        .get(RECORDED_KEY)
        .await?
        .and_then(|value| value.as_i64())
        .unwrap_or(0))
}

/// Record every file named by what is stored now (see the module documentation), then mark
/// the site recorded at [`USES_VERSION`]. Adds references only: safe to run at any time and
/// more than once.
pub async fn record_existing(ctx: &AppContext) -> Result<Recorded> {
    let namer = ctx.media.namer();
    let files = ctx.media.files();
    let mut recorded = Recorded::default();
    // Entities and their revisions, batch by batch.
    let mut after = Uuid::nil();
    loop {
        let batch: Vec<(Uuid, String, Json<Value>)> = ctx
            .db
            .fetch_all(
                &Query::select()
                    .columns(["id", "entity_type", "fields"])
                    .from("entities")
                    .and_where(Expr::col("id").gt(after))
                    .order_by("id", Order::Asc)
                    .limit(BATCH)
                    .to_owned(),
            )
            .await?;
        let Some((last, _, _)) = batch.last() else {
            break;
        };
        after = *last;
        let ids: Vec<Uuid> = batch.iter().map(|(id, _, _)| *id).collect();
        let revisions: Vec<(Uuid, Json<Value>)> = ctx
            .db
            .fetch_all(
                &Query::select()
                    .columns(["entity_id", "fields"])
                    .from("entity_revisions")
                    .and_where(Expr::col("entity_id").is_in(ids))
                    .to_owned(),
            )
            .await?;
        recorded.revisions += u64::try_from(revisions.len()).unwrap_or(u64::MAX);
        for (id, entity_type, fields) in batch {
            let named: BTreeSet<Uuid> = namer.named(&fields.0).into_iter().collect();
            let by_revisions: BTreeSet<Uuid> = revisions
                .iter()
                .filter(|(entity, _)| *entity == id)
                .flat_map(|(_, fields)| namer.named(&fields.0))
                .collect();
            if !named.is_empty() || !by_revisions.is_empty() {
                files
                    .keep_for_entity(&entity_type, id, &named, &by_revisions)
                    .await?;
            }
            recorded.entities += 1;
        }
    }
    recorded.documents = record_configuration(ctx).await?;
    // Key/value entries.
    let mut after = (String::new(), String::new());
    loop {
        let batch: Vec<(String, String, Json<Value>)> = ctx
            .db
            .fetch_all(
                &Query::select()
                    .columns(["namespace", "key", "value"])
                    .from("kv")
                    .cond_where(
                        corlith_db::sea_query::Cond::any()
                            .add(Expr::col("namespace").gt(after.0.as_str()))
                            .add(
                                Expr::col("namespace")
                                    .eq(after.0.as_str())
                                    .and(Expr::col("key").gt(after.1.as_str())),
                            ),
                    )
                    .order_by("namespace", Order::Asc)
                    .order_by("key", Order::Asc)
                    .limit(BATCH)
                    .to_owned(),
            )
            .await?;
        let Some((namespace, key, _)) = batch.last() else {
            break;
        };
        after = (namespace.clone(), key.clone());
        for (namespace, key, value) in batch {
            files
                .record_held(
                    &corlith_entity::kv_holder(&namespace, &key),
                    &namer.named(&value.0),
                )
                .await?;
            recorded.entries += 1;
        }
    }
    // Working copies and redirects.
    let copies: Vec<(Uuid, Json<Value>)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["id", "data"])
                .from(crate::editorial::WORKING_COPIES)
                .to_owned(),
        )
        .await?;
    for (id, data) in copies {
        files
            .record_held(&working_copy_holder(id), &namer.named(&data.0))
            .await?;
        recorded.working_copies += 1;
    }
    let redirects: Vec<(Uuid, String)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["id", "target"])
                .from(corlith_paths::schema::REDIRECTS)
                .to_owned(),
        )
        .await?;
    for (id, target) in redirects {
        files
            .record_held(&redirect_holder(id), &namer.named(&Value::String(target)))
            .await?;
        recorded.redirects += 1;
    }
    let namespace = Identifier::new(RECORDED_NAMESPACE)?;
    ctx.kv
        .namespace(namespace)
        .set(RECORDED_KEY, &Value::from(USES_VERSION))
        .await?;
    tracing::info!(?recorded, "recorded the files stored content names");
    Ok(recorded)
}

/// Record what every configuration document names now. How many documents were read.
async fn record_configuration(ctx: &AppContext) -> Result<u64> {
    let namer = ctx.media.namer();
    let documents = ctx.config.list("").await?;
    for (name, data) in &documents {
        ctx.media
            .files()
            .record_held(&corlith_entity::config_holder(name), &namer.named(data))
            .await?;
    }
    Ok(u64::try_from(documents.len()).unwrap_or(u64::MAX))
}

/// Before a collection: record what was stored before [`USES_VERSION`] if that is not done,
/// read configuration again, and forget the working copies and redirects that are gone.
async fn before_collection(ctx: &AppContext) -> Result<()> {
    if !recorded(ctx).await? {
        record_existing(ctx).await?;
    } else {
        record_configuration(ctx).await?;
    }
    let files = ctx.media.files();
    files
        .forget_orphans(
            "working_copy",
            Query::select()
                .column("id")
                .from(crate::editorial::WORKING_COPIES)
                .to_owned(),
        )
        .await?;
    files
        .forget_orphans(
            "redirect",
            Query::select()
                .column("id")
                .from(corlith_paths::schema::REDIRECTS)
                .to_owned(),
        )
        .await?;
    Ok(())
}

/// One collection run, as the `media.collect_garbage` job does it: [`before_collection`],
/// then [`crate::media::MediaService::collect_garbage`]. How many files were collected.
pub async fn collect(ctx: &AppContext) -> Result<u64> {
    before_collection(ctx).await?;
    ctx.media.collect_garbage().await
}

/// Whether a stored column can name a file, and if so how that is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// It can name a file; what it names is recorded as described.
    Recorded(&'static str),
    /// It cannot name a file in use, for the reason given.
    NotAUse(&'static str),
}

const ENTITY_HOOKS: &str = "the media entity hooks, with every save (fields, and what values name)";
const REVISIONS: &str =
    "the media entity hooks, what each save's revision names; record_existing for older ones";
const CONFIGURATION: &str =
    "ConfigStore::watch, with every write in its transaction; read again before each collection";
const KEY_VALUE: &str = "KvStore::watch, with every write in its transaction";
const WORKING_COPIES: &str =
    "editorial::working::save, in its transaction; removed copies forgotten before each collection";
const REDIRECTS: &str = "paths::save_redirect and delete_redirect, in their transaction; removed ones forgotten before each collection";
const IDENTIFIER: &str = "an identifier, name, key, state or code: never a file's id or address";
const HISTORY: &str = "a record of what happened: it shows no file, and a file it mentions is not in use because of it";
const DERIVED: &str =
    "derived from content recorded elsewhere (a cache, an index, a folded copy, a stored response)";
const SECRET: &str = "a secret, hash or digest";
const PLAIN_TEXT: &str = "plain text shown as text: a file's address written there is no use of it";
const FILE_RECORD: &str = "the media library's own record of a file, its derivatives and its uses";
const QUEUED: &str = "work queued for later: a job or follow-up that finds its file gone ends; it keeps nothing shown";

/// Every text or JSON column of every table, classified (see the module documentation). The
/// tripwire test compares this with the columns the migrations create ([`stored_columns`]).
pub const PLACES: &[(&str, &str, Place)] = &[
    ("account_cards", "consent", Place::NotAUse(HISTORY)),
    (
        "api_idempotency",
        "idempotency_key",
        Place::NotAUse(IDENTIFIER),
    ),
    ("api_idempotency", "request_digest", Place::NotAUse(SECRET)),
    ("api_idempotency", "response", Place::NotAUse(DERIVED)),
    ("api_tokens", "digest", Place::NotAUse(SECRET)),
    ("api_tokens", "name", Place::NotAUse(PLAIN_TEXT)),
    ("api_tokens", "prefix", Place::NotAUse(SECRET)),
    ("api_tokens", "scopes", Place::NotAUse(IDENTIFIER)),
    ("authority_audit", "action", Place::NotAUse(HISTORY)),
    ("authority_audit", "actor_id", Place::NotAUse(HISTORY)),
    ("authority_audit", "actor_kind", Place::NotAUse(HISTORY)),
    ("authority_audit", "actor_name", Place::NotAUse(HISTORY)),
    ("authority_audit", "hash", Place::NotAUse(HISTORY)),
    ("authority_audit", "ip", Place::NotAUse(HISTORY)),
    ("authority_audit", "prev_hash", Place::NotAUse(HISTORY)),
    ("authority_audit", "session", Place::NotAUse(HISTORY)),
    ("authority_audit", "source", Place::NotAUse(HISTORY)),
    ("authority_audit", "summary", Place::NotAUse(HISTORY)),
    ("authority_audit", "target", Place::NotAUse(HISTORY)),
    ("authority_audit", "target_kind", Place::NotAUse(HISTORY)),
    ("cache_bins", "bin", Place::NotAUse(DERIVED)),
    ("cache_entries", "bin", Place::NotAUse(DERIVED)),
    ("cache_entries", "id", Place::NotAUse(DERIVED)),
    ("cache_entries", "tags", Place::NotAUse(DERIVED)),
    ("cache_entries", "value", Place::NotAUse(DERIVED)),
    ("cache_tags", "tag", Place::NotAUse(DERIVED)),
    ("config", "data", Place::Recorded(CONFIGURATION)),
    ("config", "name", Place::NotAUse(IDENTIFIER)),
    ("entities", "entity_type", Place::NotAUse(IDENTIFIER)),
    ("entities", "fields", Place::Recorded(ENTITY_HOOKS)),
    ("entities", "fields_search", Place::NotAUse(DERIVED)),
    ("entities", "language", Place::NotAUse(IDENTIFIER)),
    ("entities", "pending_stage", Place::NotAUse(IDENTIFIER)),
    ("entities", "stage", Place::NotAUse(IDENTIFIER)),
    ("entities", "subtype", Place::NotAUse(IDENTIFIER)),
    ("entities", "title", Place::NotAUse(PLAIN_TEXT)),
    ("entities", "title_folded", Place::NotAUse(DERIVED)),
    (
        "entity_pending_references",
        "field_name",
        Place::NotAUse(IDENTIFIER),
    ),
    (
        "entity_references",
        "field_name",
        Place::NotAUse(IDENTIFIER),
    ),
    ("entity_revisions", "fields", Place::Recorded(REVISIONS)),
    ("entity_revisions", "log", Place::NotAUse(PLAIN_TEXT)),
    ("entity_revisions", "stage", Place::NotAUse(IDENTIFIER)),
    ("entity_revisions", "title", Place::NotAUse(PLAIN_TEXT)),
    (
        "entity_translations",
        "language",
        Place::NotAUse(IDENTIFIER),
    ),
    (
        "entity_translations",
        "source_language",
        Place::NotAUse(IDENTIFIER),
    ),
    ("event_log", "code", Place::NotAUse(HISTORY)),
    ("event_log", "detail", Place::NotAUse(HISTORY)),
    ("event_log", "message", Place::NotAUse(HISTORY)),
    ("event_log", "severity", Place::NotAUse(HISTORY)),
    ("event_log", "source", Place::NotAUse(HISTORY)),
    ("file_derivatives", "backend", Place::NotAUse(FILE_RECORD)),
    ("file_derivatives", "digest", Place::NotAUse(FILE_RECORD)),
    ("file_derivatives", "mime", Place::NotAUse(FILE_RECORD)),
    ("file_derivatives", "rendition", Place::NotAUse(FILE_RECORD)),
    (
        "file_derivatives",
        "storage_key",
        Place::NotAUse(FILE_RECORD),
    ),
    ("file_quota", "scope", Place::NotAUse(FILE_RECORD)),
    (
        "file_references",
        "entity_type",
        Place::NotAUse(FILE_RECORD),
    ),
    ("file_references", "field_name", Place::NotAUse(FILE_RECORD)),
    ("files", "backend", Place::NotAUse(FILE_RECORD)),
    ("files", "filename", Place::NotAUse(FILE_RECORD)),
    ("files", "mime", Place::NotAUse(FILE_RECORD)),
    ("files", "sha256", Place::NotAUse(FILE_RECORD)),
    ("files", "status", Place::NotAUse(FILE_RECORD)),
    ("files", "storage_key", Place::NotAUse(FILE_RECORD)),
    ("files", "visibility", Place::NotAUse(FILE_RECORD)),
    ("job_effects", "name", Place::NotAUse(IDENTIFIER)),
    ("job_producers", "producer", Place::NotAUse(IDENTIFIER)),
    ("job_schedules", "name", Place::NotAUse(IDENTIFIER)),
    ("job_schedules", "spec", Place::NotAUse(QUEUED)),
    ("jobs", "job_type", Place::NotAUse(IDENTIFIER)),
    ("jobs", "last_error", Place::NotAUse(HISTORY)),
    ("jobs", "locked_by", Place::NotAUse(IDENTIFIER)),
    ("jobs", "payload", Place::NotAUse(QUEUED)),
    ("jobs", "producer", Place::NotAUse(IDENTIFIER)),
    ("jobs", "queue", Place::NotAUse(IDENTIFIER)),
    ("jobs", "state", Place::NotAUse(IDENTIFIER)),
    ("jobs", "summary", Place::NotAUse(HISTORY)),
    ("jobs", "unique_key", Place::NotAUse(IDENTIFIER)),
    ("kv", "key", Place::NotAUse(IDENTIFIER)),
    ("kv", "namespace", Place::NotAUse(IDENTIFIER)),
    ("kv", "value", Place::Recorded(KEY_VALUE)),
    ("kv_namespaces", "namespace", Place::NotAUse(IDENTIFIER)),
    ("login_attempts", "action", Place::NotAUse(HISTORY)),
    ("login_attempts", "identifier", Place::NotAUse(HISTORY)),
    ("login_attempts", "ip", Place::NotAUse(HISTORY)),
    ("mail_deliveries", "message_id", Place::NotAUse(IDENTIFIER)),
    ("mail_rate_counters", "bucket", Place::NotAUse(IDENTIFIER)),
    ("mail_suppressions", "address", Place::NotAUse(IDENTIFIER)),
    ("mail_suppressions", "reason", Place::NotAUse(HISTORY)),
    ("page_metadata", "description", Place::NotAUse(PLAIN_TEXT)),
    ("page_metadata", "entity_type", Place::NotAUse(IDENTIFIER)),
    ("page_metadata", "title", Place::NotAUse(PLAIN_TEXT)),
    ("path_aliases", "entity_type", Place::NotAUse(IDENTIFIER)),
    ("path_aliases", "language", Place::NotAUse(IDENTIFIER)),
    ("path_aliases", "path", Place::NotAUse(IDENTIFIER)),
    ("path_aliases", "sources", Place::NotAUse(IDENTIFIER)),
    ("path_claims", "owner", Place::NotAUse(IDENTIFIER)),
    ("path_claims", "path", Place::NotAUse(IDENTIFIER)),
    ("path_follow_ups", "kind", Place::NotAUse(IDENTIFIER)),
    ("path_follow_ups", "summary", Place::NotAUse(QUEUED)),
    ("path_redirects", "entity_type", Place::NotAUse(IDENTIFIER)),
    ("path_redirects", "language", Place::NotAUse(IDENTIFIER)),
    ("path_redirects", "source", Place::NotAUse(IDENTIFIER)),
    ("path_redirects", "sources", Place::NotAUse(IDENTIFIER)),
    ("path_redirects", "target", Place::Recorded(REDIRECTS)),
    ("path_redirects", "target_kind", Place::NotAUse(IDENTIFIER)),
    ("plugin_ledger", "entry", Place::NotAUse(HISTORY)),
    ("plugin_state", "state", Place::NotAUse(IDENTIFIER)),
    ("publication_schedule", "action", Place::NotAUse(IDENTIFIER)),
    (
        "publication_schedule",
        "entity_type",
        Place::NotAUse(IDENTIFIER),
    ),
    ("publication_schedule", "outcome", Place::NotAUse(HISTORY)),
    ("publication_schedule", "state", Place::NotAUse(IDENTIFIER)),
    ("role_permissions", "permission", Place::NotAUse(IDENTIFIER)),
    ("role_permissions", "role", Place::NotAUse(IDENTIFIER)),
    ("roles", "label", Place::NotAUse(PLAIN_TEXT)),
    ("roles", "name", Place::NotAUse(IDENTIFIER)),
    ("search_documents", "body", Place::NotAUse(DERIVED)),
    ("search_documents", "body_terms", Place::NotAUse(DERIVED)),
    ("search_documents", "entity_type", Place::NotAUse(DERIVED)),
    ("search_documents", "fields", Place::NotAUse(DERIVED)),
    ("search_documents", "language", Place::NotAUse(DERIVED)),
    ("search_documents", "subtype", Place::NotAUse(DERIVED)),
    ("search_documents", "title", Place::NotAUse(DERIVED)),
    ("search_documents", "title_terms", Place::NotAUse(DERIVED)),
    ("search_terms", "term", Place::NotAUse(DERIVED)),
    ("two_step_enrolment_codes", "digest", Place::NotAUse(SECRET)),
    (
        "two_step_enrolment_codes",
        "source",
        Place::NotAUse(HISTORY),
    ),
    ("two_step_methods", "pending_secret", Place::NotAUse(SECRET)),
    ("two_step_methods", "secret", Place::NotAUse(SECRET)),
    ("two_step_recovery_codes", "digest", Place::NotAUse(SECRET)),
    ("two_step_roles", "role", Place::NotAUse(IDENTIFIER)),
    ("user_roles", "role", Place::NotAUse(IDENTIFIER)),
    ("user_tokens", "purpose", Place::NotAUse(IDENTIFIER)),
    ("user_tokens", "token_hash", Place::NotAUse(SECRET)),
    ("users", "email", Place::NotAUse(IDENTIFIER)),
    ("users", "email_folded", Place::NotAUse(IDENTIFIER)),
    ("users", "password_hash", Place::NotAUse(SECRET)),
    ("users", "status", Place::NotAUse(IDENTIFIER)),
    ("users", "username", Place::NotAUse(IDENTIFIER)),
    ("users", "username_folded", Place::NotAUse(IDENTIFIER)),
    ("working_copies", "data", Place::Recorded(WORKING_COPIES)),
    ("working_copies", "entity_type", Place::NotAUse(IDENTIFIER)),
    ("working_copies", "entry_form", Place::NotAUse(IDENTIFIER)),
    ("working_copies", "subject", Place::NotAUse(IDENTIFIER)),
    ("working_copies", "subtype", Place::NotAUse(IDENTIFIER)),
];

/// Every text and JSON column `migrations` leave in the schema, `(table, column)`, and the
/// raw steps that create a table or add a column (which the tripwire cannot read, so it
/// refuses them).
pub fn stored_columns(
    migrations: &[corlith_db::schema::Migration],
) -> (BTreeSet<(String, String)>, Vec<String>) {
    use corlith_db::schema::{Sql, Step, Type};
    let mut columns = BTreeSet::new();
    let mut unreadable = Vec::new();
    let texty = |ty: Type| matches!(ty, Type::Text { .. } | Type::Json);
    for migration in migrations {
        for step in migration.steps {
            match step {
                Step::CreateTable(table) => {
                    for column in table.columns.iter().filter(|column| texty(column.ty)) {
                        columns.insert((table.name.to_owned(), column.name.to_owned()));
                    }
                }
                Step::AddColumn { table, column } if texty(column.ty) => {
                    columns.insert(((*table).to_owned(), column.name.to_owned()));
                }
                Step::DropTable(name) => columns.retain(|(table, _)| table != name),
                Step::Raw {
                    postgres,
                    mysql,
                    sqlite,
                } => {
                    for sql in [postgres, mysql, sqlite] {
                        if let Sql::Run(sql) = sql {
                            let upper = sql.to_ascii_uppercase();
                            if upper.contains("CREATE TABLE") || upper.contains("ADD COLUMN") {
                                unreadable
                                    .push(format!("{}/{}", migration.provider, migration.name));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    unreadable.dedup();
    (columns, unreadable)
}
