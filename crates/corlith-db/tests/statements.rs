//! Executing sea-query statements: typed round trips, `Timestamp`, upsert and
//! insert-ignore, `frag`, on the backend `TEST_DATABASE_URL` selects.

use chrono::{TimeZone, Utc};
use corlith_core::Error;
use corlith_db::schema::{Column, ColumnDefault, Migration, Step, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query, Value};
use corlith_db::{Backend, Db, SqlxPool, Timestamp, frag, insert_ignore, upsert};
use serde_json::json;
use uuid::Uuid;

const SCHEMA: Migration = Migration::new(
    "test",
    "0001_items",
    &[
        Step::CreateTable(
            Table::new("items")
                .columns(&[
                    Column::new("id", Type::Uuid),
                    Column::new("label", Type::Text { max: Some(64) }),
                    Column::new("body", Type::Text { max: None }).nullable(),
                    Column::new("at", Type::Timestamp),
                    Column::new("data", Type::Json).default(ColumnDefault::Json("{}")),
                    Column::new("n", Type::BigInt).default(ColumnDefault::Int(7)),
                    Column::new("small", Type::Int).default(ColumnDefault::Int(-1)),
                    Column::new("flag", Type::Bool).default(ColumnDefault::Bool(true)),
                    Column::new("note", Type::Text { max: Some(10) })
                        .default(ColumnDefault::Text("it's")),
                ])
                .primary_key(&["id"]),
        ),
        Step::CreateTable(
            Table::new("kv")
                .columns(&[
                    Column::new("k", Type::Text { max: Some(64) }),
                    Column::new("v", Type::Text { max: Some(64) }),
                ])
                .primary_key(&["k"]),
        ),
    ],
);

fn at(seconds: i64, micros: i64) -> Timestamp {
    let base = Utc
        .with_ymd_and_hms(2026, 3, 4, 5, 6, 7)
        .single()
        .expect("valid");
    Timestamp::from_datetime(
        base + chrono::Duration::seconds(seconds) + chrono::Duration::microseconds(micros),
    )
    .expect("in range")
}

#[corlith_db::test]
async fn typed_values_round_trip_with_defaults(db: Db) {
    db.migrate(&[SCHEMA]).await.expect("migrates");
    let id = Uuid::now_v7();
    let stamp = at(0, 123_456);
    let affected = db
        .execute(
            &Query::insert()
                .into_table("items")
                .columns(["id", "label", "body", "at"])
                .values_panic([
                    id.into(),
                    "Ünïcode ✓".into(),
                    "x".repeat(70_000).into(),
                    stamp.into(),
                ])
                .to_owned(),
        )
        .await
        .expect("insert");
    assert_eq!(affected, 1);

    type Row = (
        Uuid,
        String,
        Option<String>,
        Timestamp,
        serde_json::Value,
        i64,
        i32,
        bool,
        String,
    );
    let row: Row = db
        .fetch_one(
            &Query::select()
                .columns([
                    "id", "label", "body", "at", "data", "n", "small", "flag", "note",
                ])
                .from("items")
                .to_owned(),
        )
        .await
        .expect("select");
    assert_eq!(row.0, id);
    assert_eq!(row.1, "Ünïcode ✓");
    assert_eq!(row.2.map(|b| b.len()), Some(70_000), "unbounded text");
    assert_eq!(row.3, stamp);
    assert_eq!(row.4, json!({}));
    assert_eq!((row.5, row.6, row.7), (7, -1, true));
    assert_eq!(row.8, "it's");

    // JSON values bind and read back structurally.
    db.execute(
        &Query::update()
            .table("items")
            .value("data", json!({"a": [1, 2.5, "x"], "b": null}))
            .value("flag", false)
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
    .expect("update");
    let (data, flag): (serde_json::Value, bool) = db
        .fetch_one(
            &Query::select()
                .columns(["data", "flag"])
                .from("items")
                .to_owned(),
        )
        .await
        .expect("select");
    assert_eq!(data, json!({"a": [1, 2.5, "x"], "b": null}));
    assert!(!flag);
}

#[corlith_db::test]
async fn timestamps_round_trip_and_order_on_every_backend(db: Db) {
    db.migrate(&[SCHEMA]).await.expect("migrates");
    // Inserted out of order; includes sub-second and whole-second neighbours.
    let stamps = [at(10, 0), at(0, 999_999), at(1, 0), at(0, 1), at(86_400, 5)];
    for (i, stamp) in stamps.iter().enumerate() {
        db.execute(
            &Query::insert()
                .into_table("items")
                .columns(["id", "label", "at"])
                .values_panic([
                    Uuid::now_v7().into(),
                    format!("i{i}").into(),
                    (*stamp).into(),
                ])
                .to_owned(),
        )
        .await
        .expect("insert");
    }
    let rows: Vec<(Timestamp,)> = db
        .fetch_all(
            &Query::select()
                .column("at")
                .from("items")
                .order_by("at", Order::Asc)
                .to_owned(),
        )
        .await
        .expect("ordered");
    let mut sorted = stamps.to_vec();
    sorted.sort();
    assert_eq!(rows.into_iter().map(|(t,)| t).collect::<Vec<_>>(), sorted);

    // Comparisons against a bound Timestamp use the same encoding.
    let (later,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Expr::col("at").count())
                .from("items")
                .and_where(Expr::col("at").gt(at(1, 0)))
                .to_owned(),
        )
        .await
        .expect("count");
    assert_eq!(later, 2);

    if let Some(SqlxPool::Sqlite(pool)) = db.sqlx_pool() {
        let stored: Vec<(String, i64)> = sqlx::query_as("SELECT typeof(at), length(at) FROM items")
            .fetch_all(pool)
            .await
            .expect("storage");
        assert!(stored.iter().all(|row| *row == ("text".to_owned(), 27)));
    }
}

