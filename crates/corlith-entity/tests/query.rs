mod common;

use chrono::{DateTime, Utc};
use common::{Fixture, fixture, name};
use corlith_core::MachineName;
use corlith_db::Db;
use corlith_entity::{
    Comparable, Condition, Direction, EntityData, EntityQuery, MAX_LIMIT, NewEntity, RevisionMeta,
    SortKey,
};
use serde_json::{Value, json};
use uuid::Uuid;

fn articles() -> EntityQuery {
    EntityQuery::new(name("content")).subtype(name("article"))
}

async fn titles(f: &Fixture, query: EntityQuery) -> Vec<String> {
    let mut titles: Vec<String> = f
        .entities
        .query(&query)
        .await
        .expect("query runs")
        .items
        .into_iter()
        .map(|entity| entity.title)
        .collect();
    titles.sort();
    titles
}

async fn ordered_titles(f: &Fixture, query: EntityQuery) -> Vec<String> {
    f.entities
        .query(&query)
        .await
        .expect("query runs")
        .items
        .into_iter()
        .map(|entity| entity.title)
        .collect()
}

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .expect("valid")
        .with_timezone(&Utc)
}

/// Seed four articles with varied values, one page and one term.
async fn seeded(db: Db) -> Fixture {
    let f = fixture(db).await;
    let rows: [(&str, Value); 4] = [
        (
            "Alpha 100%",
            json!({ "body": "Rust is fast", "rating": 9, "price": 9.5, "featured": true,
                    "published_on": "2024-01-01T00:00:00Z", "color": "red", "tags": ["rust", "db"] }),
        ),
        (
            "beta_test",
            json!({ "body": "Postgres JSONB", "rating": 3, "price": 20, "featured": false,
                    "published_on": "2024-06-01T00:00:00+02:00", "color": "green", "tags": ["db"] }),
        ),
        (
            "Gamma",
            json!({ "body": "100% match it's", "rating": 10, "price": 0.25,
                    "published_on": "2025-01-01T00:00:00Z", "color": "blue" }),
        ),
        ("Delta", json!({ "body": "nothing here" })),
    ];
    for (title, fields) in rows {
        f.create("content", "article", title, fields).await;
    }
    f.create("content", "page", "A page", json!({ "body": "Rust" }))
        .await;
    f.create("term", "tags", "A term", json!({})).await;
    f
}

/// The restrictions the listing builder composes: a title substring and the row's own times,
/// inside `any_of` / `not` like any other, identical on every backend.
#[corlith_db::test]
async fn title_and_time_restrictions_compose(db: Db) {
    use corlith_entity::{Restriction, TimeBound, TimeOp};
    let f = seeded(db).await;
    let all = titles(&f, articles()).await;
    assert_eq!(all.len(), 4);
    assert_eq!(
        titles(
            &f,
            articles().restrict(Restriction::TitleContains("ALPHA".to_owned()))
        )
        .await,
        ["Alpha 100%"]
    );
    // Metacharacters are literal here too.
    assert_eq!(
        titles(
            &f,
            articles().restrict(Restriction::TitleContains("_".to_owned()))
        )
        .await,
        ["beta_test"]
    );
    assert_eq!(
        titles(
            &f,
            articles().restrict(Restriction::AnyOf(vec![
                Restriction::TitleContains("gam".to_owned()),
                Restriction::TitleContains("del".to_owned()),
            ]))
        )
        .await,
        ["Delta", "Gamma"]
    );
    let created = |op, at| Restriction::Created(TimeBound { op, at });
    let updated = |op, at| Restriction::Updated(TimeBound { op, at });
    let past = at("2000-01-01T00:00:00Z");
    let future = Utc::now() + chrono::TimeDelta::days(1);
    for (restriction, expected) in [
        (created(TimeOp::Gte, past), 4),
        (created(TimeOp::Gt, future), 0),
        (created(TimeOp::Lt, future), 4),
        (created(TimeOp::Lte, past), 0),
        (updated(TimeOp::Gte, past), 4),
        (updated(TimeOp::Lt, past), 0),
        // Far beyond what a column holds: clamped, still compared in time order.
        (created(TimeOp::Gt, DateTime::<Utc>::MIN_UTC), 4),
        (created(TimeOp::Lt, DateTime::<Utc>::MAX_UTC), 4),
        (Restriction::Not(Box::new(created(TimeOp::Gte, past))), 0),
    ] {
        assert_eq!(
            titles(&f, articles().restrict(restriction.clone()))
                .await
                .len(),
            expected,
            "{restriction:?}"
        );
    }
    // The newest item only, by its own creation time.
    let newest = f
        .entities
        .query(
            &articles()
                .sort(SortKey::CreatedAt, Direction::Desc)
                .limit(1),
        )
        .await
        .expect("query")
        .items
        .remove(0);
    assert_eq!(
        titles(
            &f,
            articles().restrict(created(TimeOp::Gte, newest.created_at))
        )
        .await,
        std::slice::from_ref(&newest.title)
    );
    assert_eq!(
        titles(
            &f,
            articles().restrict(created(TimeOp::Lt, newest.created_at))
        )
        .await
        .len(),
        3
    );
}

