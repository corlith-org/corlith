//! Semantics that must be identical on every backend (see the multi-database design,
//! "Semantics that must be identical"). The suite runs once per backend; where a backend
//! genuinely differs, the documented difference is what is asserted.

mod common;

use chrono::{DateTime, Utc};
use common::{Fixture, fixture, name};
use corlith_core::Error;
use corlith_db::{Backend, Db};
use corlith_entity::{
    Comparable, Condition, Direction, EntityQuery, Quantifier, RevisionMeta, SortKey,
};
use serde_json::{Value, json};

fn articles() -> EntityQuery {
    EntityQuery::new(name("content")).subtype(name("article"))
}

async fn titles(f: &Fixture, query: EntityQuery) -> Vec<String> {
    let mut titles = ordered(f, query).await;
    titles.sort();
    titles
}

async fn ordered(f: &Fixture, query: EntityQuery) -> Vec<String> {
    f.entities
        .query(&query)
        .await
        .expect("query runs")
        .items
        .into_iter()
        .map(|entity| entity.title)
        .collect()
}

async fn matching(f: &Fixture, field: &str, condition: Condition) -> Vec<String> {
    titles(f, articles().field(name(field), condition)).await
}

fn number(value: f64) -> Comparable {
    Comparable::float(value).expect("finite")
}

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .expect("valid")
        .with_timezone(&Utc)
}

/// Articles whose `meta` (a JSON field, so any value) holds `value`, titled `title`.
async fn meta(f: &Fixture, title: &str, value: Value) {
    f.create(
        "content",
        "article",
        title,
        json!({ "body": "b", "meta": value }),
    )
    .await;
}

#[corlith_db::test]
async fn values_are_typed_and_text_is_exact(db: Db) {
    let f = fixture(db).await;
    meta(&f, "one", json!(1)).await;
    meta(&f, "one_float", json!(1.0)).await;
    meta(&f, "one_text", json!("1")).await;
    meta(&f, "yes", json!(true)).await;
    meta(&f, "spaced", json!("db ")).await;
    meta(&f, "plain", json!("db")).await;
    meta(&f, "upper", json!("DB")).await;
    meta(&f, "object", json!({ "db": 1 })).await;
    f.create("content", "article", "absent", json!({ "body": "b" }))
        .await;

    // Numbers compare numerically, never with strings or booleans.
    assert_eq!(
        matching(&f, "meta", Condition::Eq(json!(1))).await,
        ["one", "one_float"]
    );
    assert_eq!(
        matching(&f, "meta", Condition::Eq(json!(1.0))).await,
        ["one", "one_float"]
    );
    assert_eq!(
        matching(&f, "meta", Condition::Eq(json!("1"))).await,
        ["one_text"]
    );
    assert_eq!(
        matching(&f, "meta", Condition::Eq(json!(true))).await,
        ["yes"]
    );
    // Text equality is case-sensitive and trailing spaces count.
    assert_eq!(
        matching(&f, "meta", Condition::Eq(json!("db"))).await,
        ["plain"]
    );
    assert_eq!(
        matching(&f, "meta", Condition::In(vec![json!("db "), json!("DB")])).await,
        ["spaced", "upper"]
    );
    // An absent field counts as null.
    assert_eq!(
        matching(&f, "meta", Condition::Eq(Value::Null)).await,
        ["absent"]
    );
    assert_eq!(
        matching(&f, "meta", Condition::In(vec![Value::Null, json!(true)])).await,
        ["absent", "yes"]
    );
    assert_eq!(
        matching(&f, "meta", Condition::Ne(json!("db"))).await.len(),
        8
    );
    // Objects and lists are never compared.
    for condition in [Condition::Eq(json!({ "db": 1 })), Condition::Ne(json!([1]))] {
        assert!(matches!(
            f.entities
                .query(&articles().field(name("meta"), condition))
                .await,
            Err(Error::Validation(_))
        ));
    }
    // Number bounds see only numbers; an object is one element of its own type.
    assert_eq!(
        matching(&f, "meta", Condition::Gte(1.into())).await,
        ["one", "one_float"]
    );
    assert_eq!(matching(&f, "meta", Condition::IsNotNull).await.len(), 8);
}

