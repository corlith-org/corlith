//! Thirty-fourth review AA5: a save that loses a real lock conflict — the database aborts it
//! as a deadlock (SQLSTATE `40P01` on PostgreSQL, 1213 on MySQL and MariaDB) — is run again
//! and succeeds, and what runs outside its transaction (the save's hooks) runs once. The
//! deadlock is made inside the save's own transaction, by work it runs before committing, with
//! a second transaction locking two configuration rows in the other order. SQLite has one
//! writer and no deadlock: these tests only check there that the save succeeds once. A deletion
//! is held to the same (forty-ninth review AP6), and one that never stops losing is a conflict.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use common::{fixture, name};
use corlith_core::{Error, HookBus, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Db, Dialect, Tx};
use corlith_entity::{
    BeforeCommit, ConfigStore, DbEntityStorage, EntityData, EntityHook, EntityService, KvStore,
    NamedValues, NewEntity, RevisionMeta, Written,
};
use serde_json::{Value, json};
use tokio::sync::Notify;
use uuid::Uuid;

/// Work run in a write transaction that loses a deadlock the first time it runs.
#[derive(Debug)]
struct DeadlockOnce {
    db: Db,
    runs: AtomicU32,
}

impl DeadlockOnce {
    fn new(db: Db) -> Arc<Self> {
        Arc::new(Self {
            db,
            runs: AtomicU32::new(0),
        })
    }

    fn runs(&self) -> u32 {
        self.runs.load(Ordering::SeqCst)
    }

    /// The first time: lock `probe.a` in `tx`, let another transaction lock `probe.b` (after
    /// it wrote many rows, so that MySQL's deadlock detection picks this lighter one), then ask
    /// for `probe.b` while the other asks for `probe.a`. This transaction waits first, so
    /// PostgreSQL's detection (after `deadlock_timeout`) aborts it too.
    async fn lose(&self, tx: &mut Tx) -> Result<()> {
        if self.runs.fetch_add(1, Ordering::SeqCst) > 0 || self.db.dialect() == Dialect::Sqlite {
            return Ok(());
        }
        tx.execute(&touch("probe.a")).await?;
        let other_has_b = Arc::new(Notify::new());
        let other = {
            let (db, other_has_b) = (self.db.clone(), Arc::clone(&other_has_b));
            tokio::spawn(async move {
                let mut tx = db.begin_write().await?;
                for n in 0..200 {
                    tx.execute(&touch(&format!("probe.position{n}"))).await?;
                }
                tx.execute(&touch("probe.b")).await?;
                other_has_b.notify_one();
                tokio::time::sleep(Duration::from_millis(300)).await;
                tx.execute(&touch("probe.a")).await?;
                tx.commit().await
            })
        };
        other_has_b.notified().await;
        let lost = tx.execute(&touch("probe.b")).await;
        // The other transaction finishes once this one is rolled back by the caller; it is not
        // waited for here (it waits for this transaction's locks).
        drop(other);
        lost.map(drop)
    }
}

fn touch(name: &str) -> corlith_db::sea_query::UpdateStatement {
    Query::update()
        .table("config")
        .value(
            "data",
            Expr::val(json!({ "touched": Uuid::now_v7().to_string() })),
        )
        .and_where(Expr::col("name").eq(name))
        .to_owned()
}

#[async_trait]
impl BeforeCommit for DeadlockOnce {
    async fn run(&self, tx: &mut Tx, _written: &[Written]) -> Result<()> {
        self.lose(tx).await
    }
}

#[async_trait]
impl NamedValues for DeadlockOnce {
    fn named(&self, _data: &Value) -> Vec<Uuid> {
        Vec::new()
    }

    async fn record(&self, tx: &mut Tx, _holder: &str, _named: &[Uuid]) -> Result<()> {
        self.lose(tx).await
    }
}

/// The configuration rows the deadlock locks.
async fn probes(config: &ConfigStore) {
    for n in 0..200 {
        config
            .set(&format!("probe.position{n}"), &json!({}))
            .await
            .expect("position");
    }
    for probe in ["probe.a", "probe.b"] {
        config.set(probe, &json!({})).await.expect("probe");
    }
}

