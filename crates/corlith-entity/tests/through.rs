//! Queries that look at the items a reference names, and groups with their figures, on every
//! backend. A named item that does not pass its own query, or that a `restrict_query` handler
//! keeps back, is as good as not named: in conditions, in sort keys and in groups.
mod common;

use common::{Fixture, fixture, name};
use corlith_core::handler_fn;
use corlith_db::Db;
use corlith_entity::{
    Direction, EntityHook, EntityQuery, Group, GroupBy, GroupKey, GroupOrder, Grouping,
    Restriction, SortKey, Through,
};
use serde_json::{Value, json};
use uuid::Uuid;

fn articles() -> EntityQuery {
    EntityQuery::new(name("content")).subtype(name("article"))
}

fn field(field: &str, op: &str, value: Value) -> Restriction {
    serde_json::from_value(
        json!({ "field": { "name": field, "condition": { "op": op, "value": value } } }),
    )
    .expect("a restriction")
}

/// The articles `related` names that `restriction` holds for.
fn related(restriction: Restriction) -> Through {
    Through::new(name("related"), articles().restrict(restriction))
}

fn any() -> Restriction {
    Restriction::AllOf(Vec::new())
}

async fn titles(f: &Fixture, query: EntityQuery) -> Vec<String> {
    let page = f.entities.query(&query).await.expect("query runs");
    assert_eq!(page.total, page.items.len() as u64);
    page.items.into_iter().map(|item| item.title).collect()
}

/// Three books (Zeal, rated 9; Moth, 5; Ash, unrated) and five notes about them.
async fn library(db: Db) -> (Fixture, [Uuid; 3]) {
    let f = fixture(db).await;
    let mut books = Vec::new();
    for (title, extra) in [
        ("Zeal", json!({ "rating": 9, "subtitle": "book" })),
        ("Moth", json!({ "rating": 5, "subtitle": "book" })),
        ("Ash", json!({ "subtitle": "book" })),
    ] {
        let mut fields = json!({ "body": "A book" });
        fields
            .as_object_mut()
            .expect("object")
            .extend(extra.as_object().expect("object").clone());
        books.push(f.create("content", "article", title, fields).await.id);
    }
    let [zeal, moth, ash] = [books[0], books[1], books[2]];
    for (title, about, rating, price) in [
        ("n1", json!([zeal]), json!(1), json!(0.1)),
        ("n2", json!([moth, zeal]), json!(2), json!(0.2)),
        ("n3", json!([ash]), json!(4), json!(2.5)),
        ("n4", json!([moth]), json!(8), Value::Null),
        ("n5", json!([]), Value::Null, json!(3)),
    ] {
        let mut fields = json!({
            "body": "A note",
            "subtitle": "note",
            "related": about,
            "color": if title < "n3" { "red" } else { "blue" },
            "featured": title == "n1",
            "published_on": format!("2024-0{}-01T00:00:00Z", &title[1..]),
        });
        for (key, value) in [("rating", rating), ("price", price)] {
            if !value.is_null() {
                fields[key] = value;
            }
        }
        f.create("content", "article", title, fields).await;
    }
    (f, [zeal, moth, ash])
}

fn notes() -> EntityQuery {
    articles().restrict(field("subtitle", "eq", json!("note")))
}

fn by_title(query: EntityQuery) -> EntityQuery {
    query.sort(SortKey::Title, Direction::Asc)
}

/// Handlers keep `hidden` back from every list of content.
fn keep_back(f: &Fixture, hidden: Uuid) {
    f.hooks.register(
        EntityHook::RestrictQuery.for_type(&name("content")),
        "keeper",
        0,
        handler_fn(move |_| async move {
            Ok(json!({ "restrictions": [{ "not": { "ids": [hidden] } }] }))
        }),
    );
}

#[corlith_db::test]
async fn a_condition_holds_for_an_item_that_is_named(db: Db) {
    let (f, [zeal, ..]) = library(db).await;
    let about =
        |restriction| by_title(notes().restrict(Restriction::Through(related(restriction))));
    assert_eq!(
        titles(&f, about(field("rating", "gte", json!(6)))).await,
        ["n1", "n2"]
    );
    assert_eq!(
        titles(&f, about(field("rating", "ne", json!(9)))).await,
        ["n2", "n3", "n4"],
        "some item it names is not rated 9; naming none is not enough"
    );
    assert_eq!(titles(&f, about(any())).await, ["n1", "n2", "n3", "n4"]);
    // Beside a condition of its own, and in "any of".
    let either = Restriction::AnyOf(vec![
        field("rating", "eq", json!(8)),
        Restriction::Through(related(Restriction::Ids(vec![zeal]))),
    ]);
    assert_eq!(
        titles(&f, by_title(notes().restrict(either))).await,
        ["n1", "n2", "n4"]
    );
}