#[corlith_db::test]
async fn contains_folds_case_in_rust_and_follows_field_removal(db: Db) {
    let f = fixture(db).await;
    f.create(
        "content",
        "article",
        "ÄRGER Über Straße",
        json!({ "body": "ΣΊΣΥΦΟΣ and 50% off_", "tags": ["Ünïcode", "plain"], "subtitle": "Keep" }),
    )
    .await;
    f.create("content", "article", "other", json!({ "body": "nothing" }))
        .await;

    for needle in ["ärger", "ÜBER", "straße"] {
        assert_eq!(
            titles(&f, articles().title_contains(needle)).await,
            ["ÄRGER Über Straße"],
            "{needle}"
        );
    }
    for (field, needle) in [
        ("body", "σίσυφ"),
        ("body", "50%"),
        ("body", "off_"),
        ("tags", "ÜNÏ"),
    ] {
        assert_eq!(
            matching(&f, field, Condition::Contains(needle.into())).await,
            ["ÄRGER Über Straße"],
            "{field} {needle}"
        );
    }
    assert!(
        matching(&f, "body", Condition::Contains("50_".into()))
            .await
            .is_empty(),
        "no wildcards"
    );
    // Equality stays case-sensitive although search is not.
    assert!(
        matching(&f, "subtitle", Condition::Eq(json!("keep")))
            .await
            .is_empty()
    );

    // Removing a field strips it from `fields` and from the search mirror together.
    f.subtypes
        .remove_field(&name("content"), &name("article"), &name("tags"))
        .await
        .expect("removed");
    assert!(
        matching(&f, "tags", Condition::Contains("ünï".into()))
            .await
            .is_empty()
    );
    assert!(matching(&f, "tags", Condition::IsNotNull).await.is_empty());
    assert_eq!(
        matching(&f, "body", Condition::Contains("ΣΊΣΥΦ".into())).await,
        ["ÄRGER Über Straße"],
        "other fields stay searchable"
    );
    assert_eq!(
        matching(&f, "subtitle", Condition::Contains("KEEP".into())).await,
        ["ÄRGER Über Straße"]
    );
}

#[corlith_db::test]
async fn datetimes_compare_in_utc_and_numbers_exactly(db: Db) {
    let f = fixture(db).await;
    for (title, when, value) in [
        (
            "early",
            "2024-01-01T00:59:59.999999+01:00",
            json!(9_007_199_254_740_993_i64),
        ),
        (
            "late",
            "2024-01-01T00:00:00.000001Z",
            json!(9_007_199_254_740_992_i64),
        ),
        ("tiny", "1999-12-31T23:59:59Z", json!(0.5)),
    ] {
        f.create(
            "content",
            "article",
            title,
            json!({ "body": "b", "published_on": when, "meta": value }),
        )
        .await;
    }
    // 00:59:59.999999+01:00 is 23:59:59.999999Z the day before.
    assert_eq!(
        matching(
            &f,
            "published_on",
            Condition::Lt(at("2024-01-01T00:00:00Z").into())
        )
        .await,
        ["early", "tiny"]
    );
    assert_eq!(
        matching(
            &f,
            "published_on",
            Condition::Gte(at("2024-01-01T00:00:00.000001Z").into())
        )
        .await,
        ["late"]
    );
    // Integers are exact beyond 2^53.
    assert_eq!(
        matching(&f, "meta", Condition::Eq(json!(9_007_199_254_740_993_i64))).await,
        ["early"]
    );
    assert_eq!(
        matching(&f, "meta", Condition::Gt(9_007_199_254_740_992_i64.into())).await,
        ["early"]
    );
    // Decimals exactly representable as doubles compare the same everywhere.
    assert_eq!(
        matching(&f, "meta", Condition::Lte(number(0.5))).await,
        ["tiny"]
    );
    assert_eq!(
        matching(&f, "meta", Condition::Gt(number(0.25))).await,
        ["early", "late", "tiny"]
    );
}

#[corlith_db::test]
async fn decimal_precision_differs_as_documented(db: Db) {
    let backend = db.backend();
    let f = fixture(db).await;
    meta(&f, "minute", json!(1e-31)).await;
    meta(&f, "huge", json!(1e300)).await;
    let positive = matching(&f, "meta", Condition::Gt(0.into())).await;
    let above = matching(&f, "meta", Condition::Gt(number(1e299))).await;
    match backend {
        // MySQL and MariaDB compare as DECIMAL(65,30): 1e-31 rounds to 0, and values
        // beyond 10^35 clamp to the largest DECIMAL.
        Backend::MySql | Backend::MariaDb => {
            assert_eq!(positive, ["huge"]);
            assert!(above.is_empty());
        }
        Backend::Postgres | Backend::Sqlite => {
            assert_eq!(positive, ["huge", "minute"]);
            assert_eq!(above, ["huge"]);
        }
    }
}

