//! What a listing asks of the items its references name, and its groups: how they are written,
//! checked against the types on both sides, and compiled.

use chrono::{DateTime, Utc};
use corlith_core::Identifier;
use corlith_entity::{
    Cardinality, Direction, FieldDefinition, GroupBy, GroupOrder, Restriction, Subtype,
};
use corlith_listing::{Context, FieldMap, GroupLink, Listing, Used, VisitorInput};
use serde_json::{Value, json};

fn name(text: &str) -> Identifier {
    Identifier::new(text).expect("name")
}

fn field(called: &str, kind: &str) -> FieldDefinition {
    FieldDefinition::new(name(called), called, name(kind))
}

fn to(called: &str, target: Value) -> FieldDefinition {
    field(called, "entity_reference").settings(target)
}

/// Articles naming an author (a profile), topics (terms) and an account; profiles and pages.
fn subtypes() -> Vec<Subtype> {
    let subtype = |of: &str, called: &str, fields: Vec<FieldDefinition>| {
        fields.into_iter().fold(
            Subtype::new(name(of), name(called), called),
            Subtype::with_field,
        )
    };
    vec![
        subtype(
            "content",
            "article",
            vec![
                field("rating", "integer"),
                field("due", "datetime"),
                field("body", "long_text"),
                field("kind", "text"),
                field("marks", "integer").cardinality(Cardinality::Unlimited),
                to(
                    "author",
                    json!({ "target_type": "content", "target_subtypes": ["profile"] }),
                ),
                to("topic", json!({ "target_type": "term" })).cardinality(Cardinality::Unlimited),
                to("account", json!({ "target_type": "user" })),
                to(
                    "gone",
                    json!({ "target_type": "content", "target_subtypes": ["gone"] }),
                ),
            ],
        ),
        subtype(
            "content",
            "profile",
            vec![
                field("bio", "text"),
                field("born", "datetime"),
                field("layout", "composition"),
                to("city", json!({ "target_type": "term" })),
            ],
        ),
        subtype("content", "page", vec![field("bio", "integer")]),
        subtype("term", "topics", vec![field("weight", "integer")]),
        subtype("term", "places", vec![field("weight", "text")]),
    ]
}

fn listing(extra: Value) -> Listing {
    let mut value = json!({
        "name": "news", "label": "News", "entity_type": "content", "subtypes": ["article"],
        "page": { "path": "/news", "title": "News" },
    });
    if let (Value::Object(target), Value::Object(extra)) = (&mut value, extra) {
        target.extend(extra);
    }
    serde_json::from_value(value).expect("a listing")
}

fn fields(listing: &Listing) -> FieldMap {
    let all = subtypes();
    let covered: Vec<Subtype> = all
        .iter()
        .filter(|one| listing.subtypes.contains(&one.name))
        .cloned()
        .collect();
    FieldMap::among(&covered, &all).expect("fields")
}

fn context() -> Context<'static> {
    Context {
        now: DateTime::<Utc>::UNIX_EPOCH,
        viewer: None,
        language: "en",
        site_language: "en",
    }
}

fn condition(extra: Value) -> Value {
    let mut value = json!({ "kind": "condition", "on": "field" });
    if let (Value::Object(target), Value::Object(extra)) = (&mut value, extra) {
        target.extend(extra);
    }
    json!({ "criteria": { "items": [value] } })
}

#[test]
fn what_was_written_before_reads_and_is_written_the_same() {
    let old = json!({
        "name": "news", "label": "News", "entity_type": "content", "subtypes": ["article"],
        "criteria": { "match": "all", "items": [
            { "kind": "condition", "on": "field", "field": "rating", "op": "gte", "value": 3 },
        ] },
        "sort": [{ "by": "field", "field": "rating", "descending": true }],
        "visitor_filters": [{ "key": "k", "label": "K", "on": "field", "field": "kind", "op": "eq" }],
        "show": { "style": "fields", "fields": ["rating", "kind"], "layout": "table" },
    });
    let read: Listing = serde_json::from_value(old.clone()).expect("reads");
    assert!(read.problems_against(&subtypes()).is_empty());
    let written = serde_json::to_value(&read).expect("writes");
    for key in ["criteria", "sort", "show"] {
        assert_eq!(
            written[key].to_string().matches("through").count(),
            0,
            "{key}"
        );
    }
    assert_eq!(written["show"], old["show"]);
    assert_eq!(written.get("groups"), None);
}

