//! Plugins' records (interface 0.3) in the database: held to the reference implementation,
//! then their quotas, bounds, uniqueness and isolation through a real guest, their expiry,
//! what they keep about people, and what an upgrade and an uninstall do to them.

use std::sync::Arc;
use std::time::Duration;

use corlith_cache::ManualClock;
use corlith_core::Identifier;
use corlith_db::sea_query::{Expr, ExprTrait, Func, Query as Sql};
use corlith_db::{Db, Tx};
use corlith_kernel::AppBuilder;
use corlith_kernel::governance::plugins::{install, uninstall};
use corlith_kernel::governance::{Actor, AuditQuery, audit_log};
use corlith_kernel::plugin_personal;
use corlith_kernel::plugin_records::{prune, service_of};
use corlith_plugin::RecordsService;
use corlith_plugin::records::{
    ABSENT, Aggregate, Change, Collection, Every, Groups, Increment, MeasureOp, MemoryRecords, Op,
    Page, Query,
};
use corlith_plugin::services::ServiceError;
use serde_json::{Value, json};

mod common_clerk;
use common_clerk::*;

async fn plain(db: Db) -> corlith_kernel::App {
    AppBuilder::testing(db).build().await.expect("builds")
}

fn things() -> Collection {
    serde_json::from_value(json!({
        "indexes": {
            "name": "text", "count": "integer", "size": "number", "on": "boolean", "at": "time",
            "code": "text",
        },
        "unique": ["code"],
    }))
    .expect("declaration")
}

/// Values on every edge of ordering: negative, large, missing, null, accents, spaces, `%`.
fn sample() -> Vec<(&'static str, Value)> {
    vec![
        (
            "a",
            json!({"name": "Zoe", "count": -5, "size": -1.25, "on": true, "at": "2026-03-01T10:15:00Z", "code": "1"}),
        ),
        (
            "b",
            json!({"name": "zoe", "count": 10, "size": 0.5, "on": false, "at": "2026-03-01T10:45:00Z", "code": "2"}),
        ),
        (
            "B",
            json!({"name": "zoe ", "count": 9, "size": 1e300, "at": "2026-03-08T00:00:00Z"}),
        ),
        (
            "c%",
            json!({"name": "été_%", "count": i64::MAX, "on": true, "at": "2026-12-31T23:59:59Z"}),
        ),
        (
            "d",
            json!({"name": "", "count": 0, "size": 0.1, "at": null, "free": [1, "\u{0}"]}),
        ),
        (
            "e",
            json!({"count": i64::MIN, "size": 0.2, "on": false, "at": "2027-01-01T00:00:00Z"}),
        ),
        ("ü", json!({"name": "Zo", "size": 1e-9, "on": true})),
        ("z z", json!({})),
    ]
}

fn code<T: std::fmt::Debug>(result: Result<T, ServiceError>) -> &'static str {
    result.expect_err("refused").code
}

/// The store and the reference, given the same calls.
struct Both {
    store: Arc<dyn RecordsService>,
    memory: MemoryRecords,
    plugin: Identifier,
    collection: Collection,
}

impl Both {
    async fn put(&mut self, id: &str, value: &Value, expected: Option<u64>) {
        let (store, memory) = (
            self.store
                .put(
                    &self.plugin,
                    "things",
                    &self.collection,
                    id,
                    value.clone(),
                    expected,
                )
                .await,
            self.memory
                .put("things", &self.collection, id, value.clone(), expected),
        );
        assert_eq!(
            store.map_err(|error| error.code),
            memory.map_err(|error| error.code),
            "put {id} {value}"
        );
    }

    async fn query(&self, query: Query) -> Page {
        let mut memory = self
            .memory
            .query("things", &self.collection, &query)
            .expect("the reference answers");
        let store = self
            .store
            .query(&self.plugin, "things", &self.collection, query.clone())
            .await
            .unwrap_or_else(|error| panic!("{query:?}: {error}"));
        assert_eq!(store.items, memory.items, "{query:?}");
        assert_eq!(store.next.is_some(), memory.next.is_some(), "{query:?}");
        memory.next = store.next;
        memory
    }

