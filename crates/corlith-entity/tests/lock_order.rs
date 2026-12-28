//! Fiftieth review AQ12: every transaction locks the entity rows it reads or writes in the order
//! of their ids, so that a deletion and the saves around it never wait for each other in a
//! circle. The order asked for is checked on every backend; the interleavings need row locks, so
//! they run on PostgreSQL, MySQL and MariaDB (SQLite has one writer and nothing to interleave).

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use common::{Fixture, fixture, name};
use corlith_core::{Error, Identifier, Result};
use corlith_db::sea_query::{
    Expr, ExprTrait, MysqlQueryBuilder, PostgresQueryBuilder, Query, SqliteQueryBuilder,
};
use corlith_db::{Db, Dialect, Scope, Tx};
use corlith_entity::{
    DbEntityStorage, Entity, EntityData, EntityKind, EntityQuery, EntityService, EntityStorage,
    EntityTransaction, Group, Grouping, IndexedReference, NewEntity, Page, Referrer, Revision,
    RevisionMeta, Subtype, locking_statements,
};
use serde_json::{Value, json};
use uuid::Uuid;

/// One lock a transaction asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Lock {
    Shared(BTreeSet<Uuid>),
    Exclusive(BTreeSet<Uuid>),
}

/// The storage, noting every lock on entity rows it is asked for.
#[derive(Debug)]
struct Noting {
    storage: DbEntityStorage,
    locks: Arc<Mutex<Vec<Lock>>>,
}

struct NotingTransaction {
    tx: Box<dyn EntityTransaction>,
    locks: Arc<Mutex<Vec<Lock>>>,
}

impl NotingTransaction {
    fn note(&self, lock: Lock) {
        self.locks.lock().expect("lock").push(lock);
    }
}

