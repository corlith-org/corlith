//! What the migrator and the statement layer do not exercise on their own: `Timestamp`
//! bound and read directly through sqlx on each backend (microsecond precision kept, finer
//! digits dropped, SQLite's fixed-width text), the schema DSL's builders used at runtime,
//! and migration lists that cannot be planned.

use chrono::{TimeZone, Utc};
use corlith_core::Error;
use corlith_db::schema::{
    Check, Column, ColumnDefault, ForeignKey, Index, Migration, OnDelete, Step, Table, Type,
    Unique, render,
};
use corlith_db::{Db, Dialect, SqlxPool, Timestamp};

fn sample() -> Timestamp {
    let at = Utc
        .with_ymd_and_hms(2026, 12, 11, 9, 30, 15)
        .single()
        .expect("valid")
        + chrono::Duration::nanoseconds(123_456_789);
    Timestamp::saturating(at)
}

/// A `Timestamp` survives a round trip through each backend's own codec, at microsecond
/// precision.
#[corlith_db::test]
async fn timestamps_round_trip_through_every_backend(db: Db) {
    let at = sample();
    let back: Timestamp = match db.sqlx_pool().expect("pool") {
        SqlxPool::Postgres(pool) => {
            sqlx::query_as::<_, (Timestamp,)>("SELECT $1::timestamptz")
                .bind(at)
                .fetch_one(pool)
                .await
                .expect("postgres")
                .0
        }
        SqlxPool::MySql(pool) => {
            sqlx::query_as::<_, (Timestamp,)>("SELECT CAST(? AS DATETIME(6))")
                .bind(at)
                .fetch_one(pool)
                .await
                .expect("mysql")
                .0
        }
        SqlxPool::Sqlite(pool) => {
            let (text,): (String,) = sqlx::query_as("SELECT ?")
                .bind(at)
                .fetch_one(pool)
                .await
                .expect("sqlite");
            assert_eq!(text, at.to_text(), "stored as fixed-width text");
            sqlx::query_as::<_, (Timestamp,)>("SELECT ?")
                .bind(at)
                .fetch_one(pool)
                .await
                .expect("sqlite")
                .0
        }
    };
    assert_eq!(back, at);
    assert_eq!(
        back.as_datetime().timestamp_subsec_nanos(),
        123_456_000,
        "microseconds kept, nanoseconds dropped"
    );
}

/// The builders produce exactly what they are given when called at runtime (the shipped
/// schema calls them in constants).
#[test]
fn schema_builders_keep_what_they_are_given() {
    let column = Column::new("count", Type::BigInt)
        .nullable()
        .default(ColumnDefault::Int(3));
    assert_eq!(column.name, "count");
    assert!(column.nullable);
    assert_eq!(column.default, Some(ColumnDefault::Int(3)));

    const COLUMNS: &[Column] = &[Column::new("id", Type::Int)];
    const UNIQUES: &[Unique] = &[Unique::new("items_id", &["id"])];
    const CHECKS: &[Check] = &[Check::new("items_id_positive", "id > 0")];
    const KEYS: &[ForeignKey] = &[];
    let table = Table::new("items")
        .columns(COLUMNS)
        .primary_key(&["id"])
        .uniques(UNIQUES)
        .foreign_keys(KEYS)
        .checks(CHECKS);
    assert_eq!(table.primary_key_name(), "items_pkey");
    let index = Index::new("items_by_id", "items", &["id"]).unique();
    assert!(index.unique);

    let rendered = render(
        &[Migration::new(
            "codec",
            "0001",
            &[Step::CreateTable(TABLE), Step::CreateIndex(INDEX)],
        )],
        Dialect::Postgres,
    )
    .expect("renders");
    assert!(
        rendered[0].contains("\"items_id_positive\""),
        "{rendered:?}"
    );
    assert!(
        rendered[1].starts_with("CREATE UNIQUE INDEX"),
        "{rendered:?}"
    );
}

const TABLE: Table = Table::new("items")
    .columns(&[Column::new("id", Type::Int)])
    .primary_key(&["id"])
    .checks(&[Check::new("items_id_positive", "id > 0")]);
const INDEX: Index = Index::new("items_by_id", "items", &["id"]).unique();

fn refusal(migrations: &[Migration]) -> String {
    match render(migrations, Dialect::Postgres) {
        Err(Error::Config(why)) => why,
        other => panic!("planned: {other:?}"),
    }
}

/// Migration lists that cannot be planned are refused with the migration (and step) named.
#[test]
fn unplannable_migration_lists_are_refused_with_their_place() {
    let create = Migration::new("codec", "0001", &[Step::CreateTable(TABLE)]);
    assert!(refusal(&[create, create]).contains("migration codec/0001: is listed twice"));
    assert!(
        refusal(&[Migration::new("codec", "0002", &[])])
            .contains("migration codec/0002: has no steps")
    );
    assert!(
        refusal(&[Migration::new(
            "Not A Label",
            "0001",
            &[Step::CreateTable(TABLE)]
        )])
        .contains("migration Not A Label/0001")
    );
    // A step's own problem names its position.
    const ORPHAN: Table = Table::new("orphans")
        .columns(&[Column::new("item", Type::Int)])
        .primary_key(&["item"])
        .foreign_keys(&[
            ForeignKey::new("orphans_item", &["missing"], "items", &["id"])
                .on_delete(OnDelete::Cascade),
        ]);
    let why = refusal(&[
        create,
        Migration::new("codec", "0002", &[Step::CreateTable(ORPHAN)]),
    ]);
    assert!(why.contains("migration codec/0002 step 1:"), "{why}");
}
