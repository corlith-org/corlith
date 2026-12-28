//! The listing definition: its shape, its checks alone and against subtypes, the compiled
//! restrictions and sorts, and visitor input.

use chrono::{DateTime, Utc};
use corlith_core::Identifier;
use corlith_entity::{
    Condition, Direction, FieldDefinition, FieldRestriction, Quantifier, Restriction, SortKey,
    Subtype, TimeBound, TimeOp,
};
use corlith_listing::{Context, FieldMap, Listing, Used, VisitorInput};
use serde_json::{Value, json};
use uuid::Uuid;

fn name(text: &str) -> Identifier {
    Identifier::new(text).expect("name")
}

fn subtypes() -> Vec<Subtype> {
    let article = Subtype::new(name("content"), name("article"), "Article")
        .with_field(FieldDefinition::new(
            name("rating"),
            "Rating",
            name("integer"),
        ))
        .with_field(FieldDefinition::new(
            name("subtitle"),
            "Subtitle",
            name("text"),
        ))
        .with_field(FieldDefinition::new(name("due"), "Due", name("datetime")))
        .with_field(FieldDefinition::new(
            name("featured"),
            "Featured",
            name("boolean"),
        ))
        .with_field(FieldDefinition::new(
            name("body"),
            "Body",
            name("formatted_text"),
        ))
        .with_field(
            FieldDefinition::new(name("tags"), "Tags", name("entity_reference"))
                .settings(json!({ "target_type": "term", "target_subtypes": ["topics"] })),
        )
        .with_field(
            FieldDefinition::new(name("related"), "Related", name("entity_reference"))
                .settings(json!({ "target_type": "content" })),
        );
    let page = Subtype::new(name("content"), name("page"), "Page").with_field(
        FieldDefinition::new(name("subtitle"), "Subtitle", name("text")),
    );
    vec![article, page]
}

fn listing(value: Value) -> Listing {
    serde_json::from_value(value).expect("a listing")
}

fn base() -> Value {
    json!({
        "name": "news",
        "label": "News",
        "entity_type": "content",
        "subtypes": ["article", "page"],
    })
}

fn with(extra: Value) -> Listing {
    let mut value = base();
    if let (Value::Object(target), Value::Object(extra)) = (&mut value, extra) {
        target.extend(extra);
    }
    listing(value)
}

fn context() -> Context<'static> {
    Context {
        now: DateTime::parse_from_rfc3339("2026-06-01T00:00:00Z")
            .expect("time")
            .with_timezone(&Utc),
        viewer: None,
        language: "fr",
        site_language: "en",
    }
}

#[test]
fn a_minimal_listing_has_defaults_and_round_trips() {
    let listing = listing(base());
    assert!(listing.problems_against(&subtypes()).is_empty());
    assert_eq!(listing.page_size, 10);
    assert_eq!(listing.show.presentation(), Some("summary"));
    assert_eq!(listing.document_name(), "listing.news");
    let back: Listing =
        serde_json::from_value(serde_json::to_value(&listing).expect("ser")).expect("de");
    assert_eq!(back, listing);
    // With no criteria everything of the subtypes matches; newest first.
    let fields = FieldMap::of(&subtypes()).expect("fields");
    assert_eq!(
        listing.restriction(&fields, &context()),
        Ok(Restriction::AllOf(Vec::new()))
    );
    assert_eq!(
        corlith_listing::compile::sort_keys(&listing.sort),
        vec![(SortKey::CreatedAt, Direction::Desc)]
    );
}

#[test]
fn unknown_keys_and_kinds_are_refused() {
    for extra in [
        json!({ "html": "<b>" }),
        json!({ "criteria": { "match": "all", "items": [], "sql": "1=1" } }),
        json!({ "criteria": { "items": [{ "kind": "raw", "sql": "1=1" }] } }),
        json!({ "criteria": { "items": [{ "kind": "condition", "on": "title", "op": "like", "value": "%" }] } }),
        json!({ "criteria": { "items": [{ "kind": "condition", "on": "password", "op": "eq", "value": "x" }] } }),
        json!({ "sort": [{ "by": "random" }] }),
        json!({ "show": { "style": "template", "template": "<b>{{title}}</b>" } }),
        json!({ "parameter": { "kind": "any_field", "field": "x" } }),
    ] {
        let mut value = base();
        if let (Value::Object(target), Value::Object(extra)) = (&mut value, extra.clone()) {
            target.extend(extra);
        }
        assert!(serde_json::from_value::<Listing>(value).is_err(), "{extra}");
    }
}

