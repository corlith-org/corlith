//! `corlith db check-paths` (fourteenth review E8): aliases stored before one path had to name
//! one item across the site-wide and the language slots are reported, never resolved silently.

use clap::Parser;
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Result, Settings};
use corlith_db::sea_query::Query;
use corlith_db::{Db, Timestamp};
use uuid::Uuid;

fn environment(db: &Db, dir: &std::path::Path) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = dir.join("plugins");
    settings.assets.build_dir = dir.join("build");
    Environment {
        settings,
        db: Some(db.clone()),
        ..Environment::default()
    }
}

async fn exec(env: &Environment, args: &[&str]) -> (Result<()>, String) {
    let cli = Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
        .unwrap_or_else(|error| panic!("{args:?} does not parse: {error}"));
    let mut out = Vec::new();
    let mut input = "".as_bytes();
    let result = corlith_cli::run(
        cli.command,
        env,
        &mut Io {
            out: &mut out,
            input: &mut input,
        },
        &corlith_kernel::tools::OperatorKey::testing(),
    )
    .await;
    (result, String::from_utf8(out).expect("utf-8 output"))
}

async fn alias(db: &Db, language: &str, path: &str, id: Uuid) {
    typed_alias(db, "content", language, path, id).await;
}

async fn typed_alias(db: &Db, entity_type: &str, language: &str, path: &str, id: Uuid) {
    let at = Timestamp::now();
    db.execute(
        &Query::insert()
            .into_table("path_aliases")
            .columns([
                "id",
                "language",
                "path",
                "entity_type",
                "entity_id",
                "manual",
                "created_at",
                "updated_at",
            ])
            .values([
                Uuid::now_v7().into(),
                language.into(),
                path.into(),
                entity_type.into(),
                id.into(),
                true.into(),
                at.into(),
                at.into(),
            ])
            .expect("values")
            .to_owned(),
    )
    .await
    .expect("an alias as an older release wrote it");
}

#[corlith_db::test]
async fn e8_old_path_collisions_are_reported_from_the_command_line(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    let (result, out) = exec(&env, &["db", "check-paths"]).await;
    assert!(result.is_ok(), "{result:?}: {out}");
    assert!(out.contains("No path names more than one item"), "{out}");
    let (x, y) = (Uuid::now_v7(), Uuid::now_v7());
    alias(&db, "und", "/pricing", x).await;
    alias(&db, "fr", "/pricing", y).await;
    let (result, out) = exec(&env, &["db", "check-paths"]).await;
    assert!(
        result.is_err(),
        "E8: a path naming two items passed the check: {out}"
    );
    assert!(out.contains("/pricing"), "{out}");
    assert!(
        out.contains(&x.to_string()) && out.contains(&y.to_string()),
        "{out}"
    );
}

/// Terms and content items share one namespace of paths: a term and an item at one path (in
/// slots that reach one another) are reported like two items.
#[corlith_db::test]
async fn a_term_and_an_item_at_one_path_are_reported_from_the_command_line(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    // The schema first (an empty site passes).
    let (result, out) = exec(&env, &["db", "check-paths"]).await;
    assert!(result.is_ok(), "{result:?}: {out}");
    let (term, item) = (Uuid::now_v7(), Uuid::now_v7());
    typed_alias(&db, "term", "und", "/rust", term).await;
    typed_alias(&db, "content", "fr", "/rust", item).await;
    let (result, out) = exec(&env, &["db", "check-paths"]).await;
    assert!(
        result.is_err(),
        "a term and an item at one path passed: {out}"
    );
    assert!(out.contains(&format!("alias of term {term}")), "{out}");
    assert!(out.contains(&format!("alias of content {item}")), "{out}");
}

/// A listing's page answers its path (and its feed, and one segment below it when it takes an
/// address parameter) before aliases: an alias created there after the listing was saved is
/// shadowed silently on the site, so the check reports it.
#[corlith_db::test]
async fn aliases_a_listings_page_shadows_are_reported_from_the_command_line(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    let setup = env.setup().await.expect("setup");
    let ctx = setup.context();
    ctx.entity_access
        .create_subtype(
            &corlith_kernel::governance::Actor::testing_operator(),
            corlith_entity::Subtype::new(
                corlith_core::Identifier::new("content").expect("name"),
                corlith_core::Identifier::new("story").expect("name"),
                "Story",
            ),
        )
        .await
        .expect("subtype");
    let listing: corlith_listing::Listing = serde_json::from_value(serde_json::json!({
        "name": "news",
        "label": "News",
        "entity_type": "content",
        "subtypes": ["story"],
        "page": { "path": "/news", "title": "News", "feed": "atom" },
    }))
    .expect("a listing");
    corlith_kernel::listings::save(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        listing,
        true,
    )
    .await
    .expect("saved");
    drop(setup);
    let (result, out) = exec(&env, &["db", "check-paths"]).await;
    assert!(result.is_ok(), "{result:?}: {out}");
    let (x, y, z) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    alias(&db, "und", "/news", x).await;
    alias(&db, "fr", "/news/feed", y).await;
    // Not a page of the listing (it takes no parameter): not shadowed.
    alias(&db, "und", "/news/today", z).await;
    let (result, out) = exec(&env, &["db", "check-paths"]).await;
    assert!(
        result.is_err(),
        "an alias a listing shadows passed the check: {out}"
    );
    assert!(
        out.contains(&x.to_string()) && out.contains(&y.to_string()),
        "{out}"
    );
    assert!(out.contains("listing news"), "{out}");
    assert!(!out.contains(&z.to_string()), "{out}");
}

/// Twenty-fifth review (a test it named as missing): what waits too long to be carried out, a
/// content record among it, is listed and fails the check.
#[corlith_db::test]
async fn follow_ups_that_wait_too_long_are_reported_from_the_command_line(db: Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let env = environment(&db, dir.path());
    let (result, out) = exec(&env, &["db", "check-paths"]).await;
    assert!(result.is_ok(), "{result:?}: {out}");
    // Of an action this release does not know, so that no start carries it out.
    let at = Timestamp::from_datetime(chrono::Utc::now() - chrono::TimeDelta::minutes(11))
        .expect("a time");
    db.execute(
        &Query::insert()
            .into_table(corlith_kernel::revisions::RECORDS_TABLE)
            .columns(["id", "action", "item", "summary", "created_at"])
            .values([
                Uuid::now_v7().into(),
                "content.newer".into(),
                Uuid::now_v7().into(),
                serde_json::json!({ "summary": {}, "by": { "kind": "system", "source": "system" } })
                    .into(),
                at.into(),
            ])
            .expect("values")
            .to_owned(),
    )
    .await
    .expect("waiting");
    let (result, out) = exec(&env, &["db", "check-paths"]).await;
    let said = result.expect_err("stuck").to_string();
    assert!(said.contains("1 follow-up(s)"), "{said}");
    assert!(
        out.contains("a follow-up (record) recorded at ") && out.contains("is still waiting"),
        "{out}"
    );
}