#[corlith_db::test]
async fn field_sorts_rank_types_and_put_missing_values_last(db: Db) {
    let f = fixture(db).await;
    for (title, value) in [
        ("n10", json!(10)),
        ("n9", json!(9.5)),
        ("s_b", json!("b")),
        ("s_B", json!("B")),
        ("t", json!(true)),
        ("f", json!(false)),
        ("list", json!([1, 2])),
        ("obj", json!({ "a": 1 })),
        ("null", Value::Null),
    ] {
        meta(&f, title, value).await;
    }
    f.create("content", "article", "absent", json!({ "body": "b" }))
        .await;
    let sorted = |direction| {
        articles()
            .sort(SortKey::Field(name("meta")), direction)
            .limit(50)
    };
    // `null` values are dropped on save, so "null" is absent too; ties fall back to the id.
    assert_eq!(
        ordered(&f, sorted(Direction::Asc)).await,
        [
            "f", "t", "n9", "n10", "s_B", "s_b", "list", "obj", "null", "absent"
        ]
    );
    assert_eq!(
        ordered(&f, sorted(Direction::Desc)).await,
        [
            "obj", "list", "s_b", "s_B", "n10", "n9", "t", "f", "null", "absent"
        ]
    );
}

#[corlith_db::test]
async fn title_sort_folds_case_then_uses_bytes(db: Db) {
    let f = fixture(db).await;
    for title in ["b", "a", "B", "A", "Ä", "ab"] {
        f.article(title).await;
    }
    assert_eq!(
        ordered(&f, articles().sort(SortKey::Title, Direction::Asc)).await,
        ["A", "a", "ab", "B", "b", "Ä"]
    );
}

#[corlith_db::test]
async fn quantifiers_and_negations_agree(db: Db) {
    let f = fixture(db).await;
    f.create(
        "content",
        "article",
        "both",
        json!({ "body": "b", "tags": ["x", "y"] }),
    )
    .await;
    f.create(
        "content",
        "article",
        "x_only",
        json!({ "body": "b", "tags": ["x"] }),
    )
    .await;
    f.create("content", "article", "none", json!({ "body": "b" }))
        .await;
    let q =
        |quantifier, condition| articles().field_quantified(name("tags"), quantifier, condition);
    let x = || Condition::Eq(json!("x"));
    assert_eq!(
        titles(&f, q(Quantifier::Any, x())).await,
        ["both", "x_only"]
    );
    assert_eq!(
        titles(&f, q(Quantifier::All, x())).await,
        ["none", "x_only"]
    );
    assert_eq!(titles(&f, q(Quantifier::None, x())).await, ["none"]);
    assert_eq!(
        titles(&f, q(Quantifier::Any, Condition::Ne(json!("y")))).await,
        ["none", "x_only"],
        "Ne is the negation of Eq"
    );
    assert_eq!(
        titles(&f, q(Quantifier::All, Condition::Ne(json!("y")))).await,
        ["none", "x_only"]
    );
    assert_eq!(
        titles(&f, q(Quantifier::Any, Condition::IsNull)).await,
        ["none"]
    );
}

#[corlith_db::test]
async fn optimistic_concurrency_lets_exactly_one_writer_win(db: Db) {
    let f = fixture(db).await;
    let entity = f.article("contested").await;
    let mut tasks = Vec::new();
    for index in 0..6 {
        let entities = f.entities.clone();
        let entity = entity.clone();
        tasks.push(tokio::spawn(async move {
            let mut data = entity.data();
            data.title = format!("writer {index}");
            entities
                .update(entity.id, entity.revision_id, data, RevisionMeta::default())
                .await
        }));
    }
    let mut won = 0;
    for task in tasks {
        match task.await.expect("task") {
            Ok(_) => won += 1,
            Err(Error::Conflict(_)) => {}
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(won, 1);
    let revisions = f.entities.revisions(entity.id).await.expect("revisions");
    assert_eq!(revisions.len(), 2, "one new revision");
}
