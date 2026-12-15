//! `Db::migrate` on the backend `TEST_DATABASE_URL` selects: ordering, idempotence,
//! locking, failure behaviour and every DSL feature executed for real.

use std::time::Duration;

use corlith_core::Error;
use corlith_db::schema::{
    Check, Column, ColumnDefault, ForeignKey, Index, Migration, OnDelete, Sql, Step, Table, Type,
    Unique,
};
use corlith_db::sea_query::{Expr, ExprTrait, Query, Value};
use corlith_db::{Backend, Db, LEDGER, SqlxPool, Timestamp};
use uuid::Uuid;

const DEMO: Table = Table::new("demo")
    .columns(&[
        Column::new("id", Type::Int),
        Column::new("parent", Type::Int).nullable(),
    ])
    .primary_key(&["id"])
    .foreign_keys(&[ForeignKey::new(
        "demo_parent_fkey",
        &["parent"],
        "demo",
        &["id"],
    )]);

const CREATE: Migration = Migration::new(
    "demo",
    "0001_create",
    &[
        Step::CreateTable(DEMO),
        Step::CreateIndex(Index::new("demo_parent_idx", "demo", &["parent"])),
    ],
);
const ALTER: Migration = Migration::new(
    "demo",
    "0002_alter",
    &[Step::AddColumn {
        table: "demo",
        column: Column::new("label", Type::Text { max: Some(50) }).nullable(),
    }],
);
const OTHER: Table = Table::new("other")
    .columns(&[Column::new("id", Type::Int)])
    .primary_key(&["id"]);
const BROKEN: Migration = Migration::new(
    "demo",
    "0003_more",
    &[
        Step::CreateTable(OTHER),
        Step::Raw {
            postgres: Sql::Run("SELECT nonsense FROM nowhere"),
            mysql: Sql::Run("SELECT nonsense FROM nowhere"),
            sqlite: Sql::Run("SELECT nonsense FROM nowhere"),
        },
    ],
);
/// The same migration with its failing step corrected.
const FIXED: Migration = Migration::new(
    "demo",
    "0003_more",
    &[
        Step::CreateTable(OTHER),
        Step::CreateIndex(Index::new("demo_label_idx", "demo", &["label"])),
    ],
);

fn names(list: &[Migration]) -> Vec<&'static str> {
    list.iter().map(|m| m.name).collect()
}

#[corlith_db::test]
async fn applies_each_migration_once_in_order(db: Db) {
    assert!(db.applied().await.expect("empty").is_empty());
    assert!(db.applied_steps().await.expect("empty").is_empty());
    assert_eq!(db.migrate(&[CREATE]).await.expect("first run"), 1);
    assert_eq!(
        names(&db.apply(&[CREATE, ALTER]).await.expect("second run")),
        ["0002_alter"]
    );
    assert!(db.apply(&[CREATE, ALTER]).await.expect("no-op").is_empty());
    assert_eq!(
        db.applied().await.expect("applied"),
        [
            ("demo".to_owned(), "0001_create".to_owned()),
            ("demo".to_owned(), "0002_alter".to_owned())
        ]
    );
    let steps: Vec<(String, i32)> = db
        .applied_steps()
        .await
        .expect("steps")
        .into_iter()
        .map(|(_, name, step)| (name, step))
        .collect();
    assert_eq!(
        steps,
        [
            ("0001_create".to_owned(), 1),
            ("0001_create".to_owned(), 2),
            ("0002_alter".to_owned(), 1)
        ]
    );
    // The schema is live, including the added column.
    db.execute(
        &Query::insert()
            .into_table("demo")
            .columns(["id", "label"])
            .values_panic([1.into(), "x".into()])
            .to_owned(),
    )
    .await
    .expect("insert");
    let (applied_at,): (Timestamp,) = db
        .fetch_one(&Query::select().column("applied_at").from(LEDGER).to_owned())
        .await
        .expect("ledger row");
    assert!(applied_at <= Timestamp::now());
}