#[corlith_db::test]
async fn filters_by_type_subtype_status_owner_and_title(db: Db) {
    let f = seeded(db).await;
    assert_eq!(titles(&f, EntityQuery::new(name("content"))).await.len(), 5);
    assert_eq!(titles(&f, EntityQuery::new(name("term"))).await, ["A term"]);
    assert_eq!(
        titles(
            &f,
            EntityQuery::new(name("content")).subtypes([name("page")])
        )
        .await,
        ["A page"]
    );
    assert!(titles(&f, EntityQuery::new(name("media"))).await.is_empty());

    let owner = Uuid::now_v7();
    f.entities
        .create(
            NewEntity::new(
                name("content"),
                name("page"),
                EntityData::new("Owned").published(true).owner(Some(owner)),
            ),
            RevisionMeta::default(),
        )
        .await
        .expect("created");
    assert_eq!(
        titles(&f, EntityQuery::new(name("content")).owner(owner)).await,
        ["Owned"]
    );
    assert_eq!(
        titles(&f, EntityQuery::new(name("content")).status(true)).await,
        ["Owned"]
    );
    assert_eq!(
        titles(&f, EntityQuery::new(name("content")).status(false))
            .await
            .len(),
        5
    );
    assert_eq!(
        titles(&f, articles().title_contains("ALPHA")).await,
        ["Alpha 100%"]
    );
    // LIKE metacharacters are literal.
    assert_eq!(
        titles(&f, articles().title_contains("%")).await,
        ["Alpha 100%"]
    );
    assert_eq!(
        titles(&f, articles().title_contains("_")).await,
        ["beta_test"]
    );
    assert!(
        titles(&f, articles().title_contains("a_p"))
            .await
            .is_empty()
    );
}