#[test]
fn checks_alone_bound_everything() {
    let deep = json!({ "kind": "group", "items": [{ "kind": "group", "items": [{ "kind": "group", "items": [
        { "kind": "group", "items": [{ "kind": "condition", "on": "published", "op": "eq", "value": true }] }
    ] }] }] });
    let many: Vec<Value> = (0..31)
        .map(|_| json!({ "kind": "condition", "on": "published", "op": "eq", "value": true }))
        .collect();
    for (extra, key) in [
        (json!({ "label": "" }), "label"),
        (json!({ "label": "a\u{202e}b" }), "label"),
        (json!({ "subtypes": [] }), "subtypes"),
        (json!({ "subtypes": ["article", "article"] }), "subtypes"),
        (json!({ "page_size": 0 }), "page_size"),
        (json!({ "page_size": 51 }), "page_size"),
        (
            json!({ "criteria": { "items": [deep] } }),
            "criteria.items.0.items.0.items.0.items",
        ),
        (json!({ "criteria": { "items": many } }), "criteria"),
        (
            json!({ "criteria": { "items": [{ "kind": "group", "items": [] }] } }),
            "criteria.items.0",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "title", "op": "eq", "value": "x" }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "published", "op": "eq", "value": "yes" }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "author", "op": "eq", "value": "root" }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "created", "op": "within_days", "value": 0 }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "created", "op": "gt", "value": "yesterday" }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "language", "op": "in", "value": ["english!"] }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "field", "op": "eq", "value": 1 }] } }),
            "criteria.items.0.field",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "title", "field": "x", "op": "contains", "value": "a" }] } }),
            "criteria.items.0.field",
        ),
        (json!({ "sort": [{ "by": "field" }] }), "sort"),
        (
            json!({ "sort": [{ "by": "title" }, { "by": "title" }, { "by": "title" }, { "by": "title" }] }),
            "sort",
        ),
        (
            json!({ "visitor_filters": [{ "key": "page", "label": "P", "on": "title", "op": "contains" }] }),
            "visitor_filters.page",
        ),
        (
            json!({ "visitor_filters": [{ "key": "q", "label": "Q", "on": "published", "op": "eq" }] }),
            "visitor_filters.q.op",
        ),
        (
            json!({ "visitor_filters": [{ "key": "q", "label": "Q", "on": "title", "op": "eq" }] }),
            "visitor_filters.q.op",
        ),
        (
            json!({ "visitor_filters": [
            { "key": "q", "label": "Q", "on": "title", "op": "contains" },
            { "key": "q", "label": "Q", "on": "title", "op": "contains" }
        ] }),
            "visitor_filters.q",
        ),
        (
            json!({ "visitor_sorts": [{ "key": "a", "label": "A", "sort": [] }] }),
            "visitor_sorts.a.sort",
        ),
        (
            json!({ "show": { "style": "fields", "fields": [] } }),
            "show.fields",
        ),
        (
            json!({ "page": { "path": "blog", "title": "Blog" } }),
            "page.path",
        ),
        (
            json!({ "page": { "path": "/blog", "title": "" } }),
            "page.title",
        ),
        (json!({ "parameter": { "kind": "author" } }), "parameter"),
    ] {
        let errors = with(extra.clone()).problems();
        assert!(!errors.get(key).is_empty(), "{extra}: {errors:?}");
    }
}

/// Fifteenth review F24: a page of a listing, or its read by the web API, has these parameters
/// itself, so a filter of that name would break it.
#[test]
fn f24_a_filter_takes_no_name_the_listing_reads_itself() {
    let named = |key: &str| {
        with(json!({ "visitor_filters": [
            { "key": key, "label": "Q", "on": "title", "op": "contains" }
        ] }))
        .problems()
    };
    for key in [
        "page", "sort", "after", "cursor", "param", "limit", "language",
    ] {
        let at = format!("visitor_filters.{key}");
        assert!(!named(key).get(&at).is_empty(), "{key}");
    }
    assert!(named("q").is_empty(), "{:?}", named("q"));
}

