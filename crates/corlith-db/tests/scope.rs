//! `Scope`: one transaction shared by everything run on its handle, with savepoints for
//! nested transactions, on the backend `TEST_DATABASE_URL` selects.

use std::time::Duration;

use corlith_core::Error;
use corlith_db::schema::{Column, Migration, Step, Table, Type, Unique};
use corlith_db::sea_query::{Expr, ExprTrait, Func, Query};
use corlith_db::testing::{TestDatabase, test_database_url};
use corlith_db::{Db, Scope};

const ITEMS: Migration = Migration::new(
    "scope",
    "0001",
    &[Step::CreateTable(
        Table::new("items")
            .columns(&[
                Column::new("id", Type::Int),
                Column::new("name", Type::Text { max: Some(20) }),
            ])
            .primary_key(&["id"])
            .uniques(&[Unique::new("items_name_key", &["name"])]),
    )],
);

async fn insert(db: &Db, id: i32, name: &str) -> corlith_core::Result<u64> {
    db.execute(
        &Query::insert()
            .into_table("items")
            .columns(["id", "name"])
            .values_panic([id.into(), name.into()])
            .to_owned(),
    )
    .await
}

async fn ids(db: &Db) -> Vec<i32> {
    let rows: Vec<(i32,)> = db
        .fetch_all(
            &Query::select()
                .column("id")
                .from("items")
                .order_by("id", corlith_db::sea_query::Order::Asc)
                .to_owned(),
        )
        .await
        .expect("ids");
    rows.into_iter().map(|(id,)| id).collect()
}

#[corlith_db::test]
async fn a_scope_commits_or_rolls_back_as_a_whole(db: Db) {
    db.migrate(&[ITEMS]).await.expect("migrates");
    let scope = Scope::begin(&db).await.expect("scope");
    assert!(scope.db().is_scoped() && scope.db().sqlx_pool().is_none());
    assert_eq!(scope.backend(), db.backend());
    insert(&scope.db(), 1, "one").await.expect("insert");
    assert_eq!(ids(&scope.db()).await, [1], "visible inside");
    scope.rollback().await.expect("rollback");
    assert!(ids(&db).await.is_empty(), "nothing applied");

    let scope = Scope::begin(&db).await.expect("scope");
    let handle = scope.db();
    insert(&handle, 1, "one").await.expect("insert");
    insert(&handle, 2, "two").await.expect("insert");
    scope.commit().await.expect("commit");
    assert_eq!(ids(&db).await, [1, 2]);
    // A handle kept past the end fails instead of writing outside the transaction.
    assert!(insert(&handle, 3, "three").await.is_err());
    assert_eq!(ids(&db).await, [1, 2]);

    // Dropping a scope without committing rolls back.
    {
        let scope = Scope::begin(&db).await.expect("scope");
        insert(&scope.db(), 4, "four").await.expect("insert");
    }
    assert_eq!(ids(&db).await, [1, 2]);
}

#[corlith_db::test]
async fn nested_transactions_are_savepoints(db: Db) {
    db.migrate(&[ITEMS]).await.expect("migrates");
    let scope = Scope::begin(&db).await.expect("scope");
    let handle = scope.db();
    insert(&handle, 1, "kept").await.expect("insert");

    // A nested transaction that commits keeps its work…
    let mut nested = handle.begin_write().await.expect("savepoint");
    assert!(nested.is_nested());
    nested
        .execute(
            &Query::insert()
                .into_table("items")
                .columns(["id", "name"])
                .values_panic([2.into(), "released".into()])
                .to_owned(),
        )
        .await
        .expect("insert");
    nested.commit().await.expect("release");

    // …one that rolls back (explicitly or by being dropped) undoes only its own.
    let mut undone = handle.begin().await.expect("savepoint");
    undone
        .execute(
            &Query::insert()
                .into_table("items")
                .columns(["id", "name"])
                .values_panic([3.into(), "undone".into()])
                .to_owned(),
        )
        .await
        .expect("insert");
    undone.rollback().await.expect("rollback");
    {
        let mut dropped = handle.begin_write().await.expect("savepoint");
        dropped
            .execute(
                &Query::insert()
                    .into_table("items")
                    .columns(["id", "name"])
                    .values_panic([4.into(), "dropped".into()])
                    .to_owned(),
            )
            .await
            .expect("insert");
        // An inner savepoint goes with its outer one.
        let inner = handle.begin().await.expect("inner");
        drop(dropped);
        assert!(
            inner.commit().await.is_err(),
            "undone by the enclosing rollback"
        );
    }
    assert_eq!(ids(&handle).await, [1, 2]);
    scope.commit().await.expect("commit");
    assert_eq!(ids(&db).await, [1, 2]);
}

