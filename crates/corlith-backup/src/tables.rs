//! What every table is to a backup and to a copy without personal data: one list, by the names of
//! the schema. A test of the command line (`crates/corlith-cli/tests/backup.rs`), which knows all
//! modules, fails for a table or a column that is not in it, and for one in it that is gone.
//!
//! At run time a table that is not here is carried in a backup, so that nothing is lost, and
//! emptied in a copy, so that nothing gets out.

use corlith_core::{Error, Result};
use corlith_db::schema::Step;
use corlith_db::transfer::{Cell, Row, TableShape};
use corlith_db::{Db, INTENTS, LEDGER, Timestamp};
use corlith_kernel::governance::AUDIT_TABLE;
use corlith_media::StorageKey;

use Table::{Anew, Copied, Emptied, Unneeded};
use Treat::{AccountAddress, AccountName, Addresses, AgentName, Blank, Keep, Password};

/// What becomes of a column in a copy without personal data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Treat {
    /// Says nothing of a person: ids, times, counts, words of the software, and what the site
    /// calls its own things.
    Keep,
    /// Text people wrote: the mail addresses in it are replaced.
    Addresses,
    /// Not in the copy.
    Blank,
    /// `user-<id>`.
    AccountName,
    /// `user-<id>@example.invalid`.
    AccountAddress,
    /// `agent-<id>`: people name agents, often after somebody.
    AgentName,
    /// The hash of a password nobody knows.
    Password,
}

/// What a table is to a backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    /// Never in a backup, for the reason given; the restored site begins with an empty one.
    Anew(&'static str),
    /// In a backup, but empty in a copy without personal data: its rows may say something of
    /// people, as the reason tells.
    Emptied(&'static str),
    /// As [`Emptied`](Self::Emptied), but its rows say nothing of anybody: they are of no use in
    /// the copy, for the reason given.
    Unneeded(&'static str),
    /// In both; in the copy each column is treated as it says.
    Copied(&'static [(&'static str, Treat)]),
}