#[test]
fn checks_against_subtypes_type_every_field() {
    let subtypes = subtypes();
    for (extra, key) in [
        (json!({ "subtypes": ["article", "nope"] }), "subtypes"),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "field", "field": "nope", "op": "is_null" }] } }),
            "criteria.items.0.field",
        ),
        // Formatted text is never selected on: its source is not what every reader sees.
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "field", "field": "body", "op": "contains", "value": "secret" }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "field", "field": "rating", "op": "eq", "value": "five" }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "field", "field": "rating", "op": "eq", "value": 1.5 }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "field", "field": "due", "op": "eq", "value": "2026-01-01T00:00:00Z" }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "field", "field": "tags", "op": "in", "value": ["nope"] }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "criteria": { "items": [{ "kind": "condition", "on": "field", "field": "subtitle", "op": "is_null", "value": 1 }] } }),
            "criteria.items.0.value",
        ),
        (
            json!({ "sort": [{ "by": "field", "field": "tags" }] }),
            "sort",
        ),
        (
            json!({ "sort": [{ "by": "field", "field": "body" }] }),
            "sort",
        ),
        (
            json!({ "visitor_filters": [{ "key": "b", "label": "B", "on": "field", "field": "body", "op": "contains" }] }),
            "visitor_filters.b.op",
        ),
        (
            json!({ "visitor_filters": [{ "key": "r", "label": "R", "on": "field", "field": "rating", "op": "contains" }] }),
            "visitor_filters.r.op",
        ),
        (
            json!({ "page": { "path": "/n", "title": "N" }, "parameter": { "kind": "term", "field": "related" } }),
            "parameter.field",
        ),
        (
            json!({ "show": { "style": "fields", "fields": ["nope"] } }),
            "show.fields",
        ),
    ] {
        let errors = with(extra.clone()).problems_against(&subtypes);
        assert!(!errors.get(key).is_empty(), "{extra}: {errors:?}");
    }
    // One field name with two types in the listed subtypes cannot be compared.
    let mut clash = subtypes.clone();
    clash[1] = Subtype::new(name("content"), name("page"), "Page")
        .with_field(FieldDefinition::new(name("rating"), "Rating", name("text")));
    assert!(
        !with(json!({}))
            .problems_against(&clash)
            .get("subtypes")
            .is_empty()
    );
}

#[test]
fn criteria_compile_to_typed_bound_restrictions() {
    let viewer = Uuid::now_v7();
    let tag = Uuid::now_v7();
    let listing = with(json!({
        "criteria": { "match": "all", "items": [
            { "kind": "condition", "on": "published", "op": "eq", "value": true },
            { "kind": "condition", "on": "title", "op": "contains", "value": "Rust" },
            { "kind": "condition", "on": "author", "op": "eq", "value": "viewer" },
            { "kind": "condition", "on": "created", "op": "within_days", "value": 30 },
            { "kind": "condition", "on": "updated", "op": "lt", "value": "2026-05-01T00:00:00Z" },
            { "kind": "condition", "on": "language", "op": "in", "value": ["page", "EN"] },
            { "kind": "group", "match": "any", "items": [
                { "kind": "condition", "on": "field", "field": "rating", "op": "gte", "value": 3 },
                { "kind": "condition", "on": "field", "field": "tags", "op": "in", "value": [tag.to_string().to_uppercase()], "quantifier": "all" },
                { "kind": "condition", "on": "field", "field": "due", "op": "within_days", "value": 7 },
                { "kind": "condition", "on": "field", "field": "due", "op": "upcoming" }
            ] }
        ] }
    }));
    assert!(
        listing.problems_against(&subtypes()).is_empty(),
        "{:?}",
        listing.problems_against(&subtypes())
    );
    let fields = FieldMap::of(&subtypes()).expect("fields");
    let cx = Context {
        viewer: Some(viewer),
        ..context()
    };
    let at = |text: &str| {
        DateTime::parse_from_rfc3339(text)
            .expect("time")
            .with_timezone(&Utc)
    };
    assert_eq!(
        listing.restriction(&fields, &cx),
        Ok(Restriction::AllOf(vec![
            Restriction::Status(true),
            Restriction::TitleContains("Rust".to_owned()),
            Restriction::Owner(viewer),
            Restriction::Created(TimeBound {
                op: TimeOp::Gte,
                at: at("2026-05-02T00:00:00Z"),
            }),
            Restriction::Updated(TimeBound {
                op: TimeOp::Lt,
                at: at("2026-05-01T00:00:00Z"),
            }),
            // The page's language, and the site language with items written before languages.
            Restriction::Languages(vec!["fr".to_owned(), "und".to_owned(), "en".to_owned()]),
            Restriction::AnyOf(vec![
                Restriction::Field(FieldRestriction {
                    name: name("rating"),
                    quantifier: Quantifier::Any,
                    condition: Condition::Gte(3.into()),
                }),
                Restriction::Field(FieldRestriction {
                    name: name("tags"),
                    quantifier: Quantifier::All,
                    // Ids compared as stored: lower case.
                    condition: Condition::In(vec![json!(tag.to_string())]),
                }),
                Restriction::Field(FieldRestriction {
                    name: name("due"),
                    quantifier: Quantifier::Any,
                    condition: Condition::Gte(at("2026-05-25T00:00:00Z").into()),
                }),
                Restriction::Field(FieldRestriction {
                    name: name("due"),
                    quantifier: Quantifier::Any,
                    // From the time of the request on.
                    condition: Condition::Gte(context().now.into()),
                }),
            ]),
        ]))
    );
    // Without a viewer, "the viewer's items" are nobody's.
    let anonymous = listing.restriction(&fields, &context()).expect("compiles");
    let Restriction::AllOf(parts) = anonymous else {
        panic!("a group");
    };
    assert_eq!(parts[2], Restriction::Ids(Vec::new()));
}