#[test]
fn everything_may_be_of_an_item_that_is_named() {
    let listing = listing(json!({
        "criteria": { "items": [
            { "kind": "condition", "through": "author", "on": "field", "field": "bio", "op": "contains", "value": "sea" },
            { "kind": "condition", "through": "topic", "on": "title", "op": "contains", "value": "b" },
            { "kind": "condition", "through": "author", "on": "field", "field": "city", "op": "is_not_null" },
        ] },
        "sort": [{ "through": "author", "by": "title" }, { "through": "author", "by": "field", "field": "born" }],
        "visitor_filters": [{ "key": "bio", "label": "Bio", "through": "author", "on": "field", "field": "bio", "op": "eq" }],
        "show": { "style": "fields", "fields": ["rating", { "through": "author" }, { "through": "author", "field": "bio" }] },
    }));
    let problems = listing.problems_against(&subtypes());
    assert!(problems.is_empty(), "{problems:?}");
    let back: Listing =
        serde_json::from_value(serde_json::to_value(&listing).expect("ser")).expect("de");
    assert_eq!(back, listing);
    // The reference itself is read as well as the field behind it.
    let used = listing.fixed_fields();
    assert!(used.contains(&Used::own(&name("author"))));
    assert!(used.contains(&Used::own(&name("topic"))));
    assert!(used.contains(&Used {
        through: Some(name("author")),
        field: name("born"),
    }));
    let fields = fields(&listing);
    let pairs = [("bio".to_owned(), "x".to_owned())];
    let input = VisitorInput::parse(&listing, &fields, &pairs, true, &[]).expect("input");
    assert_eq!(input.fields(&listing).len(), 2);
    let Some(Restriction::AllOf(parts)) = input
        .restriction(&listing, &fields, &context())
        .expect("ok")
    else {
        panic!("a restriction");
    };
    assert!(matches!(&parts[..], [Restriction::Through(_)]), "{parts:?}");
    // The items asked about are of the type the field allows, and nobody is said to ask.
    let through = fields
        .through(&name("author"), Restriction::AllOf(Vec::new()))
        .expect("through");
    assert_eq!(through.query.subtype_filter(), [name("profile")]);
    let through = fields
        .through(&name("topic"), Restriction::AllOf(Vec::new()))
        .expect("through");
    assert_eq!(
        through.query.subtype_filter(),
        [name("topics"), name("places")]
    );
    // A type that is gone names nothing, never everything of its kind.
    let nothing = fields
        .through(&name("gone"), Restriction::AllOf(Vec::new()))
        .expect("through");
    let everything =
        corlith_entity::EntityQuery::new(name("content")).restrict(Restriction::AllOf(Vec::new()));
    assert_ne!(*nothing.query, everything);
}

#[test]
fn what_cannot_be_asked_is_refused() {
    let show = |field: Value| json!({ "show": { "style": "fields", "fields": [field] } });
    for (extra, key) in [
        // Not a reference; one to accounts, which no listing looks at; not a field at all.
        (
            condition(json!({ "through": "rating", "field": "bio", "op": "is_null" })),
            "criteria.items.0.through",
        ),
        (
            condition(json!({ "through": "account", "field": "bio", "op": "is_null" })),
            "criteria.items.0.through",
        ),
        (
            condition(json!({ "through": "nope", "field": "bio", "op": "is_null" })),
            "criteria.items.0.through",
        ),
        // A field of the listed item is not one of the named item's.
        (
            condition(json!({ "through": "author", "field": "rating", "op": "is_null" })),
            "criteria.items.0.field",
        ),
        // Two kinds of term have `weight` with different types.
        (
            condition(json!({ "through": "topic", "field": "weight", "op": "is_null" })),
            "criteria.items.0.field",
        ),
        (
            json!({ "sort": [{ "through": "author", "by": "field", "field": "city" }] }),
            "sort",
        ),
        (
            json!({ "sort": [{ "through": "account", "by": "title" }] }),
            "sort",
        ),
        (show(json!({ "through": "account" })), "show.fields"),
        (
            show(json!({ "through": "author", "field": "rating" })),
            "show.fields",
        ),
        (
            show(json!({ "through": "author", "field": "layout" })),
            "show.fields",
        ),
        (json!({ "groups": { "field": "nope" } }), "groups.field"),
        (json!({ "groups": { "field": "body" } }), "groups.field"),
        (json!({ "groups": { "field": "due" } }), "groups.field"),
        (json!({ "groups": { "field": "marks" } }), "groups.field"),
        (json!({ "groups": { "field": "account" } }), "groups.field"),
        (
            json!({ "groups": { "field": "topic", "totals": [] } }),
            "groups.totals",
        ),
        (
            json!({ "groups": { "field": "topic", "totals": [{ "of": "count" }, { "of": "count" }] } }),
            "groups.totals",
        ),
        (
            json!({ "groups": { "field": "topic", "totals": [{ "of": "sum" }] } }),
            "groups.totals.0",
        ),
        (
            json!({ "groups": { "field": "topic", "totals": [{ "of": "count", "field": "rating" }] } }),
            "groups.totals.0",
        ),
        (
            json!({ "groups": { "field": "topic", "totals": [{ "of": "sum", "field": "due" }] } }),
            "groups.totals.0",
        ),
        (
            json!({ "groups": { "field": "topic", "totals": [{ "of": "sum", "field": "marks" }] } }),
            "groups.totals.0",
        ),
        (
            json!({ "groups": { "field": "topic", "totals": [{ "of": "maximum", "field": "kind" }] } }),
            "groups.totals.0",
        ),
        (
            json!({ "groups": { "field": "topic", "limit": 0 } }),
            "groups.limit",
        ),
        (
            json!({ "groups": { "field": "topic", "limit": 101 } }),
            "groups.limit",
        ),
    ] {
        let errors = listing(extra.clone()).problems_against(&subtypes());
        assert!(
            errors.iter().any(|(at, _)| at == key),
            "{extra}: {errors:?}"
        );
    }
}

