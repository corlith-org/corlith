//! Error mapping by `DatabaseError::kind()`, with the schema's constraint names, on the
//! backend `TEST_DATABASE_URL` selects.

use corlith_core::Error;
use corlith_db::schema::{Check, Column, ForeignKey, Index, Migration, Step, Table, Type, Unique};
use corlith_db::sea_query::{Expr, ExprTrait, Query, Value};
use corlith_db::{Backend, Db, DbResultExt, SqlxPool};

const TEXT: Type = Type::Text { max: Some(100) };

const SCHEMA: Migration = Migration::new(
    "test",
    "0001_errors",
    &[
        Step::CreateTable(
            Table::new("parents")
                .columns(&[
                    Column::new("id", Type::Int),
                    Column::new("email", TEXT),
                    Column::new("a", TEXT),
                    Column::new("b", TEXT),
                    Column::new("code", TEXT),
                    Column::new("score", Type::Int),
                ])
                .primary_key(&["id"])
                .uniques(&[
                    Unique::new("parents_email_key", &["email"]),
                    Unique::new("parents_a_b_key", &["a", "b"]),
                ])
                .checks(&[Check::new("parents_score_check", "score >= 0")]),
        ),
        Step::CreateIndex(Index::new("parents_code_key", "parents", &["code"]).unique()),
        Step::CreateTable(
            Table::new("children")
                .columns(&[
                    Column::new("id", Type::Int),
                    Column::new("parent", Type::Int).nullable(),
                ])
                .primary_key(&["id"])
                .foreign_keys(&[ForeignKey::new(
                    "children_parent_fkey",
                    &["parent"],
                    "parents",
                    &["id"],
                )]),
        ),
    ],
);

fn parent(id: i32, email: &str, a: &str, b: &str, code: &str) -> Vec<Value> {
    vec![
        id.into(),
        email.into(),
        a.into(),
        b.into(),
        code.into(),
        0.into(),
    ]
}

async fn insert_parent(db: &Db, values: Vec<Value>) -> corlith_core::Result<u64> {
    db.execute(
        &Query::insert()
            .into_table("parents")
            .columns(["id", "email", "a", "b", "code", "score"])
            .values_panic(values.into_iter().map(Expr::val))
            .to_owned(),
    )
    .await
}

fn conflict(result: corlith_core::Result<u64>) -> String {
    match result {
        Err(Error::Conflict(message)) => message,
        other => panic!("expected a conflict, got {other:?}"),
    }
}

#[corlith_db::test]
async fn unique_violations_name_the_declared_constraint(db: Db) {
    db.migrate(&[SCHEMA]).await.expect("migrates");
    insert_parent(&db, parent(1, "taken@example.com", "x", "y", "c1"))
        .await
        .expect("first row");

    let primary = conflict(insert_parent(&db, parent(1, "p@example.com", "p", "q", "c2")).await);
    let expected_pkey = match db.backend() {
        // MariaDB names the key `PRIMARY` without the table.
        Backend::MariaDb => "primary key already exists",
        _ => "parents_pkey already exists",
    };
    assert_eq!(primary, expected_pkey);

    let email = conflict(insert_parent(&db, parent(2, "taken@example.com", "p", "q", "c3")).await);
    assert_eq!(email, "parents_email_key already exists");
    assert!(!email.contains("taken@example.com"), "values never leak");

    let pair = conflict(insert_parent(&db, parent(3, "n@example.com", "x", "y", "c4")).await);
    assert_eq!(pair, "parents_a_b_key already exists");

    let index = conflict(insert_parent(&db, parent(4, "m@example.com", "m", "n", "c1")).await);
    assert_eq!(index, "parents_code_key already exists");
}

#[corlith_db::test]
async fn foreign_key_violations_are_conflicts(db: Db) {
    db.migrate(&[SCHEMA]).await.expect("migrates");
    insert_parent(&db, parent(1, "a@example.com", "a", "b", "c"))
        .await
        .expect("parent");
    let child = |id: i32, parent: i32| {
        Query::insert()
            .into_table("children")
            .columns(["id", "parent"])
            .values_panic([id.into(), parent.into()])
            .to_owned()
    };
    db.execute(&child(1, 1)).await.expect("child");

    // SQLite does not say which foreign key failed.
    let name = match db.backend() {
        Backend::Sqlite => "constraint",
        _ => "children_parent_fkey",
    };
    let orphan = conflict(db.execute(&child(2, 99)).await);
    assert_eq!(
        orphan,
        format!("{name} references a missing or in-use record")
    );
    let in_use = conflict(
        db.execute(
            &Query::delete()
                .from_table("parents")
                .and_where(Expr::col("id").eq(1))
                .to_owned(),
        )
        .await,
    );
    assert_eq!(
        in_use,
        format!("{name} references a missing or in-use record")
    );
}

#[corlith_db::test]
async fn other_failures_are_storage_or_not_found(db: Db) {
    db.migrate(&[SCHEMA]).await.expect("migrates");
    let missing = db
        .fetch_one::<(i32,)>(
            &Query::select()
                .column("id")
                .from("parents")
                .and_where(Expr::col("id").eq(42))
                .to_owned(),
        )
        .await;
    assert!(matches!(missing, Err(Error::NotFound(_))));

    let mut negative = parent(1, "a@example.com", "a", "b", "c");
    negative[5] = (-1).into();
    let check = insert_parent(&db, negative).await;
    assert!(matches!(check, Err(Error::Storage(_))), "{check:?}");

    let mut null = parent(2, "b@example.com", "a", "b", "c");
    null[1] = Value::String(None);
    let not_null = insert_parent(&db, null).await;
    assert!(matches!(not_null, Err(Error::Storage(_))), "{not_null:?}");

    let unknown_table = db
        .execute(&Query::delete().from_table("no_such_table").to_owned())
        .await;
    assert!(matches!(unknown_table, Err(Error::Storage(_))));

    // The driver-level path is the same function.
    let raw = match db.sqlx_pool().expect("a pool") {
        SqlxPool::Postgres(pool) => sqlx::query("SELEKT 1").execute(pool).await.map(drop),
        SqlxPool::MySql(pool) => sqlx::query("SELEKT 1").execute(pool).await.map(drop),
        SqlxPool::Sqlite(pool) => sqlx::query("SELEKT 1").execute(pool).await.map(drop),
    };
    assert!(matches!(raw.storage(), Err(Error::Storage(_))));
}