#[corlith_db::test]
async fn concurrent_runs_do_not_double_apply(db: Db) {
    let (a, b, c) = tokio::join!(
        db.migrate(&[CREATE, ALTER]),
        db.migrate(&[CREATE, ALTER]),
        db.migrate(&[CREATE, ALTER])
    );
    assert_eq!(a.expect("a") + b.expect("b") + c.expect("c"), 2);
    assert_eq!(db.applied_steps().await.expect("steps").len(), 3);
}

#[corlith_db::test]
async fn a_running_migration_blocks_other_starters(db: Db) {
    // Hold the same lock the migrator takes, from another session.
    let release = hold_migration_lock(&db).await;
    let starter = {
        let db = db.clone();
        tokio::spawn(async move { db.migrate(&[CREATE]).await })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!starter.is_finished(), "waits for the lock");
    release.send(()).expect("holder alive");
    assert_eq!(starter.await.expect("task").expect("migrates"), 1);
}

/// Take the migration lock on a separate connection until the returned sender fires.
async fn hold_migration_lock(db: &Db) -> tokio::sync::oneshot::Sender<()> {
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let (held, is_held) = tokio::sync::oneshot::channel::<()>();
    let db = db.clone();
    tokio::spawn(async move {
        match db.sqlx_pool().expect("a pool") {
            SqlxPool::Postgres(pool) => {
                let mut conn = pool.acquire().await.expect("conn");
                sqlx::query("SELECT pg_advisory_lock($1)")
                    .bind(0x43_4F_52_4C_49_54_48_21_i64)
                    .execute(&mut *conn)
                    .await
                    .expect("lock");
                held.send(()).expect("test alive");
                let _ = released.await;
                sqlx::query("SELECT pg_advisory_unlock($1)")
                    .bind(0x43_4F_52_4C_49_54_48_21_i64)
                    .execute(&mut *conn)
                    .await
                    .expect("unlock");
            }
            SqlxPool::MySql(pool) => {
                let mut conn = pool.acquire().await.expect("conn");
                let (got,): (i64,) = sqlx::query_as(
                    "SELECT GET_LOCK(CONCAT('corlith_migrate_', MD5(DATABASE())), 5)",
                )
                .fetch_one(&mut *conn)
                .await
                .expect("lock");
                assert_eq!(got, 1);
                held.send(()).expect("test alive");
                let _ = released.await;
                sqlx::query("SELECT RELEASE_LOCK(CONCAT('corlith_migrate_', MD5(DATABASE())))")
                    .execute(&mut *conn)
                    .await
                    .expect("unlock");
            }
            SqlxPool::Sqlite(_) => {
                let tx = db.begin_write().await.expect("write lock");
                held.send(()).expect("test alive");
                let _ = released.await;
                tx.rollback().await.expect("release");
            }
        }
    });
    is_held.await.expect("lock taken");
    release
}

#[corlith_db::test]
async fn a_failing_migration_rolls_back_or_resumes_per_backend(db: Db) {
    let error = db.migrate(&[CREATE, BROKEN]).await.expect_err("must fail");
    assert!(
        matches!(&error, Error::Storage(m) if m.contains("demo/0003_more step 2 failed")),
        "{error:?}"
    );
    match db.backend() {
        Backend::Postgres | Backend::Sqlite => {
            // Atomic: nothing from the run survived, not even the ledger.
            for table in ["demo", "other", LEDGER] {
                assert!(!db.table_exists(table).await.expect("query"), "{table}");
            }
            assert_eq!(db.migrate(&[CREATE, ALTER, FIXED]).await.expect("rerun"), 3);
        }
        Backend::MySql | Backend::MariaDb => {
            // Resumable: the steps before the failure stay applied and recorded.
            for table in ["demo", "other", LEDGER] {
                assert!(db.table_exists(table).await.expect("query"), "{table}");
            }
            let steps: Vec<(String, i32)> = db
                .applied_steps()
                .await
                .expect("steps")
                .into_iter()
                .map(|(_, name, step)| (name, step))
                .collect();
            assert_eq!(
                steps,
                [
                    ("0001_create".to_owned(), 1),
                    ("0001_create".to_owned(), 2),
                    ("0003_more".to_owned(), 1)
                ]
            );
            // The next run starts at the first unrecorded step: re-running step 1 would
            // fail because `other` exists. (The corrected step 2 needs `label`, so ALTER
            // comes first.)
            assert_eq!(
                names(&db.apply(&[CREATE, ALTER, FIXED]).await.expect("resume")),
                ["0002_alter", "0003_more"]
            );
        }
    }
    assert!(db.table_exists("other").await.expect("query"));
}