#[test]
fn what_is_to_come_counts_from_now_and_takes_no_value() {
    let of = |criterion: serde_json::Value| with(json!({ "criteria": { "items": [criterion] } }));
    let coming =
        of(json!({ "kind": "condition", "on": "field", "field": "due", "op": "upcoming" }));
    assert!(coming.problems_against(&subtypes()).is_empty());
    assert!(coming.relative_to_now(), "its results change with time");
    for refused in [
        json!({ "kind": "condition", "on": "field", "field": "due", "op": "upcoming", "value": 3 }),
        json!({ "kind": "condition", "on": "field", "field": "rating", "op": "upcoming" }),
        json!({ "kind": "condition", "on": "created", "op": "upcoming" }),
    ] {
        assert!(
            !of(refused.clone()).problems_against(&subtypes()).is_empty()
                || !of(refused.clone()).problems().is_empty(),
            "{refused}"
        );
    }
}

#[test]
fn the_address_parameter_selects_by_term_or_author() {
    let listing = with(json!({
        "page": { "path": "/topics", "title": "Topics" },
        "parameter": { "kind": "term", "field": "tags", "required": true },
    }));
    assert!(listing.problems_against(&subtypes()).is_empty());
    assert!(listing.parameter.as_ref().is_some_and(|p| p.required()));
    let id = Uuid::now_v7();
    assert_eq!(
        listing.parameter_restriction(id),
        Some(Restriction::Field(FieldRestriction {
            name: name("tags"),
            quantifier: Quantifier::Any,
            condition: Condition::Eq(json!(id.to_string())),
        }))
    );
    let authors = with(json!({
        "page": { "path": "/by", "title": "By" },
        "parameter": { "kind": "author" },
    }));
    assert_eq!(
        authors.parameter_restriction(id),
        Some(Restriction::Owner(id))
    );
    assert_eq!(with(json!({})).parameter_restriction(id), None);
    assert!(listing.fixed_fields().contains(&Used::own(&name("tags"))));
    // A feed lists the page without a parameter.
    let fed = with(json!({
        "page": { "path": "/topics", "title": "Topics", "feed": "atom" },
        "parameter": { "kind": "term", "field": "tags", "required": true },
    }));
    assert!(!fed.problems().get("page.feed").is_empty());
}

fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn filtered() -> Listing {
    with(json!({
        "visitor_filters": [
            { "key": "q", "label": "Search", "on": "title", "op": "contains" },
            { "key": "min", "label": "At least", "on": "field", "field": "rating", "op": "gte" },
            { "key": "tag", "label": "Tag", "on": "field", "field": "tags", "op": "in" },
            { "key": "since", "label": "Since", "on": "created", "op": "gte" },
            { "key": "kind", "label": "Kind", "on": "field", "field": "subtitle", "op": "eq",
              "choices": [{ "value": "short", "label": "Short" }, { "value": "long", "label": "Long" }] },
        ],
        "visitor_sorts": [
            { "key": "best", "label": "Best", "sort": [{ "by": "field", "field": "rating", "descending": true }] },
        ],
    }))
}