    /// Everything but the versions is the same in both.
    async fn same_records(&self) {
        let query = Query::new();
        let memory = self.memory.query("things", &self.collection, &query);
        let store = self
            .store
            .query(&self.plugin, "things", &self.collection, query);
        let plain = |page: Page| -> Vec<(String, Value)> {
            let items = page.items.into_iter();
            items.map(|item| (item.id, item.value)).collect()
        };
        assert_eq!(
            plain(store.await.expect("the store answers")),
            plain(memory.expect("the reference answers"))
        );
    }

    async fn same_words(&self) {
        for words in [
            "",
            "-",
            "été",
            "ÉTÉ par",
            "paris",
            "aris",
            "istan",
            "i",
            "i\u{307}z",
            "x",
            "y%",
            "4",
            "2",
            "lost",
            "again paris",
            "42 z",
        ] {
            let query = Query::new().matching(words).sort("count", true);
            let memory = self.memory.query("things", &self.collection, &query);
            let store = self
                .store
                .search(&self.plugin, "things", &self.collection, query);
            let ids = |page: Page| -> Vec<String> {
                page.items.into_iter().map(|item| item.id).collect()
            };
            assert_eq!(
                store.await.map(ids).map_err(|error| error.code),
                memory.map(ids).map_err(|error| error.code),
                "{words:?} in {:?}",
                self.collection.searchable
            );
        }
    }

    async fn aggregate(&self, aggregate: Aggregate) {
        let memory = self
            .memory
            .aggregate("things", &self.collection, &aggregate)
            .map_err(|error| error.code);
        let store = self
            .store
            .aggregate(&self.plugin, "things", &self.collection, aggregate.clone())
            .await
            .map_err(|error| error.code);
        assert_eq!(
            store.map(comparable),
            memory.map(comparable),
            "{aggregate:?}"
        );
    }
}

/// Groups in one order (the order of groups is the host's), every number as a float.
fn comparable(groups: Groups) -> (Vec<String>, bool) {
    fn floats(value: Value) -> Value {
        match value {
            Value::Number(number) => json!(number.as_f64()),
            Value::Object(map) => map
                .into_iter()
                .map(|(key, value)| (key, floats(value)))
                .collect(),
            other => other,
        }
    }
    let mut lines: Vec<String> = groups
        .groups
        .into_iter()
        .map(|group| floats(serde_json::to_value(group).expect("JSON")).to_string())
        .collect();
    lines.sort();
    (lines, groups.truncated)
}

/// Batches that succeed or fail at any change, and searches before and after the searchable
/// fields are declared anew.
#[corlith_db::test]
async fn batches_and_searches_behave_as_the_reference(db: Db) {
    let app = plain(db).await;
    let mut collection = things();
    collection.searchable = vec!["name".into()];
    let mut both = Both {
        store: service_of(app.context()),
        memory: MemoryRecords::new(),
        plugin: id("shop"),
        collection,
    };
    let words = |id: &str, name: &str, code: &str| {
        json!({ "op": "put", "collection": "things", "id": id,
                "value": { "name": name, "code": code, "count": 1 } })
    };
    let count = |id: &str, by: i64| {
        json!({ "op": "increment", "collection": "things", "id": id,
                "change": { "field": "count", "by": by, "floor": 0 } })
    };
    let delete = |id: &str, expected: Option<u64>| json!({ "op": "delete", "collection": "things", "id": id, "expected": expected });
    let batches = [
        json!([
            words("a", "Été à Paris", "1"),
            words("b", "ISTANBUL İzmir", "2")
        ]),
        json!([words("c", "x_y%z 42", "3"), count("a", 4), count("a", -5)]),
        // Each of these fails, after changes that would have worked.
        json!([words("d", "lost", "4"), count("a", -1)]),
        json!([delete("a", None), count("a", 1)]),
        json!([words("d", "lost", "4"), words("e", "lost", "4")]),
        json!([count("c", 1), delete("b", Some(99))]),
        json!([count("c", 1), delete("nobody", Some(1))]),
        // A value given up in the same batch is free again.
        json!([
            delete("a", None),
            words("f", "Paris again", "1"),
            delete("a", Some(ABSENT))
        ]),
    ];
    let declared = |collection: &Collection| {
        std::collections::BTreeMap::from([("things".to_owned(), collection.clone())])
    };
    for batch in batches {
        let changes: Vec<Change> = serde_json::from_value(batch.clone()).expect("changes");
        let declared = declared(&both.collection);
        let store = both.store.batch(&both.plugin, &declared, changes.clone());
        let store = store.await.map_err(|error| error.code);
        let memory = both.memory.batch(&declared, &changes);
        let memory = memory.map_err(|error| error.code);
        // Versions only have to grow: a refused batch may use some up in either.
        let shape = |done: Result<Vec<_>, _>| done.map(|done| done.len());
        assert_eq!(shape(store), shape(memory), "{batch}");
        both.same_records().await;
        both.same_words().await;
    }
    // Declared anew: other fields, then none, then the first again.
    for searchable in [vec!["name", "code"], vec!["code"], vec!["name"]] {
        both.collection.searchable = searchable.into_iter().map(str::to_owned).collect();
        both.same_words().await;
    }
}