#[corlith_db::test]
async fn invalid_definitions_fail_before_anything_runs(db: Db) {
    const BAD: Migration = Migration::new(
        "demo",
        "0002_bad",
        &[Step::CreateIndex(Index::new("BadName", "demo", &["id"]))],
    );
    let error = db.migrate(&[CREATE, BAD]).await.expect_err("invalid");
    assert!(
        matches!(&error, Error::Config(m) if m.contains("demo/0002_bad step 1")),
        "{error:?}"
    );
    assert!(!db.table_exists(LEDGER).await.expect("query"));
    assert!(!db.table_exists("demo").await.expect("query"));
}

#[corlith_db::test]
async fn escape_hatch_steps_run_or_skip_per_dialect(db: Db) {
    const RAW: Migration = Migration::new(
        "demo",
        "0002_raw",
        &[
            Step::Raw {
                postgres: Sql::Run("CREATE TABLE only_here (id INT)"),
                mysql: Sql::Skip,
                sqlite: Sql::Run("CREATE TABLE only_here (id INT)"),
            },
            Step::Raw {
                postgres: Sql::Run("INSERT INTO demo (id) VALUES (10)"),
                mysql: Sql::Run("INSERT INTO demo (id) VALUES (10)"),
                sqlite: Sql::Run("INSERT INTO demo (id) VALUES (10)"),
            },
        ],
    );
    db.migrate(&[CREATE, RAW]).await.expect("migrates");
    assert_eq!(
        db.table_exists("only_here").await.expect("query"),
        db.backend() != Backend::MySql && db.backend() != Backend::MariaDb
    );
    // A skipped step is recorded too, so it is never retried.
    assert_eq!(db.applied_steps().await.expect("steps").len(), 4);
    let (id,): (i32,) = db
        .fetch_one(&Query::select().column("id").from("demo").to_owned())
        .await
        .expect("data step ran");
    assert_eq!(id, 10);
}