#[corlith_db::test]
async fn field_conditions(db: Db) {
    let f = seeded(db).await;
    let q = |field: &str, condition: Condition| articles().field(name(field), condition);

    assert_eq!(
        titles(&f, q("color", Condition::Eq(json!("red")))).await,
        ["Alpha 100%"]
    );
    assert_eq!(
        titles(&f, q("featured", Condition::Eq(json!(false)))).await,
        ["beta_test"]
    );
    // Multi-valued fields match when any value does.
    assert_eq!(
        titles(&f, q("tags", Condition::Eq(json!("db")))).await,
        ["Alpha 100%", "beta_test"]
    );
    assert_eq!(
        titles(&f, q("color", Condition::Ne(json!("red")))).await,
        ["Delta", "Gamma", "beta_test"]
    );
    assert_eq!(
        titles(
            &f,
            q("color", Condition::In(vec![json!("red"), json!("blue")]))
        )
        .await,
        ["Alpha 100%", "Gamma"]
    );
    assert!(
        titles(&f, q("color", Condition::In(vec![])))
            .await
            .is_empty()
    );
    assert_eq!(
        titles(&f, q("body", Condition::Contains("RUST".into()))).await,
        ["Alpha 100%"]
    );
    assert_eq!(
        titles(&f, q("tags", Condition::Contains("us".into()))).await,
        ["Alpha 100%"]
    );
    assert_eq!(
        titles(&f, q("body", Condition::Contains("100%".into()))).await,
        ["Gamma"]
    );

    assert_eq!(
        titles(&f, q("rating", Condition::Gt(9.into()))).await,
        ["Gamma"]
    );
    assert_eq!(
        titles(&f, q("rating", Condition::Gte(9.into()))).await,
        ["Alpha 100%", "Gamma"]
    );
    assert_eq!(
        titles(&f, q("rating", Condition::Lt(9.into()))).await,
        ["beta_test"]
    );
    assert_eq!(
        titles(&f, q("rating", Condition::Lte(9.into()))).await,
        ["Alpha 100%", "beta_test"]
    );
    let quarter = Comparable::float(0.25).expect("finite");
    assert_eq!(
        titles(&f, q("price", Condition::Lte(quarter))).await,
        ["Gamma"]
    );
    assert_eq!(
        titles(
            &f,
            q(
                "price",
                Condition::Gt(Comparable::float(9.4).expect("finite"))
            )
        )
        .await,
        ["Alpha 100%", "beta_test"]
    );

    // 2024-06-01T00:00:00+02:00 was stored as 2024-05-31T22:00:00Z.
    assert_eq!(
        titles(
            &f,
            q(
                "published_on",
                Condition::Lt(at("2024-05-31T23:00:00Z").into())
            )
        )
        .await,
        ["Alpha 100%", "beta_test"]
    );
    assert_eq!(
        titles(
            &f,
            q(
                "published_on",
                Condition::Gte(at("2025-01-01T00:00:00Z").into())
            )
        )
        .await,
        ["Gamma"]
    );
    assert_eq!(
        titles(
            &f,
            q(
                "published_on",
                Condition::Gt(at("2024-01-01T00:00:00Z").into())
            )
        )
        .await,
        ["Gamma", "beta_test"]
    );
    assert_eq!(
        titles(
            &f,
            q(
                "published_on",
                Condition::Lte(at("2024-01-01T00:00:00Z").into())
            )
        )
        .await,
        ["Alpha 100%"]
    );

    assert_eq!(
        titles(&f, q("tags", Condition::IsNull)).await,
        ["Delta", "Gamma"]
    );
    assert_eq!(
        titles(&f, q("rating", Condition::IsNotNull)).await,
        ["Alpha 100%", "Gamma", "beta_test"]
    );
    // Conditions combine with AND; a number bound never matches strings and vice versa.
    assert_eq!(
        titles(
            &f,
            q("rating", Condition::Gte(3.into()))
                .field(name("featured"), Condition::Eq(json!(true)))
        )
        .await,
        ["Alpha 100%"]
    );
    assert!(
        titles(&f, q("color", Condition::Gt(0.into())))
            .await
            .is_empty()
    );
    assert!(
        titles(
            &f,
            q("rating", Condition::Gt(at("2000-01-01T00:00:00Z").into()))
        )
        .await
        .is_empty()
    );
}