#[corlith_db::test]
async fn the_store_behaves_as_the_reference(db: Db) {
    let app = plain(db).await;
    let mut both = Both {
        store: service_of(app.context()),
        memory: MemoryRecords::new(),
        plugin: id("shop"),
        collection: things(),
    };
    for (id, value) in sample() {
        both.put(id, &value, Some(ABSENT)).await;
    }
    // Compare and swap, unique values, replaced and deleted records.
    both.put("a", &json!({"code": "1"}), Some(ABSENT)).await;
    both.put("a", &json!({"code": "2"}), None).await;
    both.put("new", &json!({"code": "1"}), None).await;
    both.put("gone", &json!({}), Some(77)).await;
    let first = sample().remove(0).1;
    both.put("a", &first, Some(1)).await;
    both.put("a", &first, Some(1)).await;
    for (id, expected) in [
        ("a", Some(1)),
        ("z z", None),
        ("z z", None),
        ("z z", Some(ABSENT)),
    ] {
        let store = both
            .store
            .delete(&both.plugin, "things", id, expected)
            .await;
        let memory = both.memory.delete("things", id, expected);
        assert_eq!(
            store.map_err(|error| error.code),
            memory.map_err(|error| error.code),
            "{id}"
        );
    }
    both.put("z z", &json!({"code": "3"}), Some(ABSENT)).await;
    let stored = both
        .store
        .get(&both.plugin, "things", "d")
        .await
        .expect("reads");
    assert_eq!(stored, both.memory.get("things", "d").expect("reads"));

    let mut queries = vec![Query::new()];
    for (field, values) in [
        ("name", json!(["zoe", "Zoe", "", "été_%", "absent"])),
        ("count", json!([-5, 0, 9, 10, i64::MAX])),
        ("size", json!([-1.25, 0.1, 0.5, 1, 1e300])),
        ("on", json!([true, false])),
        (
            "at",
            json!(["2026-03-01T10:45:00Z", "2027-01-01T00:00:00Z"]),
        ),
    ] {
        for value in values.as_array().expect("list") {
            for op in [Op::Eq, Op::Ne, Op::Lt, Op::Lte, Op::Gt, Op::Gte] {
                queries.push(Query::new().with(field, op, value.clone()));
            }
        }
        queries.push(Query::new().with(field, Op::In, values));
        queries.push(Query::new().with(field, Op::In, json!([])));
        queries.push(Query::new().with(field, Op::Missing, Value::Null));
        queries.push(Query::new().with(field, Op::Present, Value::Null));
        for descending in [false, true] {
            queries.push(Query::new().sort(field, descending));
            queries.push(
                Query::new()
                    .with("on", Op::Present, Value::Null)
                    .sort(field, descending),
            );
        }
    }
    for prefix in ["Zo", "zoe ", "é", "%", "_", ""] {
        queries.push(Query::new().with("name", Op::StartsWith, prefix));
    }
    for query in queries {
        both.query(query.clone()).await;
        // Page by page the same, each page from the store's own cursor.
        let mut seen = Vec::new();
        let mut cursor = None;
        loop {
            let page = both
                .store
                .query(
                    &both.plugin,
                    "things",
                    &both.collection,
                    query.clone().limit(3).after(cursor),
                )
                .await
                .expect("a page");
            seen.extend(page.items);
            cursor = page.next;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(seen, both.query(query.limit(200)).await.items);
    }

    let measures = || {
        Aggregate::count()
            .measure("low", MeasureOp::Min, Some("count"))
            .measure("high", MeasureOp::Max, Some("size"))
            .measure("first", MeasureOp::Min, Some("at"))
            .measure("last_name", MeasureOp::Max, Some("name"))
            .measure("any", MeasureOp::Max, Some("on"))
    };
    let mut aggregates = vec![
        measures(),
        measures().group_by("on"),
        measures().group_by("name").group_by("on"),
        measures().group_by("size"),
        measures().with("name", Op::Eq, "nobody"),
        measures().with("name", Op::Eq, "nobody").group_by("on"),
        Aggregate::count()
            .measure("sum", MeasureOp::Sum, Some("count"))
            .with("count", Op::Gte, 9),
        Aggregate::count()
            .measure("sum", MeasureOp::Sum, Some("size"))
            .measure("avg", MeasureOp::Avg, Some("size"))
            .with("size", Op::Lt, 1.0),
        Aggregate::count()
            .measure("avg", MeasureOp::Avg, Some("count"))
            .with("count", Op::Lt, 100)
            .with("count", Op::Gt, -100),
    ];
    for every in [
        Every::Hour,
        Every::Day,
        Every::Week,
        Every::Month,
        Every::Year,
    ] {
        aggregates.push(measures().every("at", every));
        aggregates.push(measures().every("at", every).group_by("on"));
    }
    for aggregate in aggregates {
        both.aggregate(aggregate).await;
    }
    // In order: the largest first, or by time; limited, and said so.
    let run = |aggregate: Aggregate| {
        let both = &both;
        async move {
            both.store
                .aggregate(&both.plugin, "things", &both.collection, aggregate)
                .await
                .expect("answers")
        }
    };
    // The largest and the smallest integer are both in this sum, which fits. (The reference adds
    // in the order of the ids and gives up on the way.)
    let sum = run(Aggregate::count().measure("sum", MeasureOp::Sum, Some("count"))).await;
    assert_eq!(sum.groups[0].values["sum"], json!(-5 + 10 + 9 - 1));
    let largest = run(Aggregate::count().group_by("on").largest("count", 1)).await;
    assert!(largest.truncated);
    // Three without a value and three `true`: a tie keeps the order of the keys.
    assert_eq!(largest.groups[0].key["on"], Value::Null);
    let mut two = Aggregate::count().every("at", Every::Month);
    two.limit = Some(2);
    let months = run(two).await;
    assert!(months.truncated);
    let buckets: Vec<_> = months
        .groups
        .iter()
        .map(|group| group.bucket.as_deref())
        .collect();
    assert_eq!(buckets, [None, Some("2026-03-01T00:00:00Z")]);

    for (id, change) in [
        ("a", Increment::new("count", 5).ceiling(0)),
        ("a", Increment::new("count", 1).ceiling(0)),
        ("a", Increment::new("count", -1).floor(0)),
        ("ü", Increment::new("count", 3)),
        ("c%", Increment::new("count", 1)),
        ("nobody", Increment::new("count", 1)),
    ] {
        let store = both
            .store
            .increment(&both.plugin, "things", &both.collection, id, change.clone())
            .await;
        let memory = both
            .memory
            .increment("things", &both.collection, id, &change);
        assert_eq!(
            store.map_err(|error| error.code),
            memory.map_err(|error| error.code),
            "{id} {change:?}"
        );
    }
    both.query(Query::new().with("count", Op::Eq, 3)).await;

    // What only a database refuses, and cursors nobody made.
    let nul = json!({"name": "a\u{0}b"});
    let put = both
        .store
        .put(&both.plugin, "things", &both.collection, "nul", nul, None);
    assert_eq!(code(put.await), "invalid");
    for cursor in ["", "{}", r#"{"key":"a\u0000","id":"x"}"#] {
        let query = Query::new().after(Some(cursor.into()));
        let page = both
            .store
            .query(&both.plugin, "things", &both.collection, query);
        assert_eq!(code(page.await), "invalid", "{cursor}");
    }
}

#[corlith_db::test]
async fn a_package_reaches_only_its_own_records(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    hire(ctx, "rival").await;
    let order = json!({"do": "put", "in": "orders", "id": "1",
        "value": {"number": "7", "email": "ann@example.com", "total": 500}});
    let version = done(ctx, "clerk", order.clone()).await;

    let get = json!({"do": "get", "in": "orders", "id": "1"});
    let query = json!({"do": "query", "in": "orders", "query": {}});
    let count = json!({"do": "aggregate", "in": "orders",
        "aggregate": {"measures": {"count": {"op": "count"}}}});
    assert_eq!(done(ctx, "rival", get.clone()).await, Value::Null);
    assert_eq!(done(ctx, "rival", query.clone()).await["items"], json!([]));
    let counted = done(ctx, "rival", count).await;
    assert_eq!(counted["groups"][0]["values"]["count"], json!(0));
    let delete = json!({"do": "delete", "in": "orders", "id": "1"});
    assert_eq!(done(ctx, "rival", delete).await, json!(false));
    let add = json!({"do": "increment", "in": "orders", "id": "1",
        "change": {"field": "total", "by": 1}});
    assert_eq!(refused(ctx, "rival", add).await, "not_found");
    // The same id and the same unique value are free for it, and stay its own.
    done(ctx, "rival", order).await;
    let mine = done(ctx, "clerk", get).await;
    assert_eq!(mine["version"], version);
    // Naming the other in the collection or the id is only a strange name.
    for (name, id) in [("rival:orders", "1"), ("../rival/orders", "1")] {
        let reach = json!({"do": "get", "in": name, "id": id});
        assert_eq!(refused(ctx, "clerk", reach).await, "invalid");
    }
    // A cursor of one is no way into the other.
    for number in 2..5 {
        let more = json!({"do": "put", "in": "orders", "id": format!("c{number}"), "value": {}});
        done(ctx, "clerk", more).await;
    }
    let page = json!({"do": "query", "in": "orders", "query": {"limit": 1}});
    let cursor = done(ctx, "clerk", page).await["next"].take();
    let next = json!({"do": "query", "in": "orders", "query": {"cursor": cursor}});
    assert_eq!(done(ctx, "rival", next).await["items"], json!([]));
}

#[corlith_db::test]
async fn quotas_hold_per_package(db: Db) {
    let app = app_with(db, |builder| {
        builder.settings(|settings| {
            settings.plugins.quotas.max_records = 3;
            settings.plugins.quotas.max_record_bytes = 4_000;
        })
    })
    .await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    hire(ctx, "rival").await;
    let put =
        |id: &str, value: Value| json!({"do": "put", "in": "seats", "id": id, "value": value});
    // Twelve at once: three find room.
    let calls = (0..12).map(|n| tell(ctx, "clerk", put(&format!("s{n}"), json!({"free": 1}))));
    let answers = together(calls).await;
    let kept = answers
        .iter()
        .filter(|answer| answer["ok"].is_u64())
        .count();
    assert_eq!(kept, 3, "{answers:?}");
    assert!(
        answers
            .iter()
            .all(|answer| answer["ok"].is_u64() || answer["error"] == "limit"),
        "{answers:?}"
    );
    // Another collection is the same quota; another package has its own.
    let elsewhere = json!({"do": "put", "in": "runs", "id": "x", "value": {}});
    assert_eq!(refused(ctx, "clerk", elsewhere).await, "limit");
    done(ctx, "rival", put("s", json!({"free": 1}))).await;
    // What is there can still change, within the bytes; room given back is room again.
    let held = done(
        ctx,
        "clerk",
        json!({"do": "query", "in": "seats", "query": {}}),
    )
    .await;
    let one = held["items"][0]["id"].as_str().expect("id").to_owned();
    done(ctx, "clerk", put(&one, json!({"free": 2}))).await;
    let long = json!({"text": "x".repeat(4_100)});
    assert_eq!(refused(ctx, "clerk", put(&one, long)).await, "limit");
    done(
        ctx,
        "clerk",
        json!({"do": "delete", "in": "seats", "id": one}),
    )
    .await;
    done(ctx, "clerk", put("again", json!({"free": 1}))).await;
    assert_eq!(refused(ctx, "clerk", put("more", json!({}))).await, "limit");
}

#[corlith_db::test]
async fn increments_at_once_never_pass_their_bounds(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    done(
        ctx,
        "clerk",
        json!({"do": "put", "in": "seats", "id": "hall", "value": {"free": 5, "note": "kept"}}),
    )
    .await;
    let take = json!({"do": "increment", "in": "seats", "id": "hall",
        "change": {"field": "free", "by": -1, "floor": 0}});
    let answers = together((0..20).map(|_| tell(ctx, "clerk", take.clone()))).await;
    let mut left: Vec<i64> = answers
        .iter()
        .filter_map(|answer| answer["ok"].as_i64())
        .collect();
    left.sort_unstable();
    assert_eq!(left, [0, 1, 2, 3, 4], "{answers:?}");
    let conflicts = answers
        .iter()
        .filter(|answer| answer["error"] == "conflict")
        .count();
    assert_eq!(conflicts, 15, "{answers:?}");
    let hall = json!({"do": "get", "in": "seats", "id": "hall"});
    let hall = done(ctx, "clerk", hall).await;
    assert_eq!(hall["value"], json!({"free": 0, "note": "kept"}));

    // One unique value, asked for by many at once, is one record's.
    let claims = (0..10).map(|n| {
        let claim = json!({"do": "create", "in": "orders", "id": format!("o{n}"),
            "value": {"number": "42"}});
        tell(ctx, "clerk", claim)
    });
    let answers = together(claims).await;
    let won = answers
        .iter()
        .filter(|answer| answer["ok"].is_u64())
        .count();
    assert_eq!(won, 1, "{answers:?}");
}

async fn rows(db: &Db, table: &'static str) -> i64 {
    let count = Sql::select()
        .expr(Func::count(Expr::col(corlith_db::sea_query::Asterisk)))
        .from(table)
        .to_owned();
    let (rows,): (i64,) = db.fetch_one(&count).await.expect("counts");
    rows
}

#[corlith_db::test]
async fn records_expire_when_not_written_for_their_days(db: Db) {
    let clock = ManualClock::fixed();
    let shared = Arc::clone(&clock);
    let app = app_with(db, move |builder| builder.clock(shared)).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    let put = |name: &str, id: &str| json!({"do": "put", "in": name, "id": id, "value": {}});
    for call in [
        put("orders", "old"),
        put("orders", "kept"),
        put("seats", "s"),
    ] {
        done(ctx, "clerk", call).await;
    }
    clock.advance(Duration::from_secs(60 * 24 * 3600));
    done(ctx, "clerk", put("orders", "kept")).await;
    assert_eq!(prune(ctx).await.expect("prunes"), 0);
    clock.advance(Duration::from_secs(31 * 24 * 3600));
    assert_eq!(prune(ctx).await.expect("prunes"), 1);
    let orders = json!({"do": "query", "in": "orders", "query": {}});
    let left = done(ctx, "clerk", orders).await;
    assert_eq!(left["items"].as_array().expect("items").len(), 1);
    assert_eq!(left["items"][0]["id"], "kept");
    // `seats` names no days.
    clock.advance(Duration::from_secs(4_000 * 24 * 3600));
    assert_eq!(prune(ctx).await.expect("prunes"), 1);
    assert_eq!(rows(&ctx.db, "plugin_records").await, 1);
}

#[corlith_db::test]
async fn what_is_kept_about_a_person_is_exported_and_erased(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    for name in ["clerk", "rival"] {
        hire(ctx, name).await;
        for (id, email) in [("1", "Ann@Example.com"), ("2", "bob@example.com")] {
            let value = json!({"email": email, "note": id});
            let put = json!({"do": "put", "in": "orders", "id": id, "value": value});
            done(ctx, name, put).await;
        }
    }
    let found = plugin_personal::export(ctx, &operator, " ann@example.com")
        .await
        .expect("exports");
    assert_eq!(found.messages, []);
    let found = found.records;
    let places: Vec<_> = found
        .iter()
        .map(|record| (record.plugin.as_str(), record.id.as_str()))
        .collect();
    assert_eq!(places, [("clerk", "1"), ("rival", "1")]);
    assert_eq!(found[0].value["email"], "Ann@Example.com");
    // Nobody without the right, or without having said who they are again.
    for actor in [
        Actor::user(uuid::Uuid::now_v7()),
        Actor::plugin(id("clerk")),
    ] {
        assert!(
            plugin_personal::export(ctx, &actor, "ann@example.com")
                .await
                .is_err()
        );
        assert!(
            plugin_personal::erase(ctx, &actor, "ann@example.com")
                .await
                .is_err()
        );
    }
    assert_eq!(
        plugin_personal::erase(ctx, &operator, "ann@example.com")
            .await
            .expect("erases")
            .records,
        2
    );
    let left = plugin_personal::export(ctx, &operator, "ann@example.com").await;
    assert_eq!(left.expect("exports").records, []);
    assert_eq!(rows(&ctx.db, "plugin_records").await, 2);
    let audit = audit_log(
        ctx,
        &AuditQuery {
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    let said = format!("{audit:?}");
    assert!(said.contains("personal.erase"), "{said}");
    assert!(!said.to_lowercase().contains("ann@example.com"), "{said}");
}

#[corlith_db::test]
async fn an_upgrade_indexes_what_is_already_there(db: Db) {
    let app = plain(db).await;
    let store = service_of(app.context());
    let shop = id("shop");
    let old: Collection =
        serde_json::from_value(json!({"indexes": {"a": "text", "b": "text"}})).expect("old");
    for (id, value) in [
        ("1", json!({"a": "x", "b": "p", "n": 2})),
        ("2", json!({"a": "y", "b": "q", "n": 1})),
        ("3", json!({"a": "z", "n": "many"})),
    ] {
        store
            .put(&shop, "things", &old, id, value, None)
            .await
            .expect("stored");
    }
    let new: Collection =
        serde_json::from_value(json!({"indexes": {"a": "text", "n": "integer"}})).expect("new");
    let ids = |page: Page| {
        page.items
            .iter()
            .map(|item| item.id.clone())
            .collect::<Vec<_>>()
    };
    let sorted = store
        .query(&shop, "things", &new, Query::new().sort("n", false))
        .await
        .expect("answers");
    assert_eq!(ids(sorted), ["2", "1", "3"]);
    let still = store
        .query(&shop, "things", &new, Query::new().with("a", Op::Eq, "y"))
        .await
        .expect("answers");
    assert_eq!(ids(still), ["2"]);
    // Back again, as a rollback does.
    let back = store
        .query(&shop, "things", &old, Query::new().with("b", Op::Eq, "p"))
        .await
        .expect("answers");
    assert_eq!(ids(back), ["1"]);
}

/// Files a record names are kept while it names them.
#[corlith_db::test]
async fn files_a_record_names_are_recorded_and_uninstalling_forgets_everything(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    hire(ctx, "rival").await;
    let file = uuid::Uuid::now_v7();
    let mut tx: Tx = ctx.db.begin_write().await.expect("begins");
    insert_file(&mut tx, file).await;
    tx.commit().await.expect("commits");
    let put =
        |id: &str, value: Value| json!({"do": "put", "in": "seats", "id": id, "value": value});
    let naming = json!({"picture": file.to_string()});
    for (id, value) in [("a", naming.clone()), ("b", naming.clone())] {
        done(ctx, "clerk", put(id, value)).await;
    }
    done(ctx, "rival", put("a", naming)).await;
    assert_eq!(uses(&ctx.db, file).await, 3);
    done(ctx, "clerk", put("a", json!({}))).await;
    assert_eq!(uses(&ctx.db, file).await, 2);
    uninstall(ctx, &Actor::testing_operator(), None, &id("clerk"), None)
        .await
        .expect("uninstalls");
    assert_eq!(uses(&ctx.db, file).await, 1);
    for table in ["plugin_records", "plugin_record_stores"] {
        assert_eq!(rows(&ctx.db, table).await, 1, "{table}: the rival's");
    }
    // Whoever takes the id later finds nothing.
    let again = package("clerk", "1.0.1", |manifest| manifest);
    install(ctx, &Actor::testing_operator(), &again)
        .await
        .expect("installs");
    let gone = service_of(ctx).get(&id("clerk"), "seats", "b").await;
    assert_eq!(gone.expect("reads"), None);
}

async fn uses(db: &Db, file: uuid::Uuid) -> usize {
    let select = Sql::select()
        .column("entity_id")
        .from("file_references")
        .and_where(Expr::col("file_id").eq(file))
        .to_owned();
    let rows: Vec<(uuid::Uuid,)> = db.fetch_all(&select).await.expect("reads");
    rows.len()
}

/// A row of the media library without a stored object.
async fn insert_file(tx: &mut Tx, file: uuid::Uuid) {
    let at = corlith_db::Timestamp::now();
    let insert = Sql::insert()
        .into_table("files")
        .columns([
            "id",
            "backend",
            "storage_key",
            "size",
            "sha256",
            "mime",
            "filename",
            "visibility",
            "status",
            "created_at",
            "updated_at",
        ])
        .values([
            file.into(),
            "local".into(),
            "k".into(),
            1_i64.into(),
            "0".repeat(64).into(),
            "image/png".into(),
            "a.png".into(),
            "public".into(),
            "permanent".into(),
            at.into(),
            at.into(),
        ])
        .expect("a row")
        .to_owned();
    tx.execute(&insert).await.expect("stored");
}