/// MySQL / MariaDB: a crash between a DDL step and its ledger row leaves an intent row.
/// The next run finds the step's effect in the schema and records it instead of failing
/// on the repeated DDL; an intent whose effect is absent is simply run again; an
/// interrupted raw step stops the run with instructions. (Other backends run migrations
/// in one transaction, so there is nothing to recover.)
#[corlith_db::test]
async fn mysql_recovers_a_ddl_step_interrupted_before_its_ledger_row(db: Db) {
    let Some(SqlxPool::MySql(pool)) = db.sqlx_pool() else {
        return;
    };
    // Step 1 of CREATE ran and step 2 (the index) took effect, but the process died
    // before step 2's ledger row: simulate it by hand.
    db.migrate(&[Migration::new(
        CREATE.provider,
        CREATE.name,
        &CREATE.steps[..1],
    )])
    .await
    .expect("step 1");
    sqlx::query("CREATE INDEX demo_parent_idx ON demo (parent)")
        .execute(pool)
        .await
        .expect("the interrupted DDL");
    let intent = |step: i32| {
        sqlx::query(
            "INSERT INTO migration_intents (provider, name, step, started_at) \
             VALUES ('demo', ?, ?, UTC_TIMESTAMP(6))",
        )
        .bind(if step == 2 {
            "0001_create"
        } else {
            "0002_alter"
        })
        .bind(if step == 2 { 2 } else { 1 })
        .execute(pool)
    };
    intent(2).await.expect("intent of the index step");
    // ALTER's step was also started, but its DDL never ran.
    intent(1).await.expect("intent of the alter step");
    assert_eq!(db.migrate(&[CREATE, ALTER]).await.expect("resumes"), 2);
    let steps = db.applied_steps().await.expect("steps");
    assert_eq!(steps.len(), 3, "{steps:?}");
    let (left,): (i64,) = sqlx::query_as("SELECT count(*) FROM migration_intents")
        .fetch_one(pool)
        .await
        .expect("intents");
    assert_eq!(left, 0);
    // The alter step really ran.
    db.execute(
        &Query::insert()
            .into_table("demo")
            .columns(["id", "label"])
            .values_panic([1.into(), "x".into()])
            .to_owned(),
    )
    .await
    .expect("column added");

    // An interrupted raw step cannot be checked: the run stops and says what to do.
    sqlx::query(
        "INSERT INTO migration_intents (provider, name, step, started_at) \
         VALUES ('demo', '0003_more', 2, UTC_TIMESTAMP(6))",
    )
    .execute(pool)
    .await
    .expect("raw intent");
    let error = db
        .migrate(&[CREATE, ALTER, BROKEN])
        .await
        .expect_err("stops");
    assert!(
        error.to_string().contains("was interrupted") && error.to_string().contains("raw SQL"),
        "{error}"
    );
}

/// Text keys compare exactly on every backend: `a` and `a ` are different values (the
/// MySQL/MariaDB columns use a NO PAD binary collation, not the PAD SPACE `utf8mb4_bin`).
#[corlith_db::test]
async fn trailing_spaces_are_significant_on_every_backend(db: Db) {
    const KEYS: Migration = Migration::new(
        "pad",
        "0001",
        &[Step::CreateTable(
            Table::new("pad_keys")
                .columns(&[Column::new("k", Type::Text { max: Some(20) })])
                .primary_key(&["k"]),
        )],
    );
    db.migrate(&[KEYS]).await.expect("migrates");
    for key in ["a", "a ", "a  "] {
        db.execute(
            &Query::insert()
                .into_table("pad_keys")
                .columns(["k"])
                .values_panic([key.into()])
                .to_owned(),
        )
        .await
        .unwrap_or_else(|error| panic!("{key:?} is a distinct key: {error}"));
    }
    let matched: Vec<(String,)> = db
        .fetch_all(
            &Query::select()
                .column("k")
                .from("pad_keys")
                .and_where(Expr::col("k").eq("a"))
                .to_owned(),
        )
        .await
        .expect("select");
    assert_eq!(matched, [("a".to_owned(),)]);
}