#[corlith_db::test]
async fn sorting_and_paging(db: Db) {
    let f = seeded(db).await;
    assert_eq!(
        ordered_titles(&f, articles()).await,
        ["Delta", "Gamma", "beta_test", "Alpha 100%"],
        "newest first by default"
    );
    assert_eq!(
        ordered_titles(&f, articles().sort(SortKey::CreatedAt, Direction::Asc)).await,
        ["Alpha 100%", "beta_test", "Gamma", "Delta"]
    );
    assert_eq!(
        ordered_titles(
            &f,
            articles().sort(SortKey::Field(name("rating")), Direction::Desc)
        )
        .await,
        ["Gamma", "Alpha 100%", "beta_test", "Delta"],
        "missing values sort last"
    );
    assert_eq!(
        ordered_titles(
            &f,
            articles().sort(SortKey::Field(name("rating")), Direction::Asc)
        )
        .await,
        ["beta_test", "Alpha 100%", "Gamma", "Delta"]
    );
    let by_title = ordered_titles(&f, articles().sort(SortKey::Title, Direction::Asc)).await;
    assert_eq!(by_title.len(), 4);
    assert_eq!(
        ordered_titles(&f, articles().sort(SortKey::Title, Direction::Desc)).await,
        by_title.iter().rev().cloned().collect::<Vec<_>>()
    );

    // Updating an entity moves it to the front of an updated_at DESC sort.
    let alpha = f
        .entities
        .query(&articles().title_contains("Alpha"))
        .await
        .expect("query")
        .items
        .remove(0);
    f.entities
        .update(
            alpha.id,
            alpha.revision_id,
            alpha.data(),
            RevisionMeta::default(),
        )
        .await
        .expect("touched");
    assert_eq!(
        ordered_titles(&f, articles().sort(SortKey::UpdatedAt, Direction::Desc)).await[0],
        "Alpha 100%"
    );

    let page = f
        .entities
        .query(
            &articles()
                .sort(SortKey::CreatedAt, Direction::Asc)
                .limit(2)
                .offset(1),
        )
        .await
        .expect("page");
    assert_eq!(page.total, 4);
    assert_eq!(page.limit, 2);
    assert_eq!(page.offset, 1);
    let titles: Vec<&str> = page.items.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["beta_test", "Gamma"]);

    let beyond = f
        .entities
        .query(&articles().offset(100))
        .await
        .expect("page");
    assert!(beyond.items.is_empty());
    assert_eq!(beyond.total, 4);
    let huge = f
        .entities
        .query(&articles().limit(10_000))
        .await
        .expect("page");
    assert_eq!(huge.limit, MAX_LIMIT);
    let far = f
        .entities
        .query(&articles().offset(u64::MAX))
        .await
        .expect("page");
    assert!(far.items.is_empty());
}

#[corlith_db::test]
async fn injection_attempts_through_every_input_are_inert(db: Db) {
    let f = seeded(db).await;
    let payloads = [
        "' OR '1'='1",
        "'; DROP TABLE entities; --",
        "\") OR 1=1 --",
        "%' OR title LIKE '%",
        "\\'; SELECT pg_sleep(5); --",
        "$1",
        "' UNION SELECT * FROM config --",
    ];
    for payload in payloads {
        assert!(
            titles(&f, articles().title_contains(payload))
                .await
                .is_empty(),
            "{payload}"
        );
        for condition in [
            Condition::Eq(json!(payload)),
            Condition::In(vec![json!(payload), json!(1), json!(false), json!(null)]),
            Condition::Contains(payload.into()),
        ] {
            assert!(
                titles(&f, articles().field(name("body"), condition.clone()))
                    .await
                    .is_empty(),
                "{payload} via {condition:?}"
            );
        }
        // Ne and IsNull invert matches; they still only see real values.
        assert_eq!(
            titles(
                &f,
                articles().field(name("body"), Condition::Ne(json!(payload)))
            )
            .await
            .len(),
            4
        );
        // Objects and lists cannot be compared at all, payload or not.
        assert!(matches!(
            f.entities
                .query(&articles().field(
                    name("body"),
                    Condition::In(vec![json!(payload), json!({ "x": payload })])
                ))
                .await,
            Err(corlith_core::Error::Validation(_))
        ));
        // Identifiers cannot carry it: subtypes, field names and sort fields are MachineNames.
        assert!(MachineName::new(payload).is_err());
    }
    // A stored payload is data too: create an entity whose values are payloads and find it.
    let stored = f
        .create(
            "content",
            "article",
            payloads[1],
            json!({ "body": payloads[0], "tags": payloads }),
        )
        .await;
    let found = f
        .entities
        .query(
            &articles()
                .title_contains(payloads[1])
                .field(name("body"), Condition::Eq(json!(payloads[0]))),
        )
        .await
        .expect("query");
    assert_eq!(found.items, [stored]);
    assert_eq!(
        titles(
            &f,
            articles().field(name("tags"), Condition::Eq(json!(payloads[6])))
        )
        .await,
        [payloads[1]]
    );
    // Field names that exist nowhere simply match nothing (or everything, for IsNull).
    assert!(
        titles(
            &f,
            articles().field(name("no_such_field"), Condition::IsNotNull)
        )
        .await
        .is_empty()
    );
    assert_eq!(
        titles(
            &f,
            articles().field(name("no_such_field"), Condition::IsNull)
        )
        .await
        .len(),
        5
    );
    assert_eq!(f.entity_count().await, 7, "tables intact");
    let config_rows = common::count(&f.db, "config", None).await;
    assert_eq!(config_rows, 3);
}