#[corlith_db::test]
async fn upsert_updates_and_insert_ignore_keeps_the_row(db: Db) {
    db.migrate(&[SCHEMA]).await.expect("migrates");
    let put = |v: &str, on| {
        Query::insert()
            .into_table("kv")
            .columns(["k", "v"])
            .values_panic(["key".into(), v.into()])
            .on_conflict(on)
            .to_owned()
    };
    let value = || Query::select().column("v").from("kv").to_owned();

    db.execute(&put("one", upsert(&["k"], &["v"])))
        .await
        .expect("insert");
    db.execute(&put("two", upsert(&["k"], &["v"])))
        .await
        .expect("upsert");
    let (v,): (String,) = db.fetch_one(&value()).await.expect("value");
    assert_eq!(v, "two");

    let ignored = db
        .execute(&put("three", insert_ignore(&["k"])))
        .await
        .expect("insert ignore");
    let (v,): (String,) = db.fetch_one(&value()).await.expect("value");
    assert_eq!(v, "two");
    // Documented difference: MySQL reports the no-op update as one found row.
    let expected = match db.backend() {
        Backend::MySql | Backend::MariaDb => 1,
        _ => 0,
    };
    assert_eq!(ignored, expected);

    // An UPDATE that changes nothing still counts the matched row everywhere.
    let unchanged = db
        .execute(
            &Query::update()
                .table("kv")
                .value("v", "two")
                .and_where(Expr::col("k").eq("key"))
                .to_owned(),
        )
        .await
        .expect("update");
    assert_eq!(unchanged, 1);
}

#[corlith_db::test]
async fn static_fragments_bind_their_values(db: Db) {
    db.migrate(&[SCHEMA]).await.expect("migrates");
    for (k, v) in [("a", "apple"), ("b", "banana"), ("c", "cherry")] {
        db.execute(
            &Query::insert()
                .into_table("kv")
                .columns(["k", "v"])
                .values_panic([k.into(), v.into()])
                .to_owned(),
        )
        .await
        .expect("insert");
    }
    let dialect = db.dialect();
    let rows: Vec<(String,)> = db
        .fetch_all(
            &Query::select()
                .column("k")
                .from("kv")
                .and_where(Expr::col("k").ne("zzz"))
                .and_where(frag(dialect, "(v = ? OR v = ?)", ["apple", "cherry"]).expect("valid"))
                .and_where(frag(dialect, "length(k) = ?", [1]).expect("valid"))
                .order_by("k", Order::Asc)
                .to_owned(),
        )
        .await
        .expect("query");
    assert_eq!(rows, [("a".to_owned(),), ("c".to_owned(),)]);
    // A value with SQL in it stays a value.
    let none: Vec<(String,)> = db
        .fetch_all(
            &Query::select()
                .column("k")
                .from("kv")
                .and_where(frag(dialect, "v = ?", ["x' OR '1'='1"]).expect("valid"))
                .to_owned(),
        )
        .await
        .expect("query");
    assert!(none.is_empty());
}