/// Every DSL feature, created and exercised on a real database.
const FULL: Migration = Migration::new(
    "full",
    "0001_everything",
    &[
        Step::CreateTable(
            Table::new("owners")
                .columns(&[
                    Column::new("id", Type::Uuid),
                    Column::new("handle", Type::Text { max: Some(20) }),
                    Column::new("bio", Type::Text { max: None }).nullable(),
                    Column::new("active", Type::Bool).default(ColumnDefault::Bool(false)),
                    Column::new("level", Type::Int).default(ColumnDefault::Int(0)),
                    Column::new("big", Type::BigInt)
                        .default(ColumnDefault::Int(9_007_199_254_740_993)),
                    Column::new("prefs", Type::Json).default(ColumnDefault::Json("{\"a\": 1}")),
                    Column::new("seen", Type::Timestamp).nullable(),
                    Column::new("motto", Type::Text { max: None })
                        .default(ColumnDefault::Text("back\\slash 'quoted'")),
                ])
                .primary_key(&["id"])
                .uniques(&[Unique::new("owners_handle_key", &["handle"])])
                .checks(&[Check::new("owners_level_check", "level >= 0")]),
        ),
        Step::CreateTable(
            Table::new("pets")
                .columns(&[
                    Column::new("owner", Type::Uuid),
                    Column::new("n", Type::Int),
                    Column::new("keeper", Type::Uuid).nullable(),
                    Column::new("vet", Type::Text { max: Some(20) }).nullable(),
                ])
                .primary_key(&["owner", "n"])
                .foreign_keys(&[
                    ForeignKey::new("pets_owner_fkey", &["owner"], "owners", &["id"])
                        .on_delete(OnDelete::Cascade),
                    ForeignKey::new("pets_keeper_fkey", &["keeper"], "owners", &["id"])
                        .on_delete(OnDelete::SetNull),
                    ForeignKey::new("pets_vet_fkey", &["vet"], "owners", &["handle"])
                        .on_delete(OnDelete::Restrict),
                ]),
        ),
        Step::CreateIndex(Index::new("pets_keeper_idx", "pets", &["keeper", "n"])),
        Step::CreateIndex(Index::new("owners_seen_idx", "owners", &["seen"]).unique()),
        Step::AddColumn {
            table: "owners",
            column: Column::new("score", Type::BigInt).default(ColumnDefault::Int(5)),
        },
        Step::DropIndex {
            table: "owners",
            name: "owners_seen_idx",
        },
        Step::CreateTable(Table::new("scratch").columns(&[Column::new("x", Type::Int)])),
        Step::DropTable("scratch"),
    ],
);

fn owner(id: Uuid, handle: &str) -> corlith_db::sea_query::InsertStatement {
    Query::insert()
        .into_table("owners")
        .columns(["id", "handle"])
        .values_panic([id.into(), handle.into()])
        .to_owned()
}