#[corlith_db::test]
async fn quantifiers_on_multi_valued_fields(db: Db) {
    use corlith_entity::Quantifier::{All, Any, None};

    let f = seeded(db).await;
    let q = |field: &str, quantifier, condition| {
        articles().field_quantified(name(field), quantifier, condition)
    };
    let db = || Condition::Eq(json!("db"));
    // Any is the default.
    assert_eq!(
        titles(&f, q("tags", Any, db())).await,
        titles(&f, articles().field(name("tags"), db())).await
    );
    assert_eq!(
        titles(&f, q("tags", Any, Condition::Ne(json!("db")))).await,
        ["Delta", "Gamma"]
    );
    // All holds vacuously for an empty field; add IsNotNull to require values.
    assert_eq!(
        titles(&f, q("tags", All, db())).await,
        ["Delta", "Gamma", "beta_test"]
    );
    assert_eq!(
        titles(
            &f,
            q("tags", All, db()).field(name("tags"), Condition::IsNotNull)
        )
        .await,
        ["beta_test"]
    );
    assert_eq!(titles(&f, q("tags", None, db())).await, ["Delta", "Gamma"]);
    assert_eq!(
        titles(&f, q("tags", None, Condition::Eq(json!("rust")))).await,
        ["Delta", "Gamma", "beta_test"]
    );
    assert_eq!(
        titles(&f, q("tags", All, Condition::Ne(json!("rust")))).await,
        ["Delta", "Gamma", "beta_test"]
    );
    assert_eq!(
        titles(&f, q("tags", All, Condition::Contains("S".into()))).await,
        ["Delta", "Gamma"]
    );
    assert_eq!(
        titles(&f, q("tags", None, Condition::In(vec![json!("rust")]))).await,
        ["Delta", "Gamma", "beta_test"]
    );
    assert_eq!(
        titles(&f, q("rating", All, Condition::Gt(5.into()))).await,
        ["Alpha 100%", "Delta", "Gamma"]
    );
    for (quantifier, bound) in [
        (All, Condition::Gte(3.into())),
        (All, Condition::Lte(10.into())),
    ] {
        assert_eq!(titles(&f, q("rating", quantifier, bound)).await.len(), 4);
    }
    assert_eq!(
        titles(&f, q("rating", None, Condition::Lt(5.into()))).await,
        ["Alpha 100%", "Delta", "Gamma"]
    );
    assert_eq!(
        titles(
            &f,
            q(
                "published_on",
                All,
                Condition::Lt(at("2024-12-31T00:00:00Z").into())
            )
        )
        .await,
        ["Alpha 100%", "Delta", "beta_test"]
    );
    assert_eq!(
        titles(&f, q("tags", All, Condition::IsNotNull)).await.len(),
        4
    );
    assert_eq!(
        titles(&f, q("tags", None, Condition::IsNotNull)).await,
        ["Delta", "Gamma"]
    );
    assert_eq!(
        titles(&f, q("tags", All, Condition::IsNull)).await,
        ["Delta", "Gamma"]
    );
    assert_eq!(
        titles(&f, q("tags", None, Condition::IsNull)).await.len(),
        4
    );
}