#[async_trait]
impl EntityStorage for Noting {
    async fn load(&self, id: Uuid) -> Result<Option<Entity>> {
        self.storage.load(id).await
    }
    async fn load_many(&self, ids: &[Uuid]) -> Result<Vec<Entity>> {
        self.storage.load_many(ids).await
    }
    async fn revisions(&self, entity_id: Uuid) -> Result<Vec<Revision>> {
        self.storage.revisions(entity_id).await
    }
    async fn revision(&self, revision_id: Uuid) -> Result<Option<Revision>> {
        self.storage.revision(revision_id).await
    }
    async fn query(&self, query: &EntityQuery) -> Result<Page<Entity>> {
        self.storage.query(query).await
    }
    async fn count_referring(
        &self,
        query: &EntityQuery,
        fields: &[(Identifier, Identifier)],
        targets: &[Uuid],
    ) -> Result<BTreeMap<Uuid, u64>> {
        self.storage.count_referring(query, fields, targets).await
    }
    async fn grouped(&self, query: &EntityQuery, grouping: &Grouping) -> Result<Vec<Group>> {
        self.storage.grouped(query, grouping).await
    }
    async fn kinds(&self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, EntityKind>> {
        self.storage.kinds(ids).await
    }
    async fn references_to(&self, ids: &[Uuid]) -> Result<Vec<Referrer>> {
        self.storage.references_to(ids).await
    }
    async fn scan(&self, after: Uuid, limit: u32) -> Result<Vec<Entity>> {
        self.storage.scan(after, limit).await
    }
    async fn begin(&self) -> Result<Box<dyn EntityTransaction>> {
        Ok(Box::new(NotingTransaction {
            tx: self.storage.begin().await?,
            locks: Arc::clone(&self.locks),
        }))
    }
}

#[async_trait]
impl EntityTransaction for NotingTransaction {
    async fn lock_subtype(
        &mut self,
        entity_type: &Identifier,
        subtype: &Identifier,
    ) -> Result<Option<Value>> {
        self.tx.lock_subtype(entity_type, subtype).await
    }
    async fn lock_targets(&mut self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, EntityKind>> {
        if !ids.is_empty() {
            self.note(Lock::Shared(ids.iter().copied().collect()));
        }
        self.tx.lock_targets(ids).await
    }
    async fn translations_of(&mut self, ids: &[Uuid]) -> Result<Vec<Uuid>> {
        self.tx.translations_of(ids).await
    }
    async fn lock_for_delete(&mut self, ids: &[Uuid]) -> Result<Vec<Entity>> {
        self.note(Lock::Exclusive(ids.iter().copied().collect()));
        self.tx.lock_for_delete(ids).await
    }
    async fn insert(
        &mut self,
        entity: &Entity,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<()> {
        self.tx.insert(entity, meta, references).await
    }
    async fn update(
        &mut self,
        entity: &Entity,
        expected_revision: Uuid,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<bool> {
        self.tx
            .update(entity, expected_revision, meta, references)
            .await
    }
    async fn promote(
        &mut self,
        entity: &Entity,
        expected_revision: Uuid,
        pending: Uuid,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<bool> {
        self.tx
            .promote(entity, expected_revision, pending, meta, references)
            .await
    }
    async fn insert_pending(
        &mut self,
        revision: &Entity,
        expected_revision: Uuid,
        expected_pending: Option<Uuid>,
        meta: &RevisionMeta,
        references: &[IndexedReference],
    ) -> Result<bool> {
        self.tx
            .insert_pending(
                revision,
                expected_revision,
                expected_pending,
                meta,
                references,
            )
            .await
    }
    async fn delete(&mut self, ids: &[Uuid]) -> Result<u64> {
        self.tx.delete(ids).await
    }
    async fn references_to(&mut self, ids: &[Uuid]) -> Result<Vec<Referrer>> {
        self.tx.references_to(ids).await
    }
    async fn replace_references(
        &mut self,
        source_id: Uuid,
        references: &[IndexedReference],
    ) -> Result<()> {
        self.tx.replace_references(source_id, references).await
    }
    async fn commit(self: Box<Self>) -> Result<()> {
        self.tx.commit().await
    }
}

/// An article and a term made after it (so with a higher id) that it refers to, the reference
/// taken out when the term is deleted; and a content type `review` that can refer to both.
async fn older_referrer(f: &Fixture) -> (Entity, Entity) {
    let mut article = common::article();
    for field in &mut article.fields {
        if field.name == name("topic") {
            field.settings = json!({ "target_type": "term", "on_delete": "set_null" });
        }
    }
    let mut review = Subtype::new(name("content"), name("review"), "Review");
    for field in &article.fields {
        if [name("related"), name("topic")].contains(&field.name) {
            review = review.with_field(field.clone());
        }
    }
    f.subtypes.update(article).await.expect("article");
    f.subtypes.create(review).await.expect("review");
    let article = f.article("Refers").await;
    let term = f.create("term", "tags", "Topic", json!({})).await;
    assert!(article.id < term.id, "ids follow the time");
    let mut data = article.data();
    data.fields.insert("topic".to_owned(), json!(term.id));
    let article = f
        .entities
        .update(
            article.id,
            article.revision_id,
            data,
            RevisionMeta::default(),
        )
        .await
        .expect("refers to the term");
    (article, term)
}

fn set(ids: &[Uuid]) -> BTreeSet<Uuid> {
    ids.iter().copied().collect()
}

/// A deletion locks the rows it removes and those it rewrites in one statement, before anything
/// else; a save locks its own row before those with higher ids that it refers to.
#[corlith_db::test]
async fn rows_are_locked_in_the_order_of_their_ids(db: Db) {
    let f = fixture(db.clone()).await;
    let (article, term) = older_referrer(&f).await;
    let earlier = f.article("Earlier").await;
    let later = f.article("Later").await;
    let locks = Arc::new(Mutex::new(Vec::new()));
    let entities = EntityService::with_storage(
        Arc::new(Noting {
            storage: DbEntityStorage::new(db),
            locks: Arc::clone(&locks),
        }),
        Arc::clone(&f.hooks),
        f.subtypes.clone(),
    );
    let taken = || std::mem::take(&mut *locks.lock().expect("lock"));

    // Every row the save refers to is above it.
    let article = entities
        .update(
            article.id,
            article.revision_id,
            article.data(),
            RevisionMeta::default(),
        )
        .await
        .expect("saved");
    assert_eq!(
        taken(),
        [
            Lock::Exclusive(set(&[article.id])),
            Lock::Shared(set(&[term.id]))
        ]
    );

    // Some below, some above, and itself.
    let mut data = earlier.data();
    data.fields.insert(
        "related".to_owned(),
        json!([article.id, earlier.id, later.id]),
    );
    data.fields.insert("topic".to_owned(), json!(term.id));
    entities
        .update(
            earlier.id,
            earlier.revision_id,
            data,
            RevisionMeta::default(),
        )
        .await
        .expect("saved");
    assert_eq!(
        taken(),
        [
            Lock::Shared(set(&[article.id, term.id])),
            Lock::Exclusive(set(&[earlier.id])),
            Lock::Shared(set(&[earlier.id, later.id])),
        ]
    );

    // All below: the write of the row itself comes last anyway.
    let mut data = later.data();
    data.fields.insert("topic".to_owned(), json!(term.id));
    entities
        .update(later.id, later.revision_id, data, RevisionMeta::default())
        .await
        .expect("saved");
    assert_eq!(taken(), [Lock::Shared(set(&[term.id]))]);

    entities.delete(term.id).await.expect("deleted");
    assert_eq!(
        taken().first(),
        Some(&Lock::Exclusive(set(&[
            term.id, article.id, earlier.id, later.id
        ]))),
        "the deleted and the rewritten rows at once"
    );
    for id in [article.id, earlier.id, later.id] {
        let kept = entities.get_raw(id).await.expect("kept");
        assert!(kept.fields.get("topic").is_none_or(Value::is_null));
    }
}

/// Fifty-second review AS4: on MySQL and MariaDB rows are locked in the order they are read in, so
/// both statements name the primary key there; the others are sent no such hint.
#[test]
fn the_locking_statements_name_the_primary_key_where_the_plan_decides() {
    let ids = [Uuid::from_u128(2), Uuid::from_u128(1)];
    for statement in locking_statements(&ids) {
        let (mysql, _) = statement.build(MysqlQueryBuilder);
        assert_eq!(
            mysql.matches(" FORCE INDEX (`PRIMARY`)").count(),
            1,
            "{mysql}"
        );
        let (postgres, _) = statement.build(PostgresQueryBuilder);
        let (sqlite, _) = statement.build(SqliteQueryBuilder);
        for sql in [&mysql, &postgres, &sqlite] {
            assert!(sql.contains(" ORDER BY "), "{sql}");
        }
        for sql in [&postgres, &sqlite] {
            assert!(!sql.contains("INDEX"), "{sql}");
        }
        for sql in [&mysql, &postgres] {
            assert!(sql.contains(" FOR ") || sql.contains(" LOCK IN "), "{sql}");
        }
    }
}

/// Say that `test` was not run on this database (fifty-fifth review AV1).
fn not_here(test: &str, db: &Db) {
    corlith_db::testing::skipped(test, &format!("not on {:?}", db.dialect()));
}

/// Fifty-second review AS4: what the server makes of them. It shows that MySQL and MariaDB take
/// the hint, find the rows by the primary key and sort nothing afterwards, so that rows are met in
/// the order of their ids. It does not show that the hint was needed: with this few rows the
/// server would most likely choose the same plan by itself. That the hint is sent is what
/// [`the_locking_statements_name_the_primary_key_where_the_plan_decides`] guards. Elsewhere there
/// is nothing to check, and the run says so (fifty-fifth review AV6).
#[corlith_db::test]
async fn the_locking_statements_read_through_the_primary_key(db: Db) {
    if db.dialect() != Dialect::MySql {
        not_here("the_locking_statements_read_through_the_primary_key", &db);
        return;
    }
    let f = fixture(db.clone()).await;
    let mut ids = Vec::new();
    for at in 0..20 {
        ids.push(f.article(&format!("Article {at}")).await.id);
    }
    // All but a few of the rows there are: where a server would rather read everything.
    for asked in [&ids[..18], &ids[..3]] {
        for statement in locking_statements(asked) {
            let plan = corlith_db::testing::explain(&db, &statement)
                .await
                .expect("a plan");
            reads_through_the_primary_key(&plan);
        }
    }
}

/// That `plan` reads one table by its primary key and sorts nothing. A column that cannot be read
/// says nothing, least of all that nothing is sorted (fifty-eighth review AY6).
fn reads_through_the_primary_key(plan: &[BTreeMap<String, String>]) {
    assert_eq!(plan.len(), 1, "one table, read once: {plan:?}");
    let read = |column: &str| {
        let text = plan[0].get(column);
        text.unwrap_or_else(|| panic!("no `{column}` in {plan:?}"))
    };
    assert_eq!(read("key"), "PRIMARY", "{plan:?}");
    assert!(!read("extra").contains("filesort"), "{plan:?}");
}

/// A plan of one row with these columns.
fn plan_of(columns: &[(&str, &str)]) -> Vec<BTreeMap<String, String>> {
    let named = |(name, text): &(&str, &str)| ((*name).to_owned(), (*text).to_owned());
    vec![columns.iter().map(named).collect()]
}

/// Sixtieth review BA3: a plan without the column that would say so is no proof.
#[test]
#[should_panic(expected = "no `extra` in")]
fn a_plan_that_does_not_say_whether_it_sorts_fails() {
    reads_through_the_primary_key(&plan_of(&[("key", "PRIMARY")]));
}

#[test]
#[should_panic(expected = "no `key` in")]
fn a_plan_that_does_not_name_its_index_fails() {
    reads_through_the_primary_key(&plan_of(&[("extra", "")]));
}

#[test]
#[should_panic(expected = "filesort")]
fn a_plan_that_sorts_fails() {
    reads_through_the_primary_key(&plan_of(&[("key", "PRIMARY"), ("extra", "Using filesort")]));
}

#[test]
fn a_plan_by_the_primary_key_that_sorts_nothing_passes() {
    reads_through_the_primary_key(&plan_of(&[("key", "PRIMARY"), ("extra", "Using where")]));
}

/// How long a transaction started here is given to reach the lock it waits for.
const SETTLE: Duration = Duration::from_millis(1000);

/// `f`'s entities in a transaction of their own, where a lost deadlock is not run again but
/// answered as what it is.
async fn alone(f: &Fixture) -> (Scope, EntityService) {
    let scope = Scope::begin(&f.db).await.expect("scope");
    let storage = DbEntityStorage::new(scope.db().clone());
    let entities =
        EntityService::with_storage(Arc::new(storage), Arc::clone(&f.hooks), f.subtypes.clone());
    (scope, entities)
}

/// Delete `id` in a transaction of its own.
async fn delete_alone(f: Arc<Fixture>, id: Uuid) -> Result<()> {
    let (scope, entities) = alone(&f).await;
    entities.delete(id).await?;
    scope.commit().await
}

fn not_deadlocked<T: std::fmt::Debug>(what: &str, done: &Result<T>) {
    assert!(
        !matches!(done, Err(error) if corlith_db::is_transient(error)),
        "{what} lost a deadlock: {done:?}"
    );
}

/// Lock the configuration document of the article content type in `tx`: whoever saves or rewrites
/// an article waits for it.
async fn hold_article_type(tx: &mut Tx) {
    let held = tx
        .fetch_optional::<(String,)>(
            &Query::select()
                .column("name")
                .from("config")
                .and_where(
                    Expr::col("name").eq(Subtype::config_name(&name("content"), &name("article"))),
                )
                .lock_exclusive()
                .to_owned(),
        )
        .await
        .expect("locked");
    assert!(held.is_some(), "the content type is stored");
}

/// The review's case: a save that refers to a term and to an older article, while the term is
/// deleted and the article rewritten for it. With the article locked only when it was rewritten,
/// the save held it and waited for the term, and the deletion the other way round.
#[corlith_db::test]
async fn a_deletion_and_a_save_that_refers_to_what_it_rewrites_do_not_deadlock(db: Db) {
    if db.dialect() == Dialect::Sqlite {
        not_here(
            "a_deletion_and_a_save_that_refers_to_what_it_rewrites_do_not_deadlock",
            &db,
        );
        return;
    }
    let f = Arc::new(fixture(db.clone()).await);
    let (article, term) = older_referrer(&f).await;

    // The deletion stops after its locks, where it checks the article's content type.
    let mut holder = db.begin_write().await.expect("transaction");
    hold_article_type(&mut holder).await;
    let deletion = tokio::spawn(delete_alone(Arc::clone(&f), term.id));
    tokio::time::sleep(SETTLE).await;
    let saving = Arc::clone(&f);
    let refers = json!({ "related": [article.id], "topic": term.id });
    let save = tokio::spawn(async move {
        let (scope, entities) = alone(&saving).await;
        let Value::Object(fields) = refers else {
            return Err(Error::internal("fields are an object"));
        };
        let data = EntityData {
            fields,
            ..EntityData::new("Refers to both")
        };
        let new = NewEntity::new(name("content"), name("review"), data);
        entities.create(new, RevisionMeta::default()).await?;
        scope.commit().await
    });
    tokio::time::sleep(SETTLE).await;
    assert!(!deletion.is_finished() && !save.is_finished(), "both wait");
    holder.commit().await.expect("released");

    let deleted = deletion.await.expect("runs");
    let saved = save.await.expect("runs");
    not_deadlocked("the deletion", &deleted);
    not_deadlocked("the save", &saved);
    deleted.expect("the deletion came first");
    assert!(matches!(saved, Err(Error::Validation(_))), "{saved:?}");
}

/// The other half of the order: a save of the older article itself, which goes on referring to
/// the term. Were its own row locked only when it is written, it would hold the term and wait for
/// the article, and the deletion the other way round.
#[corlith_db::test]
async fn a_deletion_and_a_save_of_what_it_rewrites_do_not_deadlock(db: Db) {
    if db.dialect() == Dialect::Sqlite {
        not_here(
            "a_deletion_and_a_save_of_what_it_rewrites_do_not_deadlock",
            &db,
        );
        return;
    }
    let f = Arc::new(fixture(db.clone()).await);
    let (article, term) = older_referrer(&f).await;

    // Both stop at the article's row, the deletion first in the queue.
    let mut holder = db.begin_write().await.expect("transaction");
    let held = holder
        .fetch_optional::<(Uuid,)>(
            &Query::select()
                .column("id")
                .from("entities")
                .and_where(Expr::col("id").eq(article.id))
                .lock_exclusive()
                .to_owned(),
        )
        .await
        .expect("locked");
    assert!(held.is_some());
    let deletion = tokio::spawn(delete_alone(Arc::clone(&f), term.id));
    tokio::time::sleep(SETTLE).await;
    let saving = Arc::clone(&f);
    let save = tokio::spawn(async move {
        let (scope, entities) = alone(&saving).await;
        let (id, revision, data) = (article.id, article.revision_id, article.data());
        entities
            .update(id, revision, data, RevisionMeta::default())
            .await?;
        scope.commit().await
    });
    tokio::time::sleep(SETTLE).await;
    assert!(!deletion.is_finished() && !save.is_finished(), "both wait");
    holder.commit().await.expect("released");

    let deleted = deletion.await.expect("runs");
    let saved = save.await.expect("runs");
    not_deadlocked("the deletion", &deleted);
    not_deadlocked("the save", &saved);
    assert!(
        deleted.is_ok() != saved.is_ok(),
        "one came first and the other found it out: {deleted:?}, {saved:?}"
    );
}