fn counter(hooks: &HookBus, hook: &str) -> Arc<AtomicU32> {
    let count = Arc::new(AtomicU32::new(0));
    let sink = Arc::clone(&count);
    hooks.register(
        hook,
        "counter",
        0,
        corlith_core::handler_fn(move |payload: Value| {
            let sink = Arc::clone(&sink);
            async move {
                sink.fetch_add(1, Ordering::SeqCst);
                Ok(payload)
            }
        }),
    );
    count
}

/// AA5: an entity save whose transaction loses a deadlock is run again and succeeds; its
/// hooks before and after the transaction run once, and one entity and one revision exist.
#[corlith_db::test]
async fn aa5_an_entity_save_that_loses_a_deadlock_is_run_again_with_its_hooks_once(db: Db) {
    let f = fixture(db.clone()).await;
    probes(&f.config).await;
    let deadlock = DeadlockOnce::new(db.clone());
    let storage = DbEntityStorage::new(db.clone())
        .with_before_commit(Arc::clone(&deadlock) as Arc<dyn BeforeCommit>);
    let entities =
        EntityService::with_storage(Arc::new(storage), Arc::clone(&f.hooks), f.subtypes.clone());
    let counts: Vec<(&str, Arc<AtomicU32>)> = [
        EntityHook::BeforeSave,
        EntityHook::Validate,
        EntityHook::Inserted,
        EntityHook::Saved,
    ]
    .into_iter()
    .map(|hook| (hook.name(), counter(&f.hooks, hook.name())))
    .collect();
    let entity = entities
        .create(
            NewEntity::new(
                name("content"),
                name("article"),
                EntityData::new("saved").field("body", json!("b")),
            ),
            RevisionMeta::new(Some(Uuid::now_v7()), "first"),
        )
        .await
        .expect("the save succeeds");
    let expected_runs = if db.dialect() == Dialect::Sqlite {
        1
    } else {
        2
    };
    assert_eq!(
        deadlock.runs(),
        expected_runs,
        "the transaction ran again after losing the deadlock"
    );
    for (hook, count) in counts {
        assert_eq!(count.load(Ordering::SeqCst), 1, "{hook} ran once");
    }
    assert_eq!(
        common::count(&db, "entities", Some(Expr::col("id").eq(entity.id))).await,
        1
    );
    assert_eq!(
        common::count(
            &db,
            "entity_revisions",
            Some(Expr::col("entity_id").eq(entity.id))
        )
        .await,
        1
    );
}

/// AA5: a configuration document and a key/value entry whose writes lose a deadlock (in the
/// recording of what they name) are written again and stored.
#[corlith_db::test]
async fn aa5_configuration_and_key_value_saves_that_lose_a_deadlock_are_run_again(db: Db) {
    let f = fixture(db.clone()).await;
    probes(&f.config).await;
    let expected_runs = if db.dialect() == Dialect::Sqlite {
        1
    } else {
        2
    };

    let config = ConfigStore::new(db.clone());
    let deadlock = DeadlockOnce::new(db.clone());
    config.watch(Arc::clone(&deadlock) as Arc<dyn NamedValues>);
    config
        .set("retried.document", &json!({ "kept": true }))
        .await
        .expect("the document is stored");
    assert_eq!(deadlock.runs(), expected_runs, "configuration");
    assert_eq!(
        config.get("retried.document").await.expect("read"),
        Some(json!({ "kept": true }))
    );

    let kv = KvStore::new(db.clone());
    let deadlock = DeadlockOnce::new(db.clone());
    kv.watch(Arc::clone(&deadlock) as Arc<dyn NamedValues>);
    let namespace = kv.namespace(name("retried"));
    namespace
        .set("entry", &json!(42))
        .await
        .expect("the entry is stored");
    assert_eq!(deadlock.runs(), expected_runs, "key/value");
    assert_eq!(namespace.get("entry").await.expect("read"), Some(json!(42)));
}

/// `f`'s entities, with `work` run before each commit.
fn with_work(f: &common::Fixture, work: Arc<dyn BeforeCommit>) -> EntityService {
    let storage = DbEntityStorage::new(f.db.clone()).with_before_commit(work);
    EntityService::with_storage(Arc::new(storage), Arc::clone(&f.hooks), f.subtypes.clone())
}