/// Every table of Corlith.
pub const TABLES: &[(&str, Table)] = &[
    (
        "config",
        Copied(&[("name", Keep), ("data", Addresses), ("updated_at", Keep)]),
    ),
    (
        "kv",
        Copied(&[
            ("namespace", Keep),
            ("key", Keep),
            ("value", Addresses),
            ("size", Keep),
            ("updated_at", Keep),
        ]),
    ),
    (
        "kv_namespaces",
        Copied(&[("namespace", Keep), ("keys", Keep), ("bytes", Keep)]),
    ),
    (
        "entities",
        Copied(&[
            ("id", Keep),
            ("entity_type", Keep),
            ("subtype", Keep),
            ("title", Addresses),
            ("title_folded", Addresses),
            ("status", Keep),
            ("owner_id", Keep),
            ("language", Keep),
            ("fields", Addresses),
            ("fields_search", Addresses),
            ("revision_id", Keep),
            ("created_at", Keep),
            ("updated_at", Keep),
            ("translation_of", Keep),
            ("stage", Keep),
            ("pending_revision_id", Keep),
            ("pending_stage", Keep),
        ]),
    ),
    (
        "entity_revisions",
        Copied(&[
            ("id", Keep),
            ("entity_id", Keep),
            ("title", Addresses),
            ("status", Keep),
            ("fields", Addresses),
            ("author_id", Keep),
            ("log", Addresses),
            ("created_at", Keep),
            ("stage", Keep),
            ("parent_id", Keep),
            ("actor_kind", Keep),
            ("actor_token", Blank),
            ("actor_front", Keep),
            ("actor_source", Keep),
            ("actor_tool", Keep),
            ("recorded_at", Keep),
            ("hash", Blank),
            ("previous_hash", Blank),
            ("seq", Blank),
            ("actor_agent", Keep),
            ("actor_approval", Keep),
        ]),
    ),
    (
        "entity_references",
        Copied(&[
            ("source_id", Keep),
            ("field_name", Keep),
            ("delta", Keep),
            ("target_id", Keep),
        ]),
    ),
    (
        "entity_pending_references",
        Copied(&[
            ("source_id", Keep),
            ("field_name", Keep),
            ("delta", Keep),
            ("target_id", Keep),
        ]),
    ),
    (
        "users",
        Copied(&[
            ("id", Keep),
            ("username", AccountName),
            ("username_folded", AccountName),
            ("email", AccountAddress),
            ("email_folded", AccountAddress),
            ("password_hash", Password),
            ("status", Keep),
            ("created_at", Keep),
            ("updated_at", Keep),
            ("last_login_at", Blank),
            ("email_verified_at", Keep),
            ("credential_epoch", Keep),
            ("updates_opt_in", Keep),
            ("updates_opt_in_at", Keep),
        ]),
    ),
    (
        "roles",
        Copied(&[
            ("name", Keep),
            ("label", Keep),
            ("position", Keep),
            ("is_admin", Keep),
            ("locked", Keep),
        ]),
    ),
    ("user_roles", Copied(&[("user_id", Keep), ("role", Keep)])),
    (
        "role_permissions",
        Copied(&[("role", Keep), ("permission", Keep)]),
    ),
    ("login_attempts", Anew("counts of the last minutes")),
    (
        "user_tokens",
        Anew("links sent by mail that work once: one may have been used since"),
    ),
    ("two_step_methods", Emptied("secrets people sign in with")),
    (
        "two_step_recovery_codes",
        Emptied("secrets people sign in with"),
    ),
    (
        "two_step_roles",
        Unneeded("nobody in the copy has a second step to give"),
    ),
    (
        "two_step_enrolment_codes",
        Anew("codes that work once: one may have been used since"),
    ),
    (
        "role_loans",
        Copied(&[
            ("user_id", Keep),
            ("role", Keep),
            ("given_by", Keep),
            ("ends_at", Keep),
        ]),
    ),
    (
        "plugin_state",
        Copied(&[
            ("id", Keep),
            ("revision", Keep),
            ("state", Addresses),
            ("updated_at", Keep),
        ]),
    ),
    (
        "governance_lock",
        Copied(&[("id", Keep), ("changes", Keep)]),
    ),
    (
        "authority_audit",
        Emptied("who did what, from which address"),
    ),
    (
        "plugin_ledger",
        Copied(&[("seq", Keep), ("at", Keep), ("entry", Addresses)]),
    ),
    ("decision_epoch", Copied(&[("id", Keep), ("epoch", Keep)])),
    (
        "content_heads",
        Unneeded("of the hashes of revisions, which the copy does not have"),
    ),
    (
        "content_records",
        Emptied("who did what, on their way to the audit log"),
    ),
    (
        "entity_keys",
        Copied(&[
            ("entity_type", Keep),
            ("subtype", Keep),
            ("key", Keep),
            ("entity_id", Keep),
            ("created_at", Keep),
            ("retired_at", Keep),
        ]),
    ),
    (
        "import_runs",
        Copied(&[
            ("id", Keep),
            ("source", Keep),
            ("site", Keep),
            ("file", Keep),
            ("digest", Keep),
            ("state", Keep),
            ("counts", Keep),
            ("started_at", Keep),
            ("updated_at", Keep),
        ]),
    ),
    (
        "import_records",
        Copied(&[
            ("id", Keep),
            ("source", Keep),
            ("site", Keep),
            ("kind", Keep),
            // The address a page had, among others.
            ("foreign_id", Addresses),
            ("target_kind", Keep),
            ("target_type", Keep),
            ("target", Keep),
            ("digest", Keep),
            ("revision", Keep),
            ("run_id", Keep),
            ("made", Keep),
            ("created_at", Keep),
            ("updated_at", Keep),
        ]),
    ),
    (
        "import_messages",
        Emptied("they quote titles and login names of the site a run read"),
    ),
    (
        "jobs",
        Emptied("what they carry is anybody's, mail to people among it"),
    ),
    (
        "job_producers",
        Anew("entered again by the server when it starts"),
    ),
    (
        // What somebody paused, to stop a plugin perhaps, stays paused in a copy too.
        "job_queues",
        Copied(&[("queue", Keep), ("paused_at", Keep), ("turn", Keep)]),
    ),
    (
        "job_attempts",
        Emptied("why jobs failed, in the words of whatever refused them"),
    ),
    (
        "job_schedules",
        Anew("entered again by the server when it starts"),
    ),
    (
        "job_effects",
        Unneeded("of the jobs, which the copy does not have"),
    ),
    (
        "mail_deliveries",
        Unneeded("which messages went out and when, by their ids: the copy has no messages"),
    ),
    ("mail_suppressions", Emptied("addresses of people")),
    ("mail_rate_counters", Anew("counts of the last hours")),
    ("cache_entries", Anew("made again when asked for")),
    ("cache_tags", Anew("of the cache")),
    ("cache_state", Anew("of the cache")),
    ("cache_bins", Anew("of the cache")),
    (
        "files",
        Copied(&[
            ("id", Keep),
            ("backend", Keep),
            ("storage_key", Keep),
            ("size", Keep),
            ("sha256", Keep),
            ("mime", Keep),
            ("filename", Addresses),
            ("owner_id", Keep),
            ("visibility", Keep),
            ("status", Keep),
            ("width", Keep),
            ("height", Keep),
            ("created_at", Keep),
            ("updated_at", Keep),
            ("storing_since", Keep),
        ]),
    ),
    (
        "file_references",
        Copied(&[
            ("file_id", Keep),
            ("entity_id", Keep),
            ("entity_type", Keep),
            ("field_name", Keep),
            ("introduced_by", Keep),
        ]),
    ),
    (
        "file_derivatives",
        Anew("images made from others, made again when asked for"),
    ),
    (
        "file_quota",
        Copied(&[("scope", Keep), ("files", Keep), ("bytes", Keep)]),
    ),
    (
        "file_removals",
        Anew("objects to remove from the old storage; no backup has them"),
    ),
    (
        "file_removal_looks",
        Anew("objects to look for in the old storage; no backup has them"),
    ),
    (
        "path_aliases",
        Copied(&[
            ("id", Keep),
            ("language", Keep),
            ("path", Addresses),
            ("entity_type", Keep),
            ("entity_id", Keep),
            ("manual", Keep),
            ("created_at", Keep),
            ("updated_at", Keep),
            ("sources", Keep),
        ]),
    ),
    (
        "path_redirects",
        Copied(&[
            ("id", Keep),
            ("language", Keep),
            ("source", Addresses),
            ("target_kind", Keep),
            ("target", Addresses),
            ("entity_type", Keep),
            ("entity_id", Keep),
            ("status", Keep),
            ("automatic", Keep),
            ("hits", Keep),
            ("last_used_at", Keep),
            ("created_at", Keep),
            ("updated_at", Keep),
            ("sources", Keep),
        ]),
    ),
    (
        "page_metadata",
        Copied(&[
            ("entity_id", Keep),
            ("entity_type", Keep),
            ("title", Addresses),
            ("description", Addresses),
            ("noindex", Keep),
            ("updated_at", Keep),
        ]),
    ),
    ("path_write_lock", Copied(&[("id", Keep), ("writes", Keep)])),
    (
        "path_claims",
        Copied(&[
            ("path", Keep),
            ("owner", Keep),
            ("parameter", Keep),
            ("feed", Keep),
            ("below", Keep),
        ]),
    ),
    (
        "path_follow_ups",
        Emptied("who did what, on their way to the audit log"),
    ),
    ("api_tokens", Emptied("secrets people sign in with")),
    ("api_token_use", Emptied("when people were there")),
    // Names and limits; what an agent signs in with is in `api_tokens`.
    (
        "agents",
        Copied(&[
            ("id", Keep),
            ("name", AgentName),
            ("owner_id", Keep),
            ("state", Keep),
            ("calls_per_minute", Keep),
            ("changes_per_day", Keep),
            ("tokens_per_day", Keep),
            ("created_by", Keep),
            ("created_at", Keep),
            ("paused_at", Keep),
            ("paused_by", Keep),
            ("deleted_at", Keep),
        ]),
    ),
    ("agent_use", Emptied("when agents were there")),
    (
        "approval_requests",
        Emptied("what API tokens asked for, in their words, with tokens that are not copied"),
    ),
    (
        "site_assistant_conversations",
        Anew("what people said to the site assistant, private to them and gone after a day"),
    ),
    (
        "api_idempotency",
        Anew("answers kept for a client that asks twice within the day"),
    ),
    (
        "scheduled_backups",
        Anew("the backups the old site made: a new one must not take them for its own to delete"),
    ),
    ("working_copies", Emptied("what people have not saved yet")),
    (
        "content_preview_links",
        Anew("links to drafts that end by themselves; one withdrawn since must not work again"),
    ),
    (
        "content_preview_links_left",
        Anew("links to drafts that are to end: the backup has none of the links"),
    ),
    (
        "publication_schedule",
        Copied(&[
            ("id", Keep),
            ("entity_id", Keep),
            ("entity_type", Keep),
            ("action", Keep),
            ("run_at", Keep),
            ("scheduled_by", Keep),
            ("state", Keep),
            ("outcome", Addresses),
            ("claimed_until", Keep),
            ("created_at", Keep),
            ("finished_at", Keep),
            ("base_revision", Keep),
        ]),
    ),
    (
        "entity_translations",
        Copied(&[
            ("translation_id", Keep),
            ("original_id", Keep),
            ("language", Keep),
            ("source_language", Keep),
            ("based_on", Keep),
            ("outdated", Keep),
            ("updated_at", Keep),
        ]),
    ),
    (
        "search_documents",
        Anew("the search index, built again after a restore"),
    ),
    (
        "search_terms",
        Anew("the search index, built again after a restore"),
    ),
    ("event_log", Emptied("may name people and addresses")),
    (
        "account_cards",
        Emptied("who people are; the cards themselves go too"),
    ),
    (
        "plugin_record_stores",
        Copied(&[
            ("plugin", Keep),
            ("writes", Keep),
            ("records", Blank),
            ("bytes", Blank),
            ("names_read", Blank),
            ("names_read_with", Blank),
            ("life", Blank),
        ]),
    ),
    (
        "plugin_record_collections",
        Copied(&[
            ("plugin", Keep),
            ("collection", Keep),
            ("declaration", Keep),
        ]),
    ),
    (
        "plugin_records",
        Emptied("forms, members, registrations: whatever a package keeps of people"),
    ),
    ("plugin_record_index", Emptied("values of the records")),
    ("plugin_messages", Emptied("mail to people")),
    (
        "plugin_media",
        Emptied("files packages hold, of people among them"),
    ),
    ("plugin_record_words", Emptied("words of the records")),
    ("plugin_uploads", Emptied("files visitors sent")),
    ("plugin_submissions", Anew("counts of the last day")),
    ("plugin_spent", Emptied("of sign-ins that are over")),
    (
        "plugin_file_grants",
        Emptied("who may read which private file"),
    ),
    (
        "plugin_visit_salts",
        Anew("salts that must not outlive their day"),
    ),
    (
        "plugin_content_choices",
        Copied(&[("plugin", Keep), ("text_format", Keep)]),
    ),
    (
        "plugin_content_types",
        Copied(&[("plugin", Keep), ("name", Keep)]),
    ),
    (
        "plugin_content_positions",
        Copied(&[
            ("plugin", Keep),
            ("entity_type", Keep),
            ("list", Keep),
            ("item", Keep),
            ("position", Keep),
        ]),
    ),
    (
        "plugin_content_dates",
        Copied(&[
            ("plugin", Keep),
            ("item", Keep),
            ("action", Keep),
            ("run_at", Keep),
            ("revision", Keep),
        ]),
    ),
    (
        "plugin_content_previews",
        Anew("links to drafts that end by themselves"),
    ),
    (
        "plugin_deliveries",
        Unneeded("which package's a message is, never whose: the copy has no messages"),
    ),
    (
        "plugin_connections",
        Emptied("secrets for accounts at other services"),
    ),
    (
        "plugin_connection_attempts",
        Anew("sign-ins at other services under way"),
    ),
    (
        "plugin_links",
        Emptied("addresses from content, checked anew"),
    ),
    ("plugin_link_uses", Emptied("of the links")),
    (
        "plugin_short_links",
        Copied(&[
            ("digest", Keep),
            ("plugin", Keep),
            ("path", Addresses),
            ("target", Addresses),
            ("status", Keep),
            ("sponsored", Keep),
            ("set_at", Keep),
        ]),
    ),
    // What a package closes stays closed in a copy; its passwords are among its settings.
    (
        "plugin_site_rules",
        Copied(&[
            ("plugin", Keep),
            ("kind", Keep),
            ("value", Addresses),
            ("set_at", Keep),
        ]),
    ),
    ("mail_senders", Emptied("addresses of people")),
    ("plugin_catalogue", Unneeded("fetched again when needed")),
];

