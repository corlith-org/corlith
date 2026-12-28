//! The entity storage port and its SQL implementation (every backend `corlith_db` supports).
//!
//! [`EntityService`](crate::EntityService) owns the pipeline — hooks, validation, reference
//! policies, ordering of locks — and talks to storage only through [`EntityStorage`] and
//! [`EntityTransaction`]. A backend for another database (or a column-per-field layout)
//! implements these two traits; the pipeline does not change.
//!
//! Contract for implementations:
//!
//! * Reads outside a transaction see committed data.
//! * A transaction's locks last until [`EntityTransaction::commit`] or until it is dropped,
//!   which rolls back.
//! * `lock_subtype` and `lock_targets` take shared locks (concurrent savers do not block each
//!   other, deleters and subtype changes wait); `lock_for_delete` takes exclusive locks, for a
//!   deletion (the rows it removes and those it rewrites) or for a save of its own row. Both
//!   lock in ascending id order, and the service calls them so that one save or one deletion
//!   takes its rows in that order too, but for those named in ARCHITECTURE ("Lock conflicts"):
//!   waiting for each other's rows, they do not wait in a circle. A circle through what is
//!   outside the order is broken by the database, and the write runs again.
//! * Deleting an entity removes its revisions and the index rows it is the source of.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result};
use corlith_db::sea_query::extension::mysql::{IndexHintScope, MySqlSelectStatementExt};
use corlith_db::sea_query::{
    Expr, ExprTrait, JoinType, Order, Query, SelectStatement, UpdateStatement,
};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Tx};
use serde_json::Value;
use uuid::Uuid;

use crate::entity::{
    self, E, Entity, EntityRow, Pending, Revision, RevisionMeta, RevisionRow, decode,
    select_entities, stored_name,
};
use crate::grouping::{Group, Grouping};
use crate::query::{EntityQuery, Page};
use crate::references::{EntityKind, IndexedReference, Referrer};