#[corlith_db::test]
async fn an_item_kept_back_is_as_good_as_not_named(db: Db) {
    let (f, [zeal, ..]) = library(db).await;
    keep_back(&f, zeal);
    let about =
        |restriction| by_title(notes().restrict(Restriction::Through(related(restriction))));
    for asked in [
        field("rating", "eq", json!(9)),
        field("rating", "gte", json!(6)),
        Restriction::Ids(vec![zeal]),
    ] {
        assert_eq!(titles(&f, about(asked)).await, [""; 0]);
    }
    // Neither what it is not, nor that it is there.
    assert_eq!(
        titles(&f, about(field("rating", "ne", json!(5)))).await,
        ["n3"]
    );
    assert_eq!(titles(&f, about(any())).await, ["n2", "n3", "n4"]);
    // In the order: `n1` stands with those that name nothing, `n2` by its other item.
    let sorted = notes()
        .sort_through(related(any()), SortKey::Title, Direction::Asc)
        .sort(SortKey::Title, Direction::Asc);
    assert_eq!(titles(&f, sorted).await, ["n3", "n2", "n4", "n1", "n5"]);
    // In the groups: with those without.
    let groups = f
        .entities
        .grouped(&notes(), &by_related())
        .await
        .expect("groups");
    assert_eq!(counts(&groups), [1, 2, 2]);
    assert!(groups.iter().all(|group| group.key != GroupKey::Item(zeal)));
    assert_eq!(groups[2].key, GroupKey::None);
}

#[corlith_db::test]
async fn sort_keys_of_the_first_item_named(db: Db) {
    let (f, _) = library(db).await;
    let by = |key: SortKey, direction| {
        notes()
            .sort_through(related(any()), key, direction)
            .sort(SortKey::Title, Direction::Asc)
    };
    // n2 names Moth first.
    assert_eq!(
        titles(&f, by(SortKey::Title, Direction::Asc)).await,
        ["n3", "n2", "n4", "n1", "n5"]
    );
    assert_eq!(
        titles(&f, by(SortKey::Title, Direction::Desc)).await,
        ["n1", "n2", "n4", "n3", "n5"]
    );
    assert_eq!(
        titles(&f, by(SortKey::Field(name("rating")), Direction::Desc)).await[..3],
        ["n1", "n2", "n4"]
    );
    // The first that passes its query, not the first there is.
    let rated = related(field("rating", "gte", json!(6)));
    let sorted = notes()
        .sort_through(rated, SortKey::Title, Direction::Asc)
        .sort(SortKey::Title, Direction::Asc);
    assert_eq!(titles(&f, sorted).await, ["n1", "n2", "n3", "n4", "n5"]);
}

fn by_related() -> Grouping {
    Grouping {
        by: GroupBy::Reference(related(any())),
        fields: vec![name("rating"), name("price"), name("published_on")],
        order: GroupOrder::Key,
        direction: Direction::Asc,
        limit: 50,
    }
}

fn counts(groups: &[Group]) -> Vec<u64> {
    groups.iter().map(|group| group.count).collect()
}

fn number(value: Option<&serde_json::Number>) -> Option<f64> {
    value.and_then(serde_json::Number::as_f64)
}

#[corlith_db::test]
async fn groups_by_what_is_named_with_figures(db: Db) {
    let (f, [zeal, moth, ash]) = library(db).await;
    let groups = f
        .entities
        .grouped(&notes(), &by_related())
        .await
        .expect("groups");
    let keys: Vec<GroupKey> = groups.iter().map(|group| group.key.clone()).collect();
    assert_eq!(
        keys,
        [
            GroupKey::Item(ash),
            GroupKey::Item(moth),
            GroupKey::Item(zeal),
            GroupKey::None
        ]
    );
    // n2 names two: it counts in both.
    assert_eq!(counts(&groups), [1, 2, 2, 1]);
    let [rating, price, date] = &groups[2].figures[..] else {
        panic!("three figures: {groups:?}");
    };
    assert_eq!(rating.sum, Some(3.into()));
    assert_eq!(number(rating.average.as_ref()), Some(1.5));
    assert_eq!(
        (rating.min.clone(), rating.max.clone()),
        (Some(json!(1)), Some(json!(2)))
    );
    let sum = number(price.sum.as_ref()).expect("a sum");
    assert!((sum - 0.3).abs() < 1e-9, "{sum}");
    assert_eq!(date.min, Some(json!("2024-01-01T00:00:00.000000Z")));
    assert_eq!(date.max, Some(json!("2024-02-01T00:00:00.000000Z")));
    assert_eq!(date.sum, None);
    // Without a number there is no sum, not zero.
    assert_eq!(groups[3].figures[0].sum, None);
    assert_eq!(groups[3].figures[0].count, 0);
    // The rows' own conditions hold.
    let some = notes().restrict(field("rating", "gte", json!(4)));
    let groups = f
        .entities
        .grouped(&some, &by_related())
        .await
        .expect("groups");
    assert_eq!(counts(&groups), [1, 1]);
}