fn classified(table: &str) -> Option<Table> {
    TABLES
        .iter()
        .find(|(name, _)| *name == table)
        .map(|(_, class)| *class)
}

/// Whether a backup has the rows of `table`.
pub(crate) fn carried(table: &str) -> bool {
    !matches!(classified(table), Some(Anew(_)))
}

/// How the columns of `table` come into a copy, `Some(None)` when it is empty there, and `None`
/// when nobody said.
pub(crate) fn copied(table: &str) -> Option<Option<&'static [(&'static str, Treat)]>> {
    classified(table).map(|class| match class {
        Copied(columns) => Some(columns),
        Anew(_) | Emptied(_) | Unneeded(_) => None,
    })
}

/// Whether a row of a [`Copied`] table is one of those that come into a copy.
pub(crate) fn kept_row(shape: &TableShape, row: &Row) -> bool {
    let text = |name: &str| match shape.index_of(name).and_then(|at| row.get(at)) {
        Some(Cell::Text(text)) => text.as_str(),
        _ => "",
    };
    match shape.name {
        // Settings of a package: whatever it is configured with, secrets among it.
        "config" => !text("name").starts_with("plugin.") && !text("name").contains(".plugin."),
        // The site's own keys, and what packages keep. The kernel's namespace says which indexes
        // are built.
        "kv" | "kv_namespaces" => text("namespace") == "kernel",
        // Not what the private links to closed pages are signed with.
        "plugin_site_rules" => text("kind") != corlith_kernel::plugin_visitors::gate::LINKS_KIND,
        _ => true,
    }
}