#[corlith_db::test]
async fn values_the_binders_cannot_take_are_refused_before_sending(db: Db) {
    db.migrate(&[SCHEMA]).await.expect("migrates");
    let select = |value: Value| {
        let column = if matches!(value, Value::BigUnsigned(_)) {
            "n"
        } else {
            "at"
        };
        Query::select()
            .column("label")
            .from("items")
            .and_where(Expr::col(column).eq(value))
            .to_owned()
    };
    // sea-query-sqlx would panic binding this on Postgres and SQLite.
    let huge = db
        .fetch_all::<(String,)>(&select(Value::BigUnsigned(Some(u64::MAX))))
        .await;
    match db.backend() {
        Backend::MySql | Backend::MariaDb => assert!(huge.is_ok(), "{huge:?}"),
        _ => assert!(matches!(huge, Err(Error::Validation(_))), "{huge:?}"),
    }
    let fine = db
        .fetch_all::<(String,)>(&select(Value::BigUnsigned(Some(1))))
        .await
        .expect("fits");
    assert!(fine.is_empty());

    if db.backend() == Backend::Sqlite {
        // Every zoned datetime is stored as Timestamp text, so it must fit Timestamp.
        let ancient = Utc
            .with_ymd_and_hms(500, 1, 1, 0, 0, 0)
            .single()
            .expect("valid");
        let old = db
            .fetch_all::<(String,)>(&select(Value::ChronoDateTimeUtc(Some(ancient))))
            .await;
        assert!(matches!(old, Err(Error::Validation(_))), "{old:?}");
        let null = db
            .fetch_all::<(String,)>(&select(Value::ChronoDateTimeUtc(None)))
            .await
            .expect("null");
        assert!(null.is_empty());
    }
}

#[corlith_db::test]
async fn zoned_datetimes_compare_as_the_same_instant(db: Db) {
    db.migrate(&[SCHEMA]).await.expect("migrates");
    let stamp = at(0, 250_000);
    db.execute(
        &Query::insert()
            .into_table("items")
            .columns(["id", "label", "at"])
            .values_panic([Uuid::now_v7().into(), "x".into(), stamp.into()])
            .to_owned(),
    )
    .await
    .expect("insert");
    let offset = chrono::FixedOffset::east_opt(2 * 3600).expect("offset");
    let local = stamp.as_datetime().with_timezone(&chrono::Local);
    for value in [
        Value::from(stamp.as_datetime()),
        Value::from(stamp.as_datetime().with_timezone(&offset)),
        Value::from(local),
    ] {
        let found: Vec<(String,)> = db
            .fetch_all(
                &Query::select()
                    .column("label")
                    .from("items")
                    .and_where(Expr::col("at").eq(value.clone()))
                    .to_owned(),
            )
            .await
            .expect("query");
        assert_eq!(found, [("x".to_owned(),)], "{value:?}");
    }
}

/// MySQL's `TIMESTAMP` ends on 19 January 2038, the columns' `DATETIME` in the year 9999: a
/// bound of the first type compares wrongly on MariaDB from that day on.
#[corlith_db::test]
async fn instants_after_2038_are_stored_and_compared(db: Db) {
    db.migrate(&[SCHEMA]).await.expect("migrates");
    let on = |year: i32| {
        let at = Utc.with_ymd_and_hms(year, 2, 1, 12, 30, 15).single();
        Timestamp::from_datetime(at.expect("valid") + chrono::Duration::microseconds(123_456))
            .expect("in range")
    };
    let years = [1000, 1969, 2026, 2037, 2039, 2140, 9999];
    for year in years {
        db.execute(
            &Query::insert()
                .into_table("items")
                .columns(["id", "label", "at"])
                .values_panic([
                    Uuid::now_v7().into(),
                    year.to_string().into(),
                    on(year).into(),
                ])
                .to_owned(),
        )
        .await
        .expect("inserts");
    }
    let mut stored: Vec<(String, Timestamp)> = db
        .fetch_all(
            &Query::select()
                .columns(["label", "at"])
                .from("items")
                .to_owned(),
        )
        .await
        .expect("rows");
    stored.sort_by_key(|(_, at)| at.as_datetime());
    let all: Vec<(String, Timestamp)> = years.map(|y| (y.to_string(), on(y))).into();
    assert_eq!(stored, all);

    for bound in years {
        for value in [
            Value::from(on(bound)),
            Value::ChronoDateTimeWithTimeZone(Some(on(bound).as_datetime().fixed_offset())),
        ] {
            let before: Vec<(String,)> = db
                .fetch_all(
                    &Query::select()
                        .column("label")
                        .from("items")
                        .and_where(Expr::col("at").lt(value))
                        .order_by("at", Order::Asc)
                        .to_owned(),
                )
                .await
                .expect("compares");
            let before: Vec<String> = before.into_iter().map(|(label,)| label).collect();
            let expected: Vec<String> = years
                .iter()
                .filter(|year| **year < bound)
                .map(ToString::to_string)
                .collect();
            assert_eq!(before, expected, "before {bound}");
        }
    }
}