#[corlith_db::test]
async fn groups_by_a_value(db: Db) {
    let (f, _) = library(db).await;
    let by = |field: &str, order, direction, limit| Grouping {
        by: GroupBy::Field(name(field)),
        fields: vec![name("rating")],
        order,
        direction,
        limit,
    };
    let run = async |grouping: Grouping| {
        let groups = f
            .entities
            .grouped(&notes(), &grouping)
            .await
            .expect("groups");
        groups
            .into_iter()
            .map(|group| (group.key, group.count))
            .collect::<Vec<_>>()
    };
    let value = |value: Value| GroupKey::Value(value);
    use Direction::{Asc, Desc};
    use GroupOrder::{Count, Key};
    let (red, blue) = ((value(json!("red")), 2), (value(json!("blue")), 3));
    assert_eq!(
        run(by("color", Key, Asc, 50)).await,
        [blue.clone(), red.clone()]
    );
    assert_eq!(
        run(by("color", Key, Desc, 50)).await,
        [red.clone(), blue.clone()]
    );
    assert_eq!(run(by("color", Count, Asc, 50)).await, [red, blue.clone()]);
    assert_eq!(run(by("color", Count, Desc, 1)).await, [blue]);
    assert_eq!(
        run(by("featured", Key, Asc, 50)).await,
        [(value(json!(false)), 4), (value(json!(true)), 1)]
    );
    // Numbers as numbers; those without last, whatever the direction.
    assert_eq!(
        run(by("rating", Key, Desc, 50)).await,
        [
            (value(json!(8)), 1),
            (value(json!(4)), 1),
            (value(json!(2)), 1),
            (value(json!(1)), 1),
            (GroupKey::None, 1)
        ]
    );
    assert_eq!(
        run(by("price", Key, Asc, 1)).await,
        [(value(json!(0.1)), 1)]
    );
}

/// Every group of a text must lead to its items: values that differ in case or accents, or are long.
#[corlith_db::test]
async fn a_group_holds_the_items_its_value_selects(db: Db) {
    let f = fixture(db).await;
    for text in [
        "Paris", "paris", "Páris", "a b", "a  b", "Paris", "10", "010",
    ] {
        f.create(
            "content",
            "article",
            text,
            json!({ "body": "x", "subtitle": text }),
        )
        .await;
    }
    let grouping = Grouping {
        by: GroupBy::Field(name("subtitle")),
        fields: Vec::new(),
        order: GroupOrder::Key,
        direction: Direction::Asc,
        limit: 50,
    };
    let groups = f
        .entities
        .grouped(&articles(), &grouping)
        .await
        .expect("groups");
    assert_eq!(groups.iter().map(|group| group.count).sum::<u64>(), 8);
    for group in groups {
        let GroupKey::Value(Value::String(text)) = &group.key else {
            panic!("{group:?}");
        };
        let query = articles().restrict(field("subtitle", "eq", json!(text)));
        let found = f.entities.query(&query).await.expect("query");
        assert_eq!(found.total, group.count, "{text}");
    }
}

/// A handler answers with conditions on the rows it is asked about, never with a look at others.
#[corlith_db::test]
async fn handlers_cannot_look_through_references(db: Db) {
    let (f, _) = library(db).await;
    f.hooks.register(
        EntityHook::RestrictQuery.for_type(&name("content")),
        "curious",
        0,
        handler_fn(|_| async {
            Ok(json!({ "restrictions": [{ "through": { "field": "related", "query": {} } }] }))
        }),
    );
    assert!(f.entities.query(&notes()).await.is_err());
}

/// Handlers hear of the query over the named items as they hear of any, with who asks.
#[corlith_db::test]
async fn handlers_are_asked_about_the_items_that_are_named(db: Db) {
    let (f, _) = library(db).await;
    let seen = f.record(EntityHook::RestrictQuery.name());
    let inner = articles().with_context(json!({ "viewer": "ada" }));
    let through = Through::new(name("related"), inner);
    let query = notes()
        .with_context(json!({ "viewer": "ada" }))
        .restrict(Restriction::Through(through.clone()))
        .sort_through(through, SortKey::Title, Direction::Asc);
    f.entities.query(&query).await.expect("query");
    let seen = seen.lock().expect("lock").clone();
    assert_eq!(
        seen.len(),
        2,
        "one question for both uses, one for the rows"
    );
    assert!(
        seen.iter()
            .all(|asked| asked["context"] == json!({ "viewer": "ada" })),
        "{seen:?}"
    );
}