/// The tables whose rows show that a site is in use.
pub(crate) const TELL_OF_USE: &[&str] = &["users", "entities", "files", AUDIT_TABLE];

/// Whether `table` has any row; of the audit log, one of something the site did not do itself
/// (what it sets up at its first start is recorded too).
pub(crate) async fn has_rows(db: &Db, table: &'static str) -> Result<bool> {
    use corlith_db::sea_query::{Expr, ExprTrait, Query};
    let mut one = Query::select();
    one.expr(Expr::val(1_i32)).from(table).limit(1);
    if table == AUDIT_TABLE {
        one.and_where(Expr::col("actor_kind").ne("system"));
    }
    let one: Option<(i32,)> = db.fetch_optional(&one).await?;
    Ok(one.is_some())
}

/// Whether the table `name` is Corlith's though no module has it: the lists of migrations, the
/// sessions, and the parts of SQLite's search index.
pub(crate) fn is_beside_the_tables(name: &str) -> bool {
    [LEDGER, INTENTS, corlith_http::session::SESSION_TABLE].contains(&name)
        || name.starts_with("search_fts")
}

/// What to take away beside the tables before a site is replaced.
pub(crate) const UNDO: &[Step] = corlith_kernel::backup::UNDO_RAW_STEPS;

/// The table of files visitors sent, whose objects are named after the row.
const UPLOADS: &str = "plugin_uploads";