#[corlith_db::test]
async fn every_dsl_feature_runs_and_behaves_the_same(db: Db) {
    db.migrate(&[FULL]).await.expect("migrates");
    assert!(!db.table_exists("scratch").await.expect("query"));

    let (alice, bob) = (Uuid::now_v7(), Uuid::now_v7());
    db.execute(&owner(alice, "alice")).await.expect("alice");
    db.execute(&owner(bob, "bob")).await.expect("bob");
    type Defaults = (
        bool,
        i32,
        i64,
        serde_json::Value,
        Option<Timestamp>,
        String,
        i64,
    );
    let defaults: Defaults = db
        .fetch_one(
            &Query::select()
                .columns(["active", "level", "big", "prefs", "seen", "motto", "score"])
                .from("owners")
                .and_where(Expr::col("id").eq(alice))
                .to_owned(),
        )
        .await
        .expect("defaults");
    assert_eq!(
        defaults,
        (
            false,
            0,
            9_007_199_254_740_993,
            serde_json::json!({"a": 1}),
            None,
            "back\\slash 'quoted'".to_owned(),
            5
        )
    );

    let pet = |n: i32, keeper: Option<Uuid>, vet: Option<&str>| {
        Query::insert()
            .into_table("pets")
            .columns(["owner", "n", "keeper", "vet"])
            .values_panic([
                alice.into(),
                n.into(),
                keeper.into(),
                vet.map(str::to_owned).into(),
            ])
            .to_owned()
    };
    db.execute(&pet(1, Some(bob), None)).await.expect("pet 1");
    db.execute(&pet(2, None, Some("bob"))).await.expect("pet 2");
    let delete = |id: Uuid| {
        Query::delete()
            .from_table("owners")
            .and_where(Expr::col("id").eq(id))
            .to_owned()
    };
    // RESTRICT: bob is pet 2's vet.
    let restricted = db.execute(&delete(bob)).await;
    assert!(
        matches!(restricted, Err(Error::Conflict(_))),
        "{restricted:?}"
    );
    db.execute(
        &Query::update()
            .table("pets")
            .value("vet", Value::String(None))
            .to_owned(),
    )
    .await
    .expect("clear vet");
    // SET NULL: deleting bob clears pet 1's keeper.
    db.execute(&delete(bob)).await.expect("delete bob");
    let (keeper,): (Option<Uuid>,) = db
        .fetch_one(
            &Query::select()
                .column("keeper")
                .from("pets")
                .and_where(Expr::col("n").eq(1))
                .to_owned(),
        )
        .await
        .expect("keeper");
    assert_eq!(keeper, None);
    // CASCADE: deleting alice removes her pets.
    db.execute(&delete(alice)).await.expect("delete alice");
    let (pets,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Expr::col("n").count())
                .from("pets")
                .to_owned(),
        )
        .await
        .expect("count");
    assert_eq!(pets, 0);

    // The same values are rejected everywhere: too long, bad JSON, failed CHECK.
    let carol = Uuid::now_v7();
    let too_long = db.execute(&owner(carol, &"x".repeat(21))).await;
    assert!(matches!(too_long, Err(Error::Storage(_))), "{too_long:?}");
    db.execute(&owner(carol, "carol")).await.expect("carol");
    let set = |column: &'static str, value: Value| {
        Query::update()
            .table("owners")
            .value(column, value)
            .and_where(Expr::col("id").eq(carol))
            .to_owned()
    };
    let bad_json = db.execute(&set("prefs", "not json".into())).await;
    assert!(matches!(bad_json, Err(Error::Storage(_))), "{bad_json:?}");
    let negative = db.execute(&set("level", (-1).into())).await;
    assert!(matches!(negative, Err(Error::Storage(_))), "{negative:?}");
    // The dropped unique index no longer applies; the added column is writable.
    let now = Timestamp::now();
    db.execute(&set("seen", now.into())).await.expect("seen");
    db.execute(&owner(Uuid::now_v7(), "dave"))
        .await
        .expect("dave");
    db.execute(
        &Query::update()
            .table("owners")
            .value("seen", now)
            .value("score", 6)
            .to_owned(),
    )
    .await
    .expect("same instant twice");
}

/// What the MySQL migrator relies on: `GET_LOCK` belongs to the session that took it, holds
/// across its later statements (including DDL, which commits), and is freed when that
/// session ends.
#[corlith_db::test]
async fn mysql_named_locks_are_session_scoped(db: Db) {
    let Some(SqlxPool::MySql(pool)) = db.sqlx_pool() else {
        return;
    };
    const NAME: &str = "corlith_test_session_lock";
    let mut holder = pool.acquire().await.expect("holder").detach();
    let mut other = pool.acquire().await.expect("other");
    let lock = |wait: i64| {
        sqlx::query_as::<_, (Option<i64>,)>("SELECT GET_LOCK(?, ?)")
            .bind(NAME)
            .bind(wait)
    };
    assert_eq!(
        lock(0).fetch_one(&mut holder).await.expect("lock").0,
        Some(1)
    );
    let (holder_id,): (i64,) = sqlx::query_as("SELECT CAST(CONNECTION_ID() AS SIGNED)")
        .fetch_one(&mut holder)
        .await
        .expect("id");
    sqlx::raw_sql("CREATE TABLE lock_probe (id INT); DROP TABLE lock_probe")
        .execute(&mut holder)
        .await
        .expect("DDL on the holder");
    assert_eq!(
        lock(0).fetch_one(&mut *other).await.expect("try").0,
        Some(0)
    );
    // MySQL and MariaDB disagree on these result types; cast to one.
    let (owner,): (Option<i64>,) = sqlx::query_as("SELECT CAST(IS_USED_LOCK(?) AS SIGNED)")
        .bind(NAME)
        .fetch_one(&mut *other)
        .await
        .expect("owner");
    assert_eq!(owner, Some(holder_id));
    sqlx::Connection::close(holder).await.expect("close");
    assert_eq!(
        lock(5).fetch_one(&mut *other).await.expect("lock").0,
        Some(1)
    );
}