#[corlith_db::test]
async fn restrictions_only_ever_narrow(db: Db) {
    use corlith_entity::{FieldRestriction, Quantifier, Restriction};

    let f = seeded(db).await;
    let all = || EntityQuery::new(name("content"));
    let alpha = f
        .entities
        .query(&articles().title_contains("Alpha"))
        .await
        .expect("q")
        .items
        .remove(0);
    let cases: Vec<(Restriction, Vec<&str>)> = vec![
        (Restriction::Status(true), vec![]),
        (
            Restriction::Status(false),
            vec!["A page", "Alpha 100%", "Delta", "Gamma", "beta_test"],
        ),
        (Restriction::Subtypes(vec![name("page")]), vec!["A page"]),
        (Restriction::Subtypes(vec![]), vec![]),
        (Restriction::Ids(vec![alpha.id]), vec!["Alpha 100%"]),
        (Restriction::Ids(vec![]), vec![]),
        (Restriction::Owner(Uuid::now_v7()), vec![]),
        (
            Restriction::Not(Box::new(Restriction::Owner(Uuid::now_v7()))),
            vec!["A page", "Alpha 100%", "Delta", "Gamma", "beta_test"],
        ),
        (
            Restriction::Field(FieldRestriction {
                name: name("tags"),
                quantifier: Quantifier::Any,
                condition: Condition::Eq(json!("db")),
            }),
            vec!["Alpha 100%", "beta_test"],
        ),
        (
            Restriction::Not(Box::new(Restriction::Field(FieldRestriction {
                name: name("tags"),
                quantifier: Quantifier::Any,
                condition: Condition::Eq(json!("db")),
            }))),
            vec!["A page", "Delta", "Gamma"],
        ),
        (Restriction::AnyOf(vec![]), vec![]),
        (
            Restriction::AllOf(vec![]),
            vec!["A page", "Alpha 100%", "Delta", "Gamma", "beta_test"],
        ),
        (
            Restriction::AnyOf(vec![
                Restriction::Subtypes(vec![name("page")]),
                Restriction::Ids(vec![alpha.id]),
            ]),
            vec!["A page", "Alpha 100%"],
        ),
        (
            Restriction::AllOf(vec![
                Restriction::Subtypes(vec![name("article")]),
                Restriction::Not(Box::new(Restriction::Ids(vec![alpha.id]))),
            ]),
            vec!["Delta", "Gamma", "beta_test"],
        ),
    ];
    for (restriction, expected) in cases {
        let query = all().restrict(restriction.clone());
        assert_eq!(titles(&f, query.clone()).await, expected, "{restriction:?}");
        let page = f.entities.query(&query).await.expect("q");
        assert_eq!(
            page.total,
            expected.len() as u64,
            "totals are restricted too"
        );
    }
    // A restriction never undoes the query's own filters.
    let wide = articles().restrict(Restriction::AnyOf(vec![
        Restriction::Subtypes(vec![name("page")]),
        Restriction::AllOf(vec![]),
    ]));
    assert_eq!(titles(&f, wide).await.len(), 4);
}

/// Register a `restrict_query` handler replying `reply`.
fn restrict_with(f: &Fixture, hook: String, provider: &str, reply: Value) {
    f.hooks.register(
        hook,
        provider.to_owned(),
        0,
        corlith_core::handler_fn(move |_| {
            let reply = reply.clone();
            async move { Ok(reply) }
        }),
    );
}