/// Whether the rows of `table` each name an object in a storage, which a backup has too.
pub(crate) fn names_objects(table: &str) -> bool {
    table == "files" || table == UPLOADS
}

/// The storage and the key of the object `row` names.
pub(crate) fn stored_object(shape: &TableShape, row: &Row) -> Result<Option<(String, StorageKey)>> {
    if !names_objects(shape.name) {
        return Ok(None);
    }
    let cell = |name: &str| shape.index_of(name).and_then(|at| row.get(at));
    let key = match (shape.name, cell("storage_key"), cell("id"), cell("stored")) {
        // Its bytes are not there yet, or no longer.
        (UPLOADS, _, _, Some(Cell::Bool(false))) => return Ok(None),
        (UPLOADS, _, Some(Cell::Uuid(id)), _) => {
            corlith_kernel::plugin_visitors::uploads::key(*id)?
        }
        (_, Some(Cell::Text(key)), _, _) => StorageKey::parse(key)?,
        _ => return Err(Error::storage("a row of a file names none")),
    };
    match cell("backend") {
        // As a part's name it stands before a slash.
        Some(Cell::Text(backend))
            if !backend.is_empty()
                && backend
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') =>
        {
            Ok(Some((backend.clone(), key)))
        }
        _ => Err(Error::storage("a row of a file names no storage")),
    }
}