/// An article that refers to a term: the term, and the article that a deletion of it rewrites.
async fn referring(f: &common::Fixture) -> (Uuid, Uuid) {
    let mut article = common::article();
    for field in &mut article.fields {
        if field.name == name("topic") {
            field.settings = json!({ "target_type": "term", "on_delete": "set_null" });
        }
    }
    f.subtypes.update(article).await.expect("subtype");
    let term = f.create("term", "tags", "Gone", json!({})).await;
    let article = f
        .create(
            "content",
            "article",
            "Stays",
            json!({ "body": "b", "topic": term.id }),
        )
        .await;
    (term.id, article.id)
}

/// Forty-ninth review AP6: a deletion whose transaction loses a deadlock was a storage error;
/// it is run again and succeeds, its hooks once, what it rewrites saved once.
#[corlith_db::test]
async fn ap6_a_deletion_that_loses_a_deadlock_is_run_again_with_its_hooks_once(db: Db) {
    let f = fixture(db.clone()).await;
    probes(&f.config).await;
    let (term, article) = referring(&f).await;
    let deadlock = DeadlockOnce::new(db.clone());
    let entities = with_work(&f, Arc::clone(&deadlock) as Arc<dyn BeforeCommit>);
    let counts: Vec<(&str, Arc<AtomicU32>)> = [
        EntityHook::BeforeDelete,
        EntityHook::Deleted,
        EntityHook::Updated,
    ]
    .into_iter()
    .map(|hook| (hook.name(), counter(&f.hooks, hook.name())))
    .collect();
    entities.delete(term).await.expect("deleted");
    let expected_runs = if db.dialect() == Dialect::Sqlite {
        1
    } else {
        2
    };
    assert_eq!(deadlock.runs(), expected_runs, "the transaction ran again");
    for (hook, count) in counts {
        assert_eq!(count.load(Ordering::SeqCst), 1, "{hook} ran once");
    }
    assert!(matches!(
        entities.get_raw(term).await,
        Err(Error::NotFound(_))
    ));
    let revisions = common::count(
        &db,
        "entity_revisions",
        Some(Expr::col("entity_id").eq(article)),
    )
    .await;
    assert_eq!(revisions, 2, "made, and rewritten once");
}

/// Work that always loses: the error of a deadlock, as `corlith_db::map_error` words it.
#[derive(Debug, Default)]
struct AlwaysLost(AtomicU32);

#[async_trait]
impl BeforeCommit for AlwaysLost {
    async fn run(&self, _tx: &mut Tx, _written: &[Written]) -> Result<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let lost = Error::storage("the transaction lost a lock conflict: made by a test");
        assert!(corlith_db::is_transient(&lost), "worded as the real one");
        Err(lost)
    }
}

/// Forty-ninth review AP6: a deletion that loses every time is a conflict its caller may try
/// again, after a bounded number of runs, with nothing deleted. In a transaction of the caller's
/// it is not run again and the error stays a lost lock, for the caller to run it all again.
#[corlith_db::test]
async fn ap6_a_deletion_that_keeps_losing_is_a_conflict_with_nothing_deleted(db: Db) {
    let f = fixture(db.clone()).await;
    let (term, article) = referring(&f).await;
    let lost = Arc::new(AlwaysLost::default());
    let entities = with_work(&f, Arc::clone(&lost) as Arc<dyn BeforeCommit>);
    let refused = entities.delete(term).await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    let runs = lost.0.load(Ordering::SeqCst);
    assert!((2..=10).contains(&runs), "{runs} runs");
    let scope = corlith_db::Scope::begin(&db).await.expect("scope");
    let scoped = DbEntityStorage::new(scope.db().clone())
        .with_before_commit(Arc::clone(&lost) as Arc<dyn BeforeCommit>);
    let refused =
        EntityService::with_storage(Arc::new(scoped), Arc::clone(&f.hooks), f.subtypes.clone())
            .delete(term)
            .await;
    assert!(
        matches!(&refused, Err(error) if corlith_db::is_transient(error)),
        "{refused:?}"
    );
    assert_eq!(lost.0.load(Ordering::SeqCst), runs + 1, "run once");
    drop(scope);
    let kept = entities.get_raw(article).await.expect("the article");
    assert_eq!(kept.fields["topic"], json!(term));
    assert!(entities.get_raw(term).await.is_ok());
}