#[test]
fn visitor_input_is_read_from_the_allow_list_only() {
    let listing = filtered();
    assert!(listing.problems_against(&subtypes()).is_empty());
    let fields = FieldMap::of(&subtypes()).expect("fields");
    let tag = Uuid::now_v7();
    let input = VisitorInput::parse(
        &listing,
        &fields,
        &pairs(&[
            ("q", " rust "),
            ("min", "4"),
            ("tag", &tag.to_string()),
            ("since", "2026-01-01"),
            ("kind", "short"),
            ("sort", "best"),
            ("page", "2"),
            // Anything undeclared is not read (lenient: ignored).
            ("where.body.contains", "secret"),
            ("utm_source", "mail"),
        ]),
        false,
        &[],
    )
    .expect("valid");
    assert_eq!(input.page, 1);
    assert_eq!(input.sort_key(&listing), Some("best"));
    assert_eq!(input.filters.len(), 5);
    assert_eq!(
        input.sort_keys(&listing),
        vec![(SortKey::Field(name("rating")), Direction::Desc)]
    );
    assert!(input.fields(&listing).contains(&Used::own(&name("rating"))));
    let restriction = input
        .restriction(&listing, &fields, &context())
        .expect("compiles")
        .expect("some");
    let Restriction::AllOf(parts) = restriction else {
        panic!("all of");
    };
    assert_eq!(parts[0], Restriction::TitleContains("rust".to_owned()));
    assert_eq!(parts.len(), 5);
    assert_eq!(input.shown(&listing)["since"], json!("2026-01-01"));
    // The canonical form holds only what was used, unambiguously.
    let same = VisitorInput::parse(
        &listing,
        &fields,
        &pairs(&[
            ("page", "2"),
            ("sort", "best"),
            ("kind", "short"),
            ("since", "2026-01-01T00:00:00Z"),
            ("tag", &tag.to_string().to_uppercase()),
            ("min", "4"),
            ("q", "rust"),
        ]),
        false,
        &[],
    )
    .expect("valid");
    assert_eq!(same.canonical(&listing), input.canonical(&listing));
}

#[test]
fn visitor_input_is_bounded_typed_and_strict_where_asked() {
    let listing = filtered();
    let fields = FieldMap::of(&subtypes()).expect("fields");
    let long = "x".repeat(corlith_listing::MAX_VISITOR_VALUE_CHARS + 1);
    let many_tags = (0..=corlith_listing::MAX_VISITOR_VALUES)
        .map(|_| Uuid::now_v7().to_string())
        .collect::<Vec<_>>()
        .join(",");
    for bad in [
        vec![("min", "four")],
        vec![("min", "1.5")],
        vec![("tag", "not-an-id")],
        vec![("tag", many_tags.as_str())],
        vec![("since", "tomorrow")],
        vec![("kind", "medium")],
        vec![("q", long.as_str())],
        vec![("q", "a\u{0}b")],
        vec![("sort", "worst")],
        vec![("page", "0")],
        vec![("page", "51")],
        vec![("q", "a"), ("q", "b")],
        vec![("body", "secret")],
    ] {
        assert!(
            VisitorInput::parse(&listing, &fields, &pairs(&bad), true, &[]).is_err(),
            "{bad:?}"
        );
        // Lenient: the bad part is dropped, never passed on.
        let lenient = VisitorInput::parse(&listing, &fields, &pairs(&bad), false, &[])
            .expect("lenient never refuses");
        assert!(
            lenient.filters.is_empty() && lenient.sort.is_none(),
            "{bad:?}"
        );
        assert_eq!(lenient.page, 0);
    }
    let flood: Vec<(String, String)> = (0..=corlith_listing::input::MAX_PARAMS)
        .map(|i| (format!("x{i}"), String::new()))
        .collect();
    assert!(VisitorInput::parse(&listing, &fields, &flood, true, &[]).is_err());
    assert!(
        VisitorInput::parse(
            &listing,
            &fields,
            &pairs(&[("cursor", "c")]),
            true,
            &["cursor"]
        )
        .is_ok()
    );
    // Without paging there is one page.
    let single = with(json!({ "paging": "none" }));
    let input =
        VisitorInput::parse(&single, &fields, &pairs(&[("page", "3")]), false, &[]).expect("valid");
    assert_eq!(input.page, 0);
}