#[corlith_db::test]
async fn a_failed_statement_does_not_poison_the_scope(db: Db) {
    db.migrate(&[ITEMS]).await.expect("migrates");
    let scope = Scope::begin(&db).await.expect("scope");
    let handle = scope.db();
    insert(&handle, 1, "same").await.expect("insert");
    // A unique violation fails that statement only — also on Postgres, where a failed
    // statement would otherwise abort the whole transaction.
    let duplicate = insert(&handle, 2, "same").await.expect_err("duplicate");
    assert!(matches!(duplicate, Error::Conflict(_)), "{duplicate}");
    insert(&handle, 3, "other").await.expect("still usable");
    // Inside a savepoint, the failure is undone with it.
    let mut nested = handle.begin_write().await.expect("savepoint");
    let failed = nested
        .execute(
            &Query::insert()
                .into_table("items")
                .columns(["id", "name"])
                .values_panic([4.into(), "same".into()])
                .to_owned(),
        )
        .await;
    assert!(failed.is_err());
    drop(nested);
    assert!(handle.table_exists("items").await.expect("query"));
    scope.commit().await.expect("commit");
    assert_eq!(ids(&db).await, [1, 3]);
}

/// Everything in a scope runs on its one connection: with a pool of one connection, work
/// on the scope's handle never waits for a second one, and other users of the pool wait
/// until the scope ends.
#[tokio::test]
async fn a_scope_needs_exactly_one_connection() {
    let url = test_database_url().expect("a test database URL");
    let database = TestDatabase::create_sized(&url, 1).await.expect("database");
    let db = database.db();
    db.migrate(&[ITEMS]).await.expect("migrates");
    let scope = Scope::begin(&db).await.expect("scope");
    let handle = scope.db();
    let work = async {
        for id in 0..5 {
            insert(&handle, id, &format!("n{id}")).await?;
            let mut nested = handle.begin_write().await?;
            nested
                .fetch_all::<(i64,)>(
                    &Query::select()
                        .expr(Func::count(Expr::val(1)))
                        .from("items")
                        .to_owned(),
                )
                .await?;
            nested.commit().await?;
        }
        handle.table_exists("items").await
    };
    tokio::time::timeout(Duration::from_secs(10), work)
        .await
        .expect("no second connection needed")
        .expect("work");
    // The pool's only connection is the scope's, so this waits until the commit.
    let outside = tokio::spawn({
        let db = db.clone();
        async move { ids(&db).await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!outside.is_finished(), "waits for the connection");
    scope.commit().await.expect("commit");
    assert_eq!(outside.await.expect("task").len(), 5);
    drop(handle);
    database.drop_database().await.expect("dropped");
}

#[corlith_db::test]
async fn a_scope_cannot_migrate_or_nest_scopes(db: Db) {
    let scope = Scope::begin(&db).await.expect("scope");
    assert!(scope.db().migrate(&[ITEMS]).await.is_err());
    assert!(Scope::begin(&scope.db()).await.is_err());
    scope.db().close().await; // A no-op on a scoped handle.
    scope.rollback().await.expect("rollback");
}

#[tokio::test]
async fn a_watch_reports_when_every_handle_is_gone() {
    let url = test_database_url().expect("a test database URL");
    let database = TestDatabase::create(&url).await.expect("database");
    let db = database.reconnect().await.expect("a second pool");
    let watch = db.watch();
    let clone = db.clone();
    let scope = Scope::begin(&db).await.expect("scope");
    drop(db);
    drop(clone);
    assert!(watch.alive(), "the scope still holds the pool");
    scope.rollback().await.expect("rollback");
    assert!(!watch.alive(), "no handle is left");
    database.drop_database().await.expect("dropped");
}

/// The invariant of a scope whose transaction the backend rolled back on its own: after
/// the failure, a later statement either fails or runs in the same transaction, and
/// `commit` reports success only if everything reported successful is stored.
async fn commit_tells_the_truth(db: &Db, scope: Scope, earlier: i32, later: i32) {
    let handle = scope.db();
    let later_ran = insert(&handle, later, &format!("later{later}"))
        .await
        .is_ok();
    drop(handle);
    let committed = scope.commit().await.is_ok();
    let stored = ids(db).await;
    if committed {
        assert!(
            later_ran,
            "a commit after a failed statement must not hide it"
        );
        assert!(
            stored.contains(&earlier) && stored.contains(&later),
            "commit reported success, so both writes are stored: {stored:?}"
        );
    } else {
        assert!(
            !stored.contains(&earlier) && !stored.contains(&later),
            "the commit failed, so nothing of the scope is stored (no autocommit): {stored:?}"
        );
    }
}

/// Third review (Scope has no poisoned state): SQLite rolls the whole transaction back
/// when a trigger raises `ROLLBACK`; the scope must not then autocommit later statements
/// or report its commit as successful.
#[corlith_db::test]
async fn a_backend_rollback_poisons_the_scope_on_sqlite(db: Db) {
    if db.dialect() != corlith_db::Dialect::Sqlite {
        return;
    }
    db.migrate(&[ITEMS]).await.expect("migrates");
    const TRIGGER: Migration = Migration::new(
        "scope",
        "0002_rollback_trigger",
        &[Step::Raw {
            postgres: corlith_db::schema::Sql::Skip,
            mysql: corlith_db::schema::Sql::Skip,
            sqlite: corlith_db::schema::Sql::Run(
                "CREATE TRIGGER rollback_all BEFORE INSERT ON items WHEN NEW.id = 99 \
                 BEGIN SELECT RAISE(ROLLBACK, 'the whole transaction'); END",
            ),
        }],
    );
    db.migrate(&[TRIGGER]).await.expect("trigger");
    let scope = Scope::begin(&db).await.expect("scope");
    insert(&scope.db(), 1, "one").await.expect("insert");
    insert(&scope.db(), 99, "boom")
        .await
        .expect_err("the trigger rolls everything back");
    let later = insert(&scope.db(), 2, "two").await;
    assert!(
        later.is_err(),
        "no statement runs after the transaction is gone"
    );
    assert!(
        scope.commit().await.is_err(),
        "the commit does not report success"
    );
    assert!(ids(&db).await.is_empty(), "nothing was autocommitted");
}

/// The same under a real deadlock between two scopes (MySQL and MariaDB roll the
/// victim's whole transaction back; Postgres undoes the statement): whatever the backend
/// did, the victim's commit tells the truth.
#[corlith_db::test]
async fn a_deadlock_victim_never_commits_half(db: Db) {
    if db.dialect() == corlith_db::Dialect::Sqlite {
        return; // SQLite scopes hold the write lock: they cannot deadlock.
    }
    db.migrate(&[ITEMS]).await.expect("migrates");
    insert(&db, 1, "one").await.expect("row 1");
    insert(&db, 2, "two").await.expect("row 2");
    let update = |id: i32, name: &str| {
        Query::update()
            .table("items")
            .value("name", name)
            .and_where(Expr::col("id").eq(id))
            .to_owned()
    };
    let a = Scope::begin(&db).await.expect("a");
    let b = Scope::begin(&db).await.expect("b");
    insert(&a.db(), 10, "a-earlier").await.expect("a writes");
    insert(&b.db(), 20, "b-earlier").await.expect("b writes");
    a.db().execute(&update(1, "a1")).await.expect("a locks 1");
    b.db().execute(&update(2, "b2")).await.expect("b locks 2");
    let (da, db_b) = (a.db(), b.db());
    let (ua, ub) = (update(2, "a2"), update(1, "b1"));
    let mut ta = tokio::spawn(async move { da.execute(&ua).await });
    let mut tb = tokio::spawn(async move { db_b.execute(&ub).await });
    // The victim fails first; it must end its transaction before the survivor (which may
    // still wait for the victim's earlier locks) can finish.
    let first = tokio::time::timeout(Duration::from_secs(60), async {
        tokio::select! {
            outcome = &mut ta => (true, outcome.expect("joined")),
            outcome = &mut tb => (false, outcome.expect("joined")),
        }
    })
    .await
    .expect("the backend resolves the deadlock");
    let (a_first, outcome) = first;
    if outcome.is_err() {
        // The victim returned first (Postgres keeps its earlier locks until it ends).
        let (victim, survivor, rest, earlier, later) = if a_first {
            (a, b, tb, 10, 11)
        } else {
            (b, a, ta, 20, 21)
        };
        commit_tells_the_truth(&db, victim, earlier, later).await;
        rest.await
            .expect("joined")
            .expect("the survivor's update goes through");
        survivor.commit().await.expect("the survivor commits");
    } else {
        // The survivor returned first (MySQL released the victim's locks with its
        // whole transaction).
        let (victim, survivor, rest, earlier, later) = if a_first {
            (b, a, tb, 20, 21)
        } else {
            (a, b, ta, 10, 11)
        };
        let failed = rest.await.expect("joined");
        assert!(failed.is_err(), "one side is the deadlock victim");
        survivor.commit().await.expect("the survivor commits");
        commit_tells_the_truth(&db, victim, earlier, later).await;
    }
}

/// What is to be done after a commit waits for the commit others can see, that of the scope for a
/// transaction in one, and is not done after a rollback.
#[corlith_db::test]
async fn what_follows_a_commit_waits_for_it(db: Db) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    db.migrate(&[ITEMS]).await.expect("migrates");
    let done = Arc::new(AtomicU32::new(0));
    let count = || {
        let done = Arc::clone(&done);
        move || {
            done.fetch_add(1, Ordering::SeqCst);
        }
    };
    let so_far = || done.load(Ordering::SeqCst);

    let mut tx = db.begin_write().await.expect("begins");
    tx.after_commit(count());
    tx.rollback().await.expect("rolls back");
    let mut tx = db.begin_write().await.expect("begins");
    tx.after_commit(count());
    assert_eq!(so_far(), 0);
    tx.commit().await.expect("commits");
    assert_eq!(so_far(), 1);

    for commits in [false, true] {
        let scope = Scope::begin(&db).await.expect("a scope");
        let mut inner = scope.db().begin_write().await.expect("a savepoint");
        inner.after_commit(count());
        inner.commit().await.expect("released");
        let mut undone = scope.db().begin_write().await.expect("a savepoint");
        undone.after_commit(count());
        undone.rollback().await.expect("undone");
        assert_eq!(so_far(), 1, "nobody else sees it yet");
        if commits {
            scope.commit().await.expect("commits");
        } else {
            scope.rollback().await.expect("rolls back");
        }
    }
    assert_eq!(so_far(), 2);
}