/// The column that says when an API token was revoked.
pub(crate) fn token_revoked_at(shape: &TableShape) -> Option<usize> {
    (shape.name == "api_tokens")
        .then(|| shape.index_of("revoked_at"))
        .flatten()
}

/// The columns of an approval request that change when it ends.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RequestColumns {
    state: usize,
    note: usize,
    ended_at: usize,
}

impl RequestColumns {
    pub fn of(shape: &TableShape) -> Option<Self> {
        let at = |name| shape.index_of(name);
        (shape.name == corlith_kernel::governance::approvals::REQUESTS_TABLE).then_some(())?;
        Some(Self {
            state: at("state")?,
            note: at("note")?,
            ended_at: at("ended_at")?,
        })
    }

    /// End the request of `row` if it waits: what became of it after the backup is not known, and
    /// a person may have refused it (seventy-fifth review BP8). The site's next sweep records it.
    pub fn end(&self, row: &mut Row, now: Timestamp) {
        use corlith_kernel::governance::approvals::{RESTORED, State};
        if row[self.state] == Cell::Text(State::Waiting.as_str().to_owned()) {
            row[self.state] = Cell::Text(State::Ended.as_str().to_owned());
            row[self.note] = Cell::Text(RESTORED.to_owned());
            row[self.ended_at] = Cell::Timestamp(now);
        }
    }
}

/// The columns of a job that change when it is cancelled.
#[derive(Debug, Clone, Copy)]
pub(crate) struct JobColumns {
    state: usize,
    payload: usize,
    sensitive: usize,
    unique_key: usize,
    lease_token: usize,
    locked_by: usize,
    lease_expires_at: usize,
    updated_at: usize,
    finished_at: usize,
}

impl JobColumns {
    pub fn of(shape: &TableShape) -> Option<Self> {
        let at = |name| shape.index_of(name);
        (shape.name == "jobs").then_some(())?;
        Some(Self {
            state: at("state")?,
            payload: at("payload")?,
            sensitive: at("sensitive")?,
            unique_key: at("unique_key")?,
            lease_token: at("lease_token")?,
            locked_by: at("locked_by")?,
            lease_expires_at: at("lease_expires_at")?,
            updated_at: at("updated_at")?,
            finished_at: at("finished_at")?,
        })
    }

    /// Cancel the job in `row` unless it is over, as `corlith jobs cancel` does.
    pub fn cancel(&self, row: &mut Row, now: Timestamp) {
        let waits = matches!(&row[self.state], Cell::Text(state) if state == "pending" || state == "running");
        if !waits {
            return;
        }
        row[self.state] = Cell::Text("cancelled".to_owned());
        for gone in [
            self.unique_key,
            self.lease_token,
            self.locked_by,
            self.lease_expires_at,
        ] {
            row[gone] = Cell::Null;
        }
        if row[self.sensitive] == Cell::Bool(true) {
            row[self.payload] = Cell::Null;
        }
        row[self.updated_at] = Cell::Timestamp(now);
        row[self.finished_at] = Cell::Timestamp(now);
    }
}