#[test]
fn what_is_asked_of_named_items_is_bounded() {
    let condition = json!({ "kind": "condition", "through": "author", "on": "title", "op": "contains", "value": "a" });
    let many = |count: usize| {
        listing(json!({ "criteria": { "items": vec![condition.clone(); count] } }))
            .problems_against(&subtypes())
    };
    assert!(many(corlith_listing::MAX_THROUGH).is_empty());
    assert!(!many(corlith_listing::MAX_THROUGH + 1).is_empty());
    let sorts = ["a", "b", "c", "d"].map(|through| json!({ "through": through }));
    let wide = listing(json!({ "show": { "style": "fields", "fields": sorts } }));
    assert!(wide.problems().iter().any(|(at, _)| at == "criteria"));
}

#[test]
fn groups_are_asked_of_the_database_as_they_are_written() {
    let listing = listing(json!({
        "groups": { "field": "topic", "order": "count", "descending": true, "limit": 5, "totals": [
            { "of": "count" }, { "of": "sum", "field": "rating" }, { "of": "average", "field": "rating" },
            { "of": "minimum", "field": "due" },
        ] },
        "visitor_filters": [
            { "key": "about", "label": "About", "through": "topic", "on": "title", "op": "contains" },
            { "key": "topic", "label": "Topic", "on": "field", "field": "topic", "op": "in" },
        ],
    }));
    let problems = listing.problems_against(&subtypes());
    assert!(problems.is_empty(), "{problems:?}");
    let groups = listing.groups.as_ref().expect("groups");
    let grouping = groups.grouping(&fields(&listing), 100).expect("grouping");
    assert!(matches!(&grouping.by, GroupBy::Reference(through) if through.field == name("topic")));
    assert_eq!(grouping.fields, [name("due"), name("rating")]);
    assert_eq!(grouping.order, GroupOrder::Count);
    assert_eq!(grouping.direction, Direction::Desc);
    assert_eq!(grouping.limit, 6, "one more tells whether there are more");
    assert_eq!(
        listing.group_link(),
        Some(GroupLink::Filter { key: name("topic") })
    );
    // What is grouped by and summed up is what every viewer must be allowed to see.
    for used in ["topic", "rating", "due"] {
        assert!(listing.fixed_fields().contains(&Used::own(&name(used))));
    }
}

#[test]
fn a_group_leads_to_its_items_only_where_a_visitor_may_choose_them() {
    let groups = json!({ "field": "topic" });
    let link = |extra: Value| {
        let mut extra = extra;
        extra["groups"] = groups.clone();
        listing(extra).group_link()
    };
    assert_eq!(link(json!({})), None);
    assert_eq!(
        link(json!({ "parameter": { "kind": "term", "field": "topic" } })),
        Some(GroupLink::Address)
    );
    assert_eq!(link(json!({ "parameter": { "kind": "author" } })), None);
    let filter = json!([{ "key": "t", "label": "T", "on": "field", "field": "topic", "op": "eq" }]);
    assert_eq!(
        link(json!({ "visitor_filters": filter })),
        Some(GroupLink::Filter { key: name("t") })
    );
    // Without a page there is nowhere to lead to.
    assert_eq!(
        link(json!({ "visitor_filters": filter, "page": null })),
        None
    );
}