/// The SQLite migrator keeps retrying `BEGIN IMMEDIATE` past the busy timeout.
#[corlith_db::test]
async fn sqlite_migrations_outwait_the_busy_timeout(db: Db) {
    if db.backend() != Backend::Sqlite {
        return;
    }
    let holder = db.begin_write().await.expect("write lock");
    let starter = {
        let db = db.clone();
        tokio::spawn(async move { db.migrate(&[CREATE]).await })
    };
    tokio::time::sleep(corlith_db::SQLITE_BUSY_TIMEOUT + Duration::from_secs(1)).await;
    assert!(!starter.is_finished(), "still waiting");
    holder.rollback().await.expect("release");
    assert_eq!(starter.await.expect("task").expect("migrates"), 1);
}

/// MySQL / MariaDB: the other kinds of interrupted DDL steps — a table created, a table
/// dropped, an index dropped — are found to have taken effect and recorded, not repeated.
#[corlith_db::test]
async fn mysql_recovers_interrupted_table_and_index_steps(db: Db) {
    let Some(SqlxPool::MySql(pool)) = db.sqlx_pool() else {
        return;
    };
    const CRASHY: Table = Table::new("crashy")
        .columns(&[Column::new("id", Type::Int)])
        .primary_key(&["id"]);
    const MIGRATIONS: &[Migration] = &[
        Migration::new("crash", "0001_create", &[Step::CreateTable(CRASHY)]),
        Migration::new(
            "crash",
            "0002_index",
            &[Step::CreateIndex(Index::new(
                "crashy_id",
                "crashy",
                &["id"],
            ))],
        ),
        Migration::new(
            "crash",
            "0003_unindex",
            &[Step::DropIndex {
                table: "crashy",
                name: "crashy_id",
            }],
        ),
        Migration::new("crash", "0004_drop", &[Step::DropTable("crashy")]),
    ];
    db.migrate(&[]).await.expect("the ledger exists");
    let intent = |name: &'static str| {
        sqlx::query(
            "INSERT INTO migration_intents (provider, name, step, started_at) \
             VALUES ('crash', ?, 1, UTC_TIMESTAMP(6))",
        )
        .bind(name)
        .execute(pool)
    };
    let ddl = |sql: &'static str| sqlx::query(sql).execute(pool);
    // Each step's DDL ran, then the process died before its ledger row.
    ddl("CREATE TABLE crashy (id INT NOT NULL, PRIMARY KEY (id))")
        .await
        .expect("table");
    intent("0001_create").await.expect("intent");
    assert_eq!(db.migrate(&MIGRATIONS[..1]).await.expect("recovered"), 1);
    ddl("CREATE INDEX crashy_id ON crashy (id)")
        .await
        .expect("index");
    intent("0002_index").await.expect("intent");
    assert_eq!(db.migrate(&MIGRATIONS[..2]).await.expect("recovered"), 1);
    ddl("DROP INDEX crashy_id ON crashy")
        .await
        .expect("unindex");
    intent("0003_unindex").await.expect("intent");
    assert_eq!(db.migrate(&MIGRATIONS[..3]).await.expect("recovered"), 1);
    ddl("DROP TABLE crashy").await.expect("drop");
    intent("0004_drop").await.expect("intent");
    assert_eq!(db.migrate(MIGRATIONS).await.expect("recovered"), 1);
    assert_eq!(db.applied_steps().await.expect("steps").len(), 4);
    let (left,): (i64,) = sqlx::query_as("SELECT count(*) FROM migration_intents")
        .fetch_one(pool)
        .await
        .expect("intents");
    assert_eq!(left, 0, "every intent was resolved");
    assert!(!db.table_exists("crashy").await.expect("query"));
}