/// Read access to stored entities plus the way to start a write.
#[async_trait]
pub trait EntityStorage: Send + Sync + Debug {
    async fn load(&self, id: Uuid) -> Result<Option<Entity>>;
    /// The entities with these ids that exist, in any order.
    async fn load_many(&self, ids: &[Uuid]) -> Result<Vec<Entity>>;
    /// Revisions of an entity, newest first.
    async fn revisions(&self, entity_id: Uuid) -> Result<Vec<Revision>>;
    async fn revision(&self, revision_id: Uuid) -> Result<Option<Revision>>;
    /// Run a query exactly as given (restrictions included).
    async fn query(&self, query: &EntityQuery) -> Result<Page<Entity>>;
    /// How many rows pass `query` for each of `targets` that one of `fields` (subtype, field)
    /// refers to.
    async fn count_referring(
        &self,
        query: &EntityQuery,
        fields: &[(Identifier, Identifier)],
        targets: &[Uuid],
    ) -> Result<BTreeMap<Uuid, u64>>;
    /// The groups the rows passing `query` fall into.
    async fn grouped(&self, query: &EntityQuery, grouping: &Grouping) -> Result<Vec<Group>>;
    /// Type and subtype of those of `ids` that exist.
    async fn kinds(&self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, EntityKind>>;
    /// Index rows pointing at any of `ids`, ordered by target, source, field and delta.
    async fn references_to(&self, ids: &[Uuid]) -> Result<Vec<Referrer>>;
    /// Up to `limit` entities with ids above `after`, in id order (for full scans).
    async fn scan(&self, after: Uuid, limit: u32) -> Result<Vec<Entity>>;
    async fn begin(&self) -> Result<Box<dyn EntityTransaction>>;
    /// Whether a write transaction that lost a lock conflict (a deadlock, a serialization
    /// failure) may be run again from its start (thirty-third review Z5): not inside an
    /// enclosing transaction, which has failed with it.
    fn retries_transient(&self) -> bool {
        false
    }
}

/// One write transaction. Dropping it without committing rolls it back.
#[async_trait]
pub trait EntityTransaction: Send {
    /// Share-lock the stored document of a subtype and return it (`None` if absent).
    async fn lock_subtype(
        &mut self,
        entity_type: &Identifier,
        subtype: &Identifier,
    ) -> Result<Option<Value>>;
    /// Share-lock those of `ids` that exist and return their kinds.
    async fn lock_targets(&mut self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, EntityKind>>;
    /// The translations stored of any of `ids`, read in the transaction (their originals'
    /// rows locked, no other can be added: an insert locks its original).
    async fn translations_of(&mut self, ids: &[Uuid]) -> Result<Vec<Uuid>>;
    /// Exclusively lock those of `ids` that exist and return them.
    async fn lock_for_delete(&mut self, ids: &[Uuid]) -> Result<Vec<Entity>>;
    /// Write a new entity, its first revision and its index rows.
    async fn insert(
        &mut self,
        entity: &Entity,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<()>;
    /// Write an entity if its stored revision is still `expected_revision`, with a new
    /// revision and replaced index rows. `false` when the revision moved on (or the entity
    /// is gone) and nothing was written.
    async fn update(
        &mut self,
        entity: &Entity,
        expected_revision: Uuid,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<bool>;
    /// Make pending revision `pending` current: write `entity` (the pending revision's values)
    /// if its stored revision is still `expected_revision` and its pending revision still
    /// `pending`, clearing the pending revision, with a new revision made from `pending` and
    /// replaced index rows. `false` when either moved on and nothing was written.
    async fn promote(
        &mut self,
        entity: &Entity,
        expected_revision: Uuid,
        pending: Uuid,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<bool>;
    /// Write `revision` (an entity whose `revision_id` is the new revision's) as the pending
    /// revision of its entity, if the entity's current revision is still `expected_revision`
    /// and its pending revision still `expected_pending`; the row and its index rows are left
    /// as they are. `false` when either moved on and nothing was written.
    async fn insert_pending(
        &mut self,
        revision: &Entity,
        expected_revision: Uuid,
        expected_pending: Option<Uuid>,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<bool>;
    /// Delete entities with their revisions and outgoing index rows; returns how many.
    async fn delete(&mut self, ids: &[Uuid]) -> Result<u64>;
    /// Like [`EntityStorage::references_to`], inside the transaction.
    async fn references_to(&mut self, ids: &[Uuid]) -> Result<Vec<Referrer>>;
    /// Replace the index rows of one source entity.
    async fn replace_references(
        &mut self,
        source_id: Uuid,
        references: &[IndexedReference],
    ) -> Result<()>;
    async fn commit(self: Box<Self>) -> Result<()>;
}

/// Rows per multi-row index insert (4 parameters each).
const INSERT_CHUNK: usize = 500;

/// [`EntityStorage`] on any [`Db`]: the `entities`, `entity_revisions` and
/// `entity_references` tables.
///
/// Locks: Postgres and MySQL/MariaDB take row locks (`FOR SHARE` / `LOCK IN SHARE MODE`,
/// `FOR UPDATE`); SQLite has none, and its write transactions take the database write lock
/// up front (`BEGIN IMMEDIATE`), which serializes them instead.
#[derive(Debug, Clone)]
pub struct DbEntityStorage {
    db: Db,
    marker: Option<Arc<UpdateStatement>>,
    before_commit: Vec<Arc<dyn BeforeCommit>>,
}

/// An entity a write transaction wrote: its id and the revision it wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub entity_id: Uuid,
    pub revision_id: Uuid,
    /// The revision is the entity's **pending** version: the row (and the revision it shows)
    /// is unchanged.
    pub pending: bool,
}

/// An entity a write transaction is about to delete, with its revisions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deleting {
    pub entity_id: Uuid,
    pub entity_type: Identifier,
    pub revisions: Vec<Uuid>,
}

/// Work run in every write transaction of a storage ([`DbEntityStorage::with_before_commit`]):
/// what it records commits with the entities, or not at all — the module that owns the
/// entities (a card's link and trimmed revisions) and the records kept beside every entity
/// (the files an entity names, thirty-second review Y3).
#[async_trait]
pub trait BeforeCommit: Send + Sync + Debug {
    /// Run in `tx`, which wrote `written` (in order), after the writes and before the commit
    /// marker. An error rolls everything back.
    async fn run(&self, tx: &mut Tx, written: &[Written]) -> Result<()>;

    /// Run in `tx` just before it deletes `deleting` (and their revisions). An error rolls
    /// everything back.
    async fn deleting(&self, _tx: &mut Tx, _deleting: &[Deleting]) -> Result<()> {
        Ok(())
    }
}

/// Entity `id` as transaction `tx` sees it (for [`BeforeCommit`] work).
pub async fn entity_in(tx: &mut Tx, id: Uuid) -> Result<Option<Entity>> {
    let statement = select_entities()
        .and_where(entity::col("id").eq(id))
        .to_owned();
    tx.fetch_optional::<EntityRow>(&statement)
        .await?
        .map(Entity::try_from)
        .transpose()
}

/// Revision `id` as transaction `tx` sees it (for [`BeforeCommit`] work).
pub async fn revision_in(tx: &mut Tx, id: Uuid) -> Result<Option<Revision>> {
    tx.fetch_optional::<RevisionRow>(&entity::revision(id))
        .await?
        .map(Revision::try_from)
        .transpose()
}

/// The subtype `entity_type`/`name` as transaction `tx` sees it (for [`BeforeCommit`] work).
pub async fn subtype_in(
    tx: &mut Tx,
    entity_type: &Identifier,
    name: &Identifier,
) -> Result<Option<crate::Subtype>> {
    let config = crate::Subtype::config_name(entity_type, name);
    tx.fetch_optional::<(Json<Value>,)>(&crate::config::select_one(&config))
        .await?
        .map(|(data,)| {
            serde_json::from_value(data.0)
                .map_err(|error| Error::config(format!("config `{config}` is malformed: {error}")))
        })
        .transpose()
}

impl DbEntityStorage {
    /// Storage on `db` whose every write transaction runs `recorder` ([`BeforeCommit`]: what
    /// an application records of each write — the media module's record of what entities name)
    /// before it commits. There is no other way to build one outside tests (thirty-third review
    /// Z11): a storage that recorded nothing would let collection delete what its entities
    /// name.
    pub fn recorded(db: impl Into<Db>, recorder: Arc<dyn BeforeCommit>) -> Self {
        Self {
            db: db.into(),
            marker: None,
            before_commit: vec![recorder],
        }
    }

    /// Storage on `db` that runs no work before its commits: tests only (`testing` feature).
    #[cfg(any(test, feature = "testing"))]
    pub fn new(db: impl Into<Db>) -> Self {
        Self {
            db: db.into(),
            marker: None,
            before_commit: Vec::new(),
        }
    }

    /// Run `work` in every write transaction ([`BeforeCommit`]), after the work added before
    /// it.
    #[must_use]
    pub fn with_before_commit(mut self, work: Arc<dyn BeforeCommit>) -> Self {
        self.before_commit.push(work);
        self
    }

    /// Run `statement` in every write transaction, just before it commits: whatever it
    /// records (the kernel moves its shared change counter, so every server instance
    /// forgets decisions made on the old data) commits together with the change, or not
    /// at all.
    #[must_use]
    pub fn with_commit_marker(mut self, statement: UpdateStatement) -> Self {
        self.marker = Some(Arc::new(statement));
        self
    }
}

type KindRow = (Uuid, String, String);

fn kinds_from_rows(rows: Vec<KindRow>) -> Result<BTreeMap<Uuid, EntityKind>> {
    rows.into_iter()
        .map(|(id, entity_type, subtype)| {
            Ok((
                id,
                EntityKind {
                    entity_type: stored_name(entity_type, "entity_type")?,
                    subtype: stored_name(subtype, "subtype")?,
                },
            ))
        })
        .collect()
}

fn kinds_statement(ids: &[Uuid]) -> SelectStatement {
    Query::select()
        .columns(["id", "entity_type", "subtype"])
        .from("entities")
        .and_where(Expr::col("id").is_in(ids.iter().copied()))
        .order_by("id", Order::Asc)
        .to_owned()
}

type ReferrerRow = (Uuid, String, i32, Uuid, String, String);

/// The reference index of current versions, and the one of pending versions (sixteenth
/// review G15: a pending version's references count for reference integrity too).
const REFERENCE_TABLES: [(&str, bool); 2] = [
    ("entity_references", false),
    ("entity_pending_references", true),
];

fn references_statement(table: &'static str, ids: &[Uuid]) -> SelectStatement {
    Query::select()
        .columns([
            ("r", "source_id"),
            ("r", "field_name"),
            ("r", "delta"),
            ("r", "target_id"),
        ])
        .columns([(E, "entity_type"), (E, "subtype")])
        .from_as(table, "r")
        .join_as(
            JoinType::InnerJoin,
            "entities",
            E,
            Expr::col((E, "id")).equals(("r", "source_id")),
        )
        .and_where(Expr::col(("r", "target_id")).is_in(ids.iter().copied()))
        .order_by(("r", "target_id"), Order::Asc)
        .order_by(("r", "source_id"), Order::Asc)
        .order_by(("r", "field_name"), Order::Asc)
        .order_by(("r", "delta"), Order::Asc)
        .to_owned()
}

fn referrers_from_rows(rows: Vec<ReferrerRow>, pending: bool) -> Result<Vec<Referrer>> {
    rows.into_iter()
        .map(
            |(source_id, field, delta, target_id, entity_type, subtype)| {
                Ok(Referrer {
                    source_id,
                    entity_type: stored_name(entity_type, "entity_type")?,
                    subtype: stored_name(subtype, "subtype")?,
                    field: stored_name(field, "field_name")?,
                    delta: u32::try_from(delta)
                        .map_err(|_| Error::storage("corrupt `delta` in entity_references"))?,
                    target_id,
                    pending,
                })
            },
        )
        .collect()
}

fn by_ids(ids: &[Uuid]) -> SelectStatement {
    select_entities()
        .and_where(entity::col("id").is_in(ids.iter().copied()))
        .order_by((E, "id"), Order::Asc)
        .to_owned()
}

/// `statement`, reading `entities` through its primary key on MySQL and MariaDB. Those lock each
/// row as the scan meets it, before any sorting, so there the order of the locks is the plan's:
/// read through `entities_type_subtype`, which holds all that [`kinds_statement`] asks for, rows
/// would be locked by type (fifty-second review AS4). PostgreSQL sorts first and locks then; the
/// hint is left out of what other databases are sent.
fn by_primary_key(mut statement: SelectStatement) -> SelectStatement {
    statement.force_index("PRIMARY", IndexHintScope::All);
    statement
}

/// Lock the rows of `ids` for reading, in the order of their ids.
fn lock_targets_statement(ids: &[Uuid]) -> SelectStatement {
    by_primary_key(kinds_statement(ids))
        .lock_shared()
        .to_owned()
}

/// Lock the rows of `ids` for writing, in the order of their ids.
fn lock_for_delete_statement(ids: &[Uuid]) -> SelectStatement {
    by_primary_key(by_ids(ids)).lock_exclusive().to_owned()
}

/// The statements that lock entity rows, for the tests of the order they lock in.
#[cfg(any(test, feature = "testing"))]
pub fn locking_statements(ids: &[Uuid]) -> [SelectStatement; 2] {
    [lock_targets_statement(ids), lock_for_delete_statement(ids)]
}

#[async_trait]
impl EntityStorage for DbEntityStorage {
    fn retries_transient(&self) -> bool {
        !self.db.is_scoped()
    }

    async fn load(&self, id: Uuid) -> Result<Option<Entity>> {
        let statement = select_entities()
            .and_where(entity::col("id").eq(id))
            .to_owned();
        self.db
            .fetch_optional::<EntityRow>(&statement)
            .await?
            .map(Entity::try_from)
            .transpose()
    }

    async fn load_many(&self, ids: &[Uuid]) -> Result<Vec<Entity>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        decode(self.db.fetch_all::<EntityRow>(&by_ids(ids)).await?)
    }

    async fn revisions(&self, entity_id: Uuid) -> Result<Vec<Revision>> {
        decode(
            self.db
                .fetch_all::<RevisionRow>(&entity::revisions_of(entity_id))
                .await?,
        )
    }

    async fn revision(&self, revision_id: Uuid) -> Result<Option<Revision>> {
        self.db
            .fetch_optional::<RevisionRow>(&entity::revision(revision_id))
            .await?
            .map(Revision::try_from)
            .transpose()
    }

    async fn query(&self, query: &EntityQuery) -> Result<Page<Entity>> {
        query.run(&self.db).await
    }

    async fn count_referring(
        &self,
        query: &EntityQuery,
        fields: &[(Identifier, Identifier)],
        targets: &[Uuid],
    ) -> Result<BTreeMap<Uuid, u64>> {
        query.run_counts(&self.db, fields, targets).await
    }

    async fn grouped(&self, query: &EntityQuery, grouping: &Grouping) -> Result<Vec<Group>> {
        grouping.run(&self.db, query).await
    }

    async fn kinds(&self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, EntityKind>> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        kinds_from_rows(self.db.fetch_all(&kinds_statement(ids)).await?)
    }

    async fn references_to(&self, ids: &[Uuid]) -> Result<Vec<Referrer>> {
        let mut found = Vec::new();
        if ids.is_empty() {
            return Ok(found);
        }
        for (table, pending) in REFERENCE_TABLES {
            let rows = self.db.fetch_all(&references_statement(table, ids)).await?;
            found.extend(referrers_from_rows(rows, pending)?);
        }
        Ok(found)
    }

    async fn scan(&self, after: Uuid, limit: u32) -> Result<Vec<Entity>> {
        let statement = select_entities()
            .and_where(entity::col("id").gt(after))
            .order_by((E, "id"), Order::Asc)
            .limit(u64::from(limit))
            .to_owned();
        decode(self.db.fetch_all::<EntityRow>(&statement).await?)
    }

    async fn begin(&self) -> Result<Box<dyn EntityTransaction>> {
        Ok(Box::new(DbEntityTransaction {
            tx: self.db.begin_write().await?,
            marker: self.marker.clone(),
            before_commit: self.before_commit.clone(),
            written: Vec::new(),
        }))
    }
}

struct DbEntityTransaction {
    tx: Tx,
    marker: Option<Arc<UpdateStatement>>,
    before_commit: Vec<Arc<dyn BeforeCommit>>,
    written: Vec<Written>,
}

impl DbEntityTransaction {
    /// The insert of `entity`'s revision made with `meta` from `parent`, chained after the
    /// item's chain head (`crate::chain`): the revision with the highest place in the chain,
    /// read here, after the item's row was written in this transaction — the row's lock orders
    /// the saves of one item, so no two revisions follow the same one —; its place the next, and
    /// its time the database's. The head is found by its place in the chain, never by its id,
    /// which is the writing instance's clock (forty-second review AI4). An item whose revisions
    /// have no place yet (written before places existed) continues from its newest one by id.
    async fn revision(
        &mut self,
        entity: &Entity,
        meta: &RevisionMeta,
        parent: Option<Uuid>,
    ) -> Result<corlith_db::sea_query::InsertStatement> {
        let head: Option<(i64, Option<String>)> = self
            .tx
            .fetch_optional(
                &Query::select()
                    .columns(["seq", "hash"])
                    .from("entity_revisions")
                    .and_where(Expr::col("entity_id").eq(entity.id))
                    .and_where(Expr::col("seq").is_not_null())
                    .order_by("seq", Order::Desc)
                    .limit(1)
                    .to_owned(),
            )
            .await?;
        let (seq, previous) = match head {
            Some((seq, hash)) => (seq + 1, hash),
            None => {
                let newest: Option<(Option<String>,)> = self
                    .tx
                    .fetch_optional(
                        &Query::select()
                            .column("hash")
                            .from("entity_revisions")
                            .and_where(Expr::col("entity_id").eq(entity.id))
                            .order_by("id", Order::Desc)
                            .limit(1)
                            .to_owned(),
                    )
                    .await?;
                (1, newest.and_then(|(hash,)| hash))
            }
        };
        let (recorded_at,): (corlith_db::Timestamp,) = self
            .tx
            .fetch_one(&corlith_db::database_clock(self.tx.dialect())?)
            .await?;
        entity::insert_revision(entity, meta, parent, recorded_at, previous.as_deref(), seq)
    }

    /// Replace the rows of `source_id` in reference index `table`.
    async fn replace_in(
        &mut self,
        table: &str,
        source_id: Uuid,
        references: &[IndexedReference],
    ) -> Result<()> {
        self.tx
            .execute(
                &Query::delete()
                    .from_table(table.to_owned())
                    .and_where(Expr::col("source_id").eq(source_id))
                    .to_owned(),
            )
            .await?;
        self.insert_in(table, source_id, references).await
    }

    async fn insert_in(
        &mut self,
        table: &str,
        source_id: Uuid,
        references: &[IndexedReference],
    ) -> Result<()> {
        for chunk in references.chunks(INSERT_CHUNK) {
            let mut insert = Query::insert();
            insert.into_table(table.to_owned()).columns([
                "source_id",
                "field_name",
                "delta",
                "target_id",
            ]);
            for reference in chunk {
                let delta = i32::try_from(reference.delta)
                    .map_err(|_| Error::invalid("fields", "too many values"))?;
                insert
                    .values([
                        source_id.into(),
                        reference.field.as_str().into(),
                        delta.into(),
                        reference.target_id.into(),
                    ])
                    .map_err(Error::internal)?;
            }
            self.tx.execute(&insert).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl EntityTransaction for DbEntityTransaction {
    async fn lock_subtype(
        &mut self,
        entity_type: &Identifier,
        subtype: &Identifier,
    ) -> Result<Option<Value>> {
        let statement =
            crate::config::select_one(&crate::Subtype::config_name(entity_type, subtype))
                .lock_shared()
                .to_owned();
        Ok(self
            .tx
            .fetch_optional::<(Json<Value>,)>(&statement)
            .await?
            .map(|(data,)| data.0))
    }

    async fn lock_targets(&mut self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, EntityKind>> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        kinds_from_rows(self.tx.fetch_all(&lock_targets_statement(ids)).await?)
    }

    async fn translations_of(&mut self, ids: &[Uuid]) -> Result<Vec<Uuid>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let found: Vec<(Uuid,)> = self
            .tx
            .fetch_all(
                &Query::select()
                    .column("id")
                    .from("entities")
                    .and_where(Expr::col("translation_of").is_in(ids.iter().copied()))
                    .to_owned(),
            )
            .await?;
        Ok(found.into_iter().map(|(id,)| id).collect())
    }

    async fn lock_for_delete(&mut self, ids: &[Uuid]) -> Result<Vec<Entity>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        decode(
            self.tx
                .fetch_all::<EntityRow>(&lock_for_delete_statement(ids))
                .await?,
        )
    }

    async fn insert(
        &mut self,
        entity: &Entity,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<()> {
        self.tx.execute(&entity::insert(entity)?).await?;
        let insert = self.revision(entity, meta, None).await?;
        self.tx.execute(&insert).await?;
        self.written.push(Written {
            entity_id: entity.id,
            revision_id: entity.revision_id,
            pending: false,
        });
        self.insert_in("entity_references", entity.id, references)
            .await
    }

    async fn update(
        &mut self,
        entity: &Entity,
        expected_revision: Uuid,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<bool> {
        // Matched rows, not changed rows: the revision id always changes, so the two agree
        // on every backend.
        let written = self
            .tx
            .execute(&entity::update(entity, expected_revision, None)?)
            .await?;
        if written == 0 {
            return Ok(false);
        }
        let insert = self.revision(entity, meta, Some(expected_revision)).await?;
        self.tx.execute(&insert).await?;
        self.written.push(Written {
            entity_id: entity.id,
            revision_id: entity.revision_id,
            pending: false,
        });
        self.replace_references(entity.id, references).await?;
        Ok(true)
    }

    async fn promote(
        &mut self,
        entity: &Entity,
        expected_revision: Uuid,
        pending: Uuid,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<bool> {
        let written = self
            .tx
            .execute(&entity::update(entity, expected_revision, Some(pending))?)
            .await?;
        if written == 0 {
            return Ok(false);
        }
        let insert = self.revision(entity, meta, Some(pending)).await?;
        self.tx.execute(&insert).await?;
        self.written.push(Written {
            entity_id: entity.id,
            revision_id: entity.revision_id,
            pending: false,
        });
        self.replace_references(entity.id, references).await?;
        self.replace_in("entity_pending_references", entity.id, &[])
            .await?;
        Ok(true)
    }

    async fn insert_pending(
        &mut self,
        revision: &Entity,
        expected_revision: Uuid,
        expected_pending: Option<Uuid>,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<bool> {
        let stage = revision
            .stage
            .clone()
            .ok_or_else(|| Error::internal("a pending revision needs a stage"))?;
        let written = self
            .tx
            .execute(&entity::set_pending(
                revision.id,
                expected_revision,
                expected_pending,
                &Pending {
                    revision_id: revision.revision_id,
                    stage,
                },
            ))
            .await?;
        if written == 0 {
            return Ok(false);
        }
        let insert = self
            .revision(
                revision,
                meta,
                Some(expected_pending.unwrap_or(expected_revision)),
            )
            .await?;
        self.tx.execute(&insert).await?;
        self.written.push(Written {
            entity_id: revision.id,
            revision_id: revision.revision_id,
            pending: true,
        });
        self.replace_in("entity_pending_references", revision.id, references)
            .await?;
        Ok(true)
    }

    async fn delete(&mut self, ids: &[Uuid]) -> Result<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        if !self.before_commit.is_empty() {
            let kinds = kinds_from_rows(self.tx.fetch_all(&kinds_statement(ids)).await?)?;
            let revisions: Vec<(Uuid, Uuid)> = self
                .tx
                .fetch_all(
                    &Query::select()
                        .columns(["id", "entity_id"])
                        .from("entity_revisions")
                        .and_where(Expr::col("entity_id").is_in(ids.iter().copied()))
                        .to_owned(),
                )
                .await?;
            let deleting: Vec<Deleting> = kinds
                .into_iter()
                .map(|(id, kind)| Deleting {
                    entity_id: id,
                    entity_type: kind.entity_type,
                    revisions: revisions
                        .iter()
                        .filter(|(_, entity)| *entity == id)
                        .map(|(revision, _)| *revision)
                        .collect(),
                })
                .collect();
            for work in self.before_commit.clone() {
                work.deleting(&mut self.tx, &deleting).await?;
            }
        }
        self.tx
            .execute(
                &Query::delete()
                    .from_table("entities")
                    .and_where(Expr::col("id").is_in(ids.iter().copied()))
                    .to_owned(),
            )
            .await
    }

    async fn references_to(&mut self, ids: &[Uuid]) -> Result<Vec<Referrer>> {
        let mut found = Vec::new();
        if ids.is_empty() {
            return Ok(found);
        }
        for (table, pending) in REFERENCE_TABLES {
            let rows = self.tx.fetch_all(&references_statement(table, ids)).await?;
            found.extend(referrers_from_rows(rows, pending)?);
        }
        Ok(found)
    }

    async fn replace_references(
        &mut self,
        source_id: Uuid,
        references: &[IndexedReference],
    ) -> Result<()> {
        self.replace_in("entity_references", source_id, references)
            .await
    }

    async fn commit(mut self: Box<Self>) -> Result<()> {
        if !self.written.is_empty() {
            let written = std::mem::take(&mut self.written);
            for work in self.before_commit.clone() {
                work.run(&mut self.tx, &written).await?;
            }
        }
        // A transaction nested in an enclosing one (a `Scope`: the authority gate's) leaves the
        // marker to the enclosing transaction's owner, who runs it as the last write before
        // its own commit. Running it here would hold the marker's row from the middle of that
        // transaction, which is the lock-order inversion with entity transactions (fifth
        // review V5).
        if let Some(marker) = &self.marker
            && !self.tx.is_nested()
        {
            self.tx.execute(&**marker).await?;
        }
        self.tx.commit().await
    }
}