#[corlith_db::test]
async fn restrict_query_hooks_cannot_widen_a_query(db: Db) {
    use corlith_core::{Error, handler_fn};
    use corlith_entity::EntityHook;
    use std::sync::{Arc, Mutex};

    let f = seeded(db).await;
    let hook = EntityHook::RestrictQuery;
    let content = name("content");
    let seen = f.record(hook.name());

    // A handler that tampers with its payload and echoes it gains nothing.
    f.hooks.register(
        hook.name(),
        "tamperer",
        0,
        handler_fn(|mut payload: Value| async move {
            payload["query"]["subtypes"] = json!([]);
            payload["query"]["limit"] = json!(100_000);
            payload["entity_type"] = json!("term");
            Ok(payload)
        }),
    );
    // One handler narrows; a later one replies "no restrictions" and one tries to OR
    // everything back in. Neither undoes the first.
    restrict_with(
        &f,
        hook.for_type(&content),
        "tenant",
        json!({ "restrictions": [
            { "field": { "name": "tags", "condition": { "op": "eq", "value": "db" } } }
        ]}),
    );
    restrict_with(
        &f,
        hook.for_type(&content),
        "eraser",
        json!({ "restrictions": [] }),
    );
    restrict_with(
        &f,
        hook.name().to_owned(),
        "widener",
        json!({ "restrictions": [
            { "any_of": [ { "all_of": [] }, { "subtypes": ["page", "article"] } ] },
            { "not": { "any_of": [] } }
        ]}),
    );
    let query = articles()
        .limit(1)
        .with_context(json!({ "account": "editor" }));
    let page = f.entities.query(&query).await.expect("query");
    assert_eq!(page.total, 2);
    assert_eq!(page.limit, 1, "limit untouched");
    assert_eq!(page.items.len(), 1);

    let seen_payload = seen.lock().expect("lock")[0].clone();
    assert_eq!(seen_payload["entity_type"], json!("content"));
    assert_eq!(seen_payload["subtype"], Value::Null);
    assert_eq!(seen_payload["context"], json!({ "account": "editor" }));
    assert_eq!(seen_payload["query"]["subtypes"], json!(["article"]));
    assert_eq!(seen_payload["query"]["limit"], json!(1));

    // Subtype-scoped handlers restrict only their subtype's rows, even in wider queries.
    f.hooks.remove_provider("tenant");
    restrict_with(
        &f,
        hook.for_subtype(&content, &name("article")),
        "hide_articles",
        json!({ "restrictions": [{ "status": true }] }),
    );
    assert_eq!(
        titles(&f, EntityQuery::new(content.clone())).await,
        ["A page"]
    );
    let subtype_payloads = f.record(&hook.for_subtype(&content, &name("page")));
    titles(&f, EntityQuery::new(content.clone())).await;
    assert_eq!(
        subtype_payloads.lock().expect("lock")[0]["subtype"],
        json!("page")
    );
    // Other entity types' hooks do not apply.
    restrict_with(
        &f,
        hook.for_type(&name("term")),
        "terms_only",
        json!({ "restrictions": [{ "ids": [] }] }),
    );
    assert_eq!(
        titles(&f, EntityQuery::new(content.clone())).await,
        ["A page"]
    );
    assert!(titles(&f, EntityQuery::new(name("term"))).await.is_empty());

    // Fail closed: errors, malformed replies and oversized restrictions refuse the query.
    let attempts: Vec<(&str, Value)> = vec![
        ("not_a_list", json!({ "restrictions": { "status": true } })),
        (
            "unknown_kind",
            json!({ "restrictions": [{ "everything": true }] }),
        ),
        (
            "bad_field",
            json!({ "restrictions": [
                { "field": { "name": "x'; DROP TABLE entities; --", "condition": { "op": "eq", "value": 1 } } }
            ]}),
        ),
        (
            "bad_op",
            json!({ "restrictions": [
                { "field": { "name": "tags", "condition": { "op": "like", "value": "%" } } }
            ]}),
        ),
        (
            "too_big",
            json!({ "restrictions": [{ "ids": vec![Uuid::nil(); corlith_entity::MAX_RESTRICTION_SIZE] }] }),
        ),
    ];
    for (provider, reply) in attempts {
        restrict_with(&f, hook.name().to_owned(), provider, reply);
        assert!(
            matches!(f.entities.query(&articles()).await, Err(Error::Plugin(_))),
            "{provider}"
        );
        f.hooks.remove_provider(provider);
    }
    let calls = Arc::new(Mutex::new(0));
    let counter = Arc::clone(&calls);
    f.hooks.register(
        hook.name(),
        "denier",
        0,
        handler_fn(move |_| {
            let counter = Arc::clone(&counter);
            async move {
                *counter.lock().expect("lock") += 1;
                Err(Error::access_denied("no listing"))
            }
        }),
    );
    assert!(matches!(
        f.entities.query(&articles()).await,
        Err(Error::AccessDenied(_))
    ));
    assert_eq!(*calls.lock().expect("lock"), 1);
    f.hooks.remove_provider("denier");

    // Values inside restrictions are bound, never spliced.
    restrict_with(
        &f,
        hook.name().to_owned(),
        "evil_value",
        json!({ "restrictions": [
            { "field": { "name": "body", "condition": { "op": "contains", "value": "'; DROP TABLE entities; --" } } }
        ]}),
    );
    assert!(titles(&f, articles()).await.is_empty());
    assert_eq!(f.entity_count().await, 6);
}
