//! **Content files** (ARCHITECTURE "Tools", "Content files"): `corlith content export`, `import`
//! and `prune`, the command line's operator's only, on every backend `TEST_DATABASE_URL` selects.
//!
//! What is proven here: a site's keyed items, terms and menu links go out as files and come back
//! into a fresh site as the same files (the round trip), and onto their own site changing nothing
//! — references to items without a key, a draft in review and a body with Windows line ends
//! included (forty-fifth review AL1, AL5, AL13); a second import changes nothing and writes no
//! revision; an import is checked whole before anything is written — a reference to an item the
//! import creates included (AL3) — and saves through the content tools' own path (attribution,
//! the run's two audit records); it changes only what a file gives, empties only what a file gives
//! empty and says so, and names a change of format (AL8); it never takes an item down; a directory
//! reaching outside itself, or a file in the layout's directories that is not of the layout, is
//! refused, and a file beside them passed over; a crafted file is refused quickly (AL7); export is
//! recorded (AL4); a prune deletes only the set its dry run listed, by digest, with what goes with
//! each item counted, never over a type without files nor a menu without its file (AL2), and each
//! deletion within that set under its own locks (forty-seventh review AN4); the dry run names the
//! format of every formatted text a file gives (AN2) and every value the item holds that its file
//! does not give (AN5), and an import can be held to it (AN13); no other front and no one but the
//! operator may call them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use clap::Parser;
use corlith_auth::{NewUser, User};
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Error, Identifier, Result};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, Query};
use corlith_kernel::governance::{self, Actor, AuditQuery, Bearer, Origin, Source};
use corlith_kernel::tools::{self, Front, Invoker, OperatorKey};
use corlith_kernel::{App, AppBuilder, AppContext};
use corlith_paths::menu::{LinkTarget, MenuLink};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

const CONFIRMED: tools::Flags = tools::Flags {
    confirmed: true,
    dry_run: false,
};

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("an identifier")
}

fn operator() -> Invoker {
    Invoker::operator(&OperatorKey::testing())
}

/// A site with a term set `tags` and an article field `topic` naming a term.
async fn site(db: Db) -> App {
    let app = AppBuilder::testing(db).build().await.expect("builds");
    let ctx = app.context();
    corlith_kernel::terms::create_set(ctx, &Actor::testing_operator(), name("tags"), "Tags", "")
        .await
        .expect("a term set");
    let mut article = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("article");
    article.fields.push(
        corlith_entity::FieldDefinition::new(name("topic"), "Topic", name("entity_reference"))
            .settings(json!({ "target_type": "term", "on_delete": "set_null" })),
    );
    article.fields.push(corlith_entity::FieldDefinition::new(
        name("rating"),
        "Rating",
        name("integer"),
    ));
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), article)
        .await
        .expect("fields");
    app
}

/// Run `corlith <args>` (a tool command) on `ctx` as `invoker`: the result and what it printed.
async fn cli(
    ctx: &AppContext,
    invoker: &Invoker,
    args: &[&str],
    stdin: &str,
) -> (Result<()>, String) {
    let cli = Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
        .unwrap_or_else(|error| panic!("{args:?} does not parse: {error}"));
    let command = cli.command.tool().expect("a tool command").clone();
    let mut out = Vec::new();
    let mut input = stdin.as_bytes();
    let result = corlith_cli::tool::run_in(
        ctx,
        &command,
        &Environment::default(),
        &mut Io {
            out: &mut out,
            input: &mut input,
        },
        invoker,
    )
    .await;
    (result, String::from_utf8(out).expect("utf-8"))
}

async fn run(ctx: &AppContext, tool: &str, input: Value) -> Value {
    tools::run(ctx, &operator(), tool, input, CONFIRMED)
        .await
        .unwrap_or_else(|error| panic!("{tool}: {error}"))
        .output
}

/// Every revision's id.
async fn revision_ids(ctx: &AppContext) -> BTreeSet<Uuid> {
    ctx.db
        .fetch_all::<(Uuid,)>(
            &Query::select()
                .column("id")
                .from("entity_revisions")
                .to_owned(),
        )
        .await
        .expect("revisions")
        .into_iter()
        .map(|(id,)| id)
        .collect()
}

/// The audit records of `action`, newest first (waiting content records carried out first).
async fn audit(ctx: &AppContext, action: &str) -> Vec<governance::AuditEntry> {
    corlith_kernel::revisions::carry_out(ctx)
        .await
        .expect("carried out");
    governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 100,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
}

/// Fill a site with content to export: keyed items of both types, a keyed term, an item naming
/// the term, an unkeyed item, a menu with links to keyed items, a path and an unkeyed item.
async fn fill(ctx: &AppContext) {
    let term = run(
        ctx,
        "term.create",
        json!({ "type": "tags", "title": "Rust", "key": "rust" }),
    )
    .await;
    let about = run(
        ctx,
        "content.create",
        json!({ "type": "page", "title": "About us", "key": "about", "values": { "body": "We make things.\n\nSecond paragraph — ünïcödé." } }),
    )
    .await;
    run(
        ctx,
        "content.publish",
        json!({ "type": "page", "id": about["id"] }),
    )
    .await;
    run(
        ctx,
        "content.create",
        json!({ "type": "article", "title": "Hello", "key": "hello", "values": { "body": "Text", "topic": term["id"], "rating": 4 } }),
    )
    .await;
    let unkeyed = run(
        ctx,
        "content.create",
        json!({ "type": "article", "title": "No key" }),
    )
    .await;
    let link = |id: &str, target: LinkTarget, position: i32| MenuLink {
        id: id.to_owned(),
        title: id.to_owned(),
        target,
        position,
        enabled: true,
        children: Vec::new(),
    };
    let about_id = Uuid::try_parse(about["id"].as_str().expect("an id")).expect("a uuid");
    let unkeyed_id = Uuid::try_parse(unkeyed["id"].as_str().expect("an id")).expect("a uuid");
    let mut top = link("about", LinkTarget::Item { id: about_id }, 0);
    top.children.push(link(
        "contact",
        LinkTarget::Path {
            path: "/contact".to_owned(),
        },
        1,
    ));
    corlith_kernel::paths::save_menu(
        ctx,
        &Actor::testing_operator(),
        "main",
        "Main navigation",
        vec![top, link("hidden", LinkTarget::Item { id: unkeyed_id }, 2)],
    )
    .await
    .expect("a menu");
}

/// The files below `dir`, as the command line reads them.
fn files_of(dir: &Path) -> BTreeMap<String, String> {
    corlith_cli::files::read_tree(dir).expect("read")
}

/// A second, empty database on the server the test runs on.
async fn fresh_database() -> corlith_db::testing::TestDatabase {
    let url = corlith_db::testing::test_database_url().expect("a test database");
    corlith_db::testing::TestDatabase::create(&url)
        .await
        .expect("a second database")
}

/// The address an import's save generates from the pattern is recorded as the operator's.
#[corlith_db::test]
async fn an_imported_items_generated_address_is_the_operators_record(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    corlith_kernel::paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        "content",
        "article",
        "{title}",
        "",
        "",
    )
    .await
    .expect("pattern");
    let files = json!({
        "corlith-content.yml": "format: 1\ncontent:\n- article\n",
        "content/article/s.md": "---\ntype: article\nkey: s\ntitle: Seen\npublished: true\n---\nWords\n",
    });
    run(ctx, "content.import", json!({ "files": files })).await;
    let records = audit(ctx, "paths.alias.update").await;
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].summary["after"], json!("/seen"));
    assert_eq!(records[0].actor_kind, "operator");
}

/// The round trip: export → a fresh site → import → export gives the very same files; the
/// export holds no id, no account and nothing unkeyed; a second import changes nothing and writes
/// no revision; every save names the operator, the command line and the import, and the run is
/// one `content.import` audit record naming every revision it wrote.
#[corlith_db::test]
async fn content_goes_out_and_comes_back_as_the_same_files(db: Db) {
    use corlith_db::sea_query::ExprTrait;
    let from = site(db).await;
    fill(from.context()).await;
    let first = tempfile::tempdir().expect("tempdir");
    let dir = first.path().join("content");
    let (ran, out) = cli(
        from.context(),
        &operator(),
        &["content", "export", dir.to_str().expect("a path")],
        "",
    )
    .await;
    ran.expect("exported");
    assert!(out.contains("Exported 2 item(s), 1 term(s)"), "{out}");
    assert!(out.contains("without a key are not written"), "{out}");
    let exported = files_of(&dir);
    let paths: Vec<&str> = exported.keys().map(String::as_str).collect();
    assert_eq!(
        paths,
        [
            "content/article/hello.md",
            "content/page/about.md",
            "corlith-content.yml",
            "menu/footer.yml",
            "menu/main.yml",
            "term/tags/rust.md",
        ]
    );
    let hello = &exported["content/article/hello.md"];
    assert!(hello.contains("topic: key:tags/rust"), "{hello}");
    assert!(
        !exported["menu/main.yml"].contains("hidden"),
        "an unkeyed item's link is not written"
    );
    let everything = exported.values().cloned().collect::<String>();
    for id in revision_ids(from.context()).await {
        assert!(!everything.contains(&id.to_string()), "no revision id");
    }
    assert!(!everything.contains("@example.com") && !everything.contains("owner"));

    let database = fresh_database().await;
    let to = site(database.db()).await;
    let before = revision_ids(to.context()).await;
    let (ran, out) = cli(
        to.context(),
        &operator(),
        &["content", "import", dir.to_str().expect("a path")],
        "",
    )
    .await;
    ran.expect("imported");
    assert!(out.contains("3 created"), "{out}");
    let made: Vec<corlith_entity::Revision> = {
        let mut made = Vec::new();
        for id in revision_ids(to.context()).await.difference(&before) {
            made.push(
                to.context()
                    .entities
                    .get_revision(*id)
                    .await
                    .expect("a revision"),
            );
        }
        made
    };
    assert!(!made.is_empty());
    for revision in &made {
        let by = revision.attribution.clone().expect("attributed");
        assert_eq!(
            (
                by.kind.as_str(),
                by.front.as_deref(),
                by.tool.as_deref(),
                by.token
            ),
            ("operator", Some("cli"), Some("content.import"), None)
        );
    }
    // The run is recorded when it starts and when it ends, both naming it; the second names
    // every revision written (forty-fifth review AL3).
    let runs = audit(to.context(), "content.import").await;
    assert_eq!(runs.len(), 2, "{runs:?}");
    let (completed, started) = (&runs[0], &runs[1]);
    assert_eq!(started.summary["phase"], "started");
    assert_eq!(completed.summary["phase"], "completed");
    assert_eq!(completed.summary["run"], started.summary["run"]);
    assert_eq!(completed.summary["completed"], true);
    assert_eq!(
        completed.summary["revisions"],
        json!(made.len()),
        "{:?}",
        completed.summary
    );
    let mut named: Vec<String> = made
        .iter()
        .map(|revision| revision.id.to_string())
        .collect();
    named.sort();
    assert_eq!(completed.summary["revision_ids"], json!(named));
    assert!(
        completed.summary["digest"]
            .as_str()
            .is_some_and(|digest| digest.len() == 64)
    );
    // AL3: the digest is recomputed, and a run without a record of its end is named.
    let environment = Environment {
        db: Some(database.db()),
        ..Environment::default()
    };
    let verify = async || {
        let parsed = Cli::try_parse_from(["corlith", "audit", "verify", "--content"]);
        let mut out = Vec::new();
        let mut input = "".as_bytes();
        let ran = corlith_cli::run(
            parsed.expect("parses").command,
            &environment,
            &mut Io {
                out: &mut out,
                input: &mut input,
            },
            &OperatorKey::testing(),
        )
        .await;
        (ran, String::from_utf8(out).expect("utf-8"))
    };
    let (ran, out) = verify().await;
    ran.expect("intact");
    assert!(!out.contains("content import"), "{out}");
    let run = completed.summary["run"].as_str().expect("a run").to_owned();
    let revision = made[0].id;
    let hash = made[0].hash.clone().expect("hashed");
    let set_hash = async |value: &str| {
        let update = Query::update()
            .table("entity_revisions")
            .value("hash", value)
            .and_where(Expr::col("id").eq(revision))
            .to_owned();
        to.context().db.execute(&update).await.expect("updated");
    };
    set_hash(&"0".repeat(64)).await;
    let (ran, _) = verify().await;
    let said = ran.expect_err("changed").to_string();
    assert!(
        said.contains(&format!("content import {run} wrote no longer give")),
        "{said}"
    );
    set_hash(&hash).await;
    // Past the handle that keeps the log to the gate, as a crash before the record would leave it.
    let end = format!(
        "DELETE FROM {} WHERE seq >= {}",
        governance::audit::AUDIT_TABLE,
        completed.seq.expect("chained")
    );
    // The guard that keeps the log whole goes first.
    let guard = match database.db().backend() {
        corlith_db::Backend::Postgres => {
            "DROP TRIGGER authority_audit_append_only ON authority_audit"
        }
        _ => "DROP TRIGGER authority_audit_no_delete",
    };
    corlith_db::testing::execute_raw(&database.db(), guard)
        .await
        .expect("unguarded");
    corlith_db::testing::execute_raw(&database.db(), &end)
        .await
        .expect("cut short");
    let (ran, out) = verify().await;
    ran.expect("a run cut short is no break");
    assert!(
        out.contains(&format!("content import {run}, started ")),
        "{out}"
    );

    // Export is recorded too (forty-fifth review AL4).
    let exports = audit(from.context(), "content.export").await;
    assert_eq!(exports.len(), 1);
    assert_eq!(exports[0].summary["items"], 2);

    let second = tempfile::tempdir().expect("tempdir");
    let again = second.path().join("content");
    let (ran, _) = cli(
        to.context(),
        &operator(),
        &["content", "export", again.to_str().expect("a path")],
        "",
    )
    .await;
    ran.expect("exported again");
    assert_eq!(files_of(&again), exported, "the same files");

    // Idempotent: nothing changes, no revision is written.
    let before = revision_ids(to.context()).await;
    let (ran, out) = cli(
        to.context(),
        &operator(),
        &["content", "import", dir.to_str().expect("a path")],
        "",
    )
    .await;
    ran.expect("imported again");
    assert!(out.contains("0 created, 0 updated"), "{out}");
    assert_eq!(revision_ids(to.context()).await, before, "no revision");
    drop(to);
    database.drop_database().await.expect("dropped");
}

/// A dry run says what would be done, through the same checks, and changes nothing; an import
/// with one bad file writes nothing at all, and names the file.
#[corlith_db::test]
async fn an_import_is_checked_whole_and_its_dry_run_changes_nothing(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let manifest = "format: 1\ncontent:\n- page\nterm: []\nmenu: []\n";
    let good = "---\ntype: page\nkey: welcome\ntitle: Welcome\npublished: false\n---\nHi.\n";
    let files = |extra: Option<(&str, &str)>| {
        let mut files = json!({
            "corlith-content.yml": manifest,
            "content/page/welcome.md": good,
        });
        if let Some((path, text)) = extra {
            files[path] = json!(text);
        }
        json!({ "files": files })
    };
    let before = revision_ids(ctx).await;
    let dry = tools::run(
        ctx,
        &operator(),
        "content.import",
        files(None),
        tools::Flags {
            confirmed: false,
            dry_run: true,
        },
    )
    .await
    .expect("a dry run");
    assert_eq!(dry.output["created"], 1);
    assert!(
        dry.text.join("\n").contains("would be created"),
        "{:?}",
        dry.text
    );
    assert_eq!(revision_ids(ctx).await, before, "a dry run writes nothing");
    for (path, text, field) in [
        (
            "content/page/bad.md",
            "---\ntype: page\nkey: bad\ntitle: Bad\npublished: false\nowner: root\n---\n",
            "files.content/page/bad.md",
        ),
        (
            "content/page/other.md",
            "---\ntype: page\nkey: mismatch\ntitle: X\npublished: false\n---\n",
            "files.content/page/other.md",
        ),
        ("../outside.md", "---\n", "files.../outside.md"),
        (
            "content/article/reference.md",
            "---\ntype: article\nkey: reference\ntitle: R\npublished: false\nvalues:\n  topic: key:tags/none\n---\n",
            "files.content/article/reference.md",
        ),
        (
            "content/page/id.md",
            "---\ntype: page\nkey: id\ntitle: R\npublished: false\nvalues:\n  body: 0190\n---\n",
            "files.content/page/id.md",
        ),
    ] {
        let refused = tools::run(
            ctx,
            &operator(),
            "content.import",
            files(Some((path, text))),
            CONFIRMED,
        )
        .await;
        let Err(Error::Validation(errors)) = refused else {
            panic!("{path}: refused, not {refused:?}");
        };
        assert!(
            errors.iter().any(|(at, _)| at.starts_with(field)),
            "{path}: {errors:?}"
        );
        assert_eq!(revision_ids(ctx).await, before, "{path}: nothing written");
    }
    run(ctx, "content.import", files(None)).await;
    assert_eq!(revision_ids(ctx).await.len(), before.len() + 1);
}

/// An import never takes an item down, never changes a key, and saves as the content tools do: a
/// file that unpublishes a published item is refused; a changed file updates its item. Forty-fifth
/// review AL1: a field the file does not give is left as it is; a field it gives empty is emptied,
/// and the dry run names it as emptied.
#[corlith_db::test]
async fn an_import_updates_but_never_takes_down(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let made = run(
        ctx,
        "content.create",
        json!({ "type": "article", "title": "Live", "key": "live", "values": { "body": "Old", "rating": 2 } }),
    )
    .await;
    run(
        ctx,
        "content.publish",
        json!({ "type": "article", "id": made["id"] }),
    )
    .await;
    let manifest = "format: 1\ncontent:\n- article\n";
    let file = |published: bool, extra: &str| {
        json!({ "files": {
            "corlith-content.yml": manifest,
            "content/article/live.md": format!("---\ntype: article\nkey: live\ntitle: Live\npublished: {published}\n{extra}---\nNew\n"),
        }})
    };
    let down = tools::run(
        ctx,
        &operator(),
        "content.import",
        file(false, ""),
        CONFIRMED,
    )
    .await;
    assert!(matches!(down, Err(Error::Validation(_))), "{down:?}");
    let updated = run(ctx, "content.import", file(true, "")).await;
    assert_eq!(updated["updated"], 1, "{updated}");
    let shown = || async {
        run(
            ctx,
            "content.show",
            json!({ "type": "article", "id": "key:live" }),
        )
        .await
    };
    let live = shown().await;
    assert_eq!(live["published"], true);
    assert_eq!(live["fields"]["body"], "New");
    assert_eq!(
        live["fields"]["rating"], 2,
        "a value the file does not give is left as it is: {live}"
    );
    let emptying = file(true, "values:\n  rating: null\n");
    let dry = tools::run(
        ctx,
        &operator(),
        "content.import",
        emptying.clone(),
        tools::Flags {
            confirmed: false,
            dry_run: true,
        },
    )
    .await
    .expect("a dry run");
    assert_eq!(
        dry.output["files"][0]["changes"],
        json!(["fields.rating (emptied)"]),
        "{}",
        dry.output
    );
    assert_eq!(
        shown().await["fields"]["rating"],
        2,
        "a dry run changes nothing"
    );
    run(ctx, "content.import", emptying).await;
    assert!(
        shown().await["fields"]["rating"].is_null(),
        "a value the file gives empty is emptied"
    );
    // The body too: a file without text leaves it, one that says `body: null` empties it.
    let bodiless = |values: &str| {
        json!({ "files": {
            "corlith-content.yml": manifest,
            "content/article/live.md": format!("---\ntype: article\nkey: live\ntitle: Live\npublished: true\n{values}---\n"),
        }})
    };
    let left = run(ctx, "content.import", bodiless("")).await;
    assert_eq!(left["unchanged"], 1, "{left}");
    assert_eq!(shown().await["fields"]["body"], "New", "no text, no change");
    let emptied = run(ctx, "content.import", bodiless("values:\n  body: null\n")).await;
    assert_eq!(
        emptied["files"][0]["changes"],
        json!(["fields.body (emptied)"]),
        "{emptied}"
    );
    assert!(shown().await["fields"]["body"].is_null());
}

/// A prune deletes the keyed items that have no file, among the types the manifest lists, only
/// with the count its dry run listed; never over a directory without item files; each deletion
/// recorded in the audit log.
#[corlith_db::test]
async fn a_prune_deletes_only_what_its_dry_run_listed(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    for key in ["kept", "gone"] {
        run(
            ctx,
            "content.create",
            json!({ "type": "page", "title": key, "key": key }),
        )
        .await;
    }
    run(
        ctx,
        "content.create",
        json!({ "type": "page", "title": "No key" }),
    )
    .await;
    run(
        ctx,
        "content.create",
        json!({ "type": "article", "title": "Other type", "key": "elsewhere" }),
    )
    .await;
    let manifest = "format: 1\ncontent:\n- page\n";
    let input = |expect: Option<&str>| {
        let mut input = json!({ "files": {
            "corlith-content.yml": manifest,
            "content/page/kept.md": "---\ntype: page\nkey: kept\ntitle: kept\npublished: false\n---\n",
        }});
        if let Some(expect) = expect {
            input["expect"] = json!(expect);
        }
        input
    };
    let dry = tools::run(
        ctx,
        &operator(),
        "content.prune",
        input(None),
        tools::Flags {
            confirmed: false,
            dry_run: true,
        },
    )
    .await
    .expect("a dry run");
    assert_eq!(dry.output["items"], json!(["page/gone: gone"]));
    assert_eq!(dry.output["count"], 1);
    let digest = dry.output["digest"].as_str().expect("a digest").to_owned();
    assert_eq!(digest.len(), 64);
    assert!(
        dry.text.join("\n").contains(&format!("--expect {digest}")),
        "{:?}",
        dry.text
    );
    let unconfirmed = tools::run(
        ctx,
        &operator(),
        "content.prune",
        input(Some(&digest)),
        tools::Flags::default(),
    )
    .await;
    assert!(unconfirmed.is_err(), "destructive: confirmed");
    let without = tools::run(ctx, &operator(), "content.prune", input(None), CONFIRMED).await;
    assert!(matches!(without, Err(Error::Validation(_))), "{without:?}");
    let wrong = tools::run(
        ctx,
        &operator(),
        "content.prune",
        input(Some("1")),
        CONFIRMED,
    )
    .await;
    assert!(matches!(wrong, Err(Error::Conflict(_))), "{wrong:?}");
    let empty = tools::run(
        ctx,
        &operator(),
        "content.prune",
        json!({ "files": { "corlith-content.yml": manifest }, "expect": digest }),
        CONFIRMED,
    )
    .await;
    assert!(matches!(empty, Err(Error::Validation(_))), "{empty:?}");
    // Forty-fifth review AL2 (exploit): the set changes and keeps its size — `gone` is changed
    // meanwhile — so the digest the dry run printed no longer names it: nothing is deleted.
    run(
        ctx,
        "content.update",
        json!({ "type": "page", "id": "key:gone", "title": "gone, changed" }),
    )
    .await;
    let changed = tools::run(
        ctx,
        &operator(),
        "content.prune",
        input(Some(&digest)),
        CONFIRMED,
    )
    .await;
    assert!(matches!(changed, Err(Error::Conflict(_))), "{changed:?}");
    let dry = tools::run(
        ctx,
        &operator(),
        "content.prune",
        input(None),
        tools::Flags {
            confirmed: false,
            dry_run: true,
        },
    )
    .await
    .expect("a dry run");
    assert_eq!(dry.output["count"], 1, "the same size");
    let digest = dry.output["digest"].as_str().expect("a digest").to_owned();
    let deletions = audit(ctx, "content.delete").await.len();
    run(ctx, "content.prune", input(Some(&digest))).await;
    assert_eq!(audit(ctx, "content.delete").await.len(), deletions + 1);
    let gone = tools::run(
        ctx,
        &operator(),
        "content.show",
        json!({ "type": "page", "id": "key:gone" }),
        tools::Flags::default(),
    )
    .await;
    assert!(matches!(gone, Err(Error::NotFound(_))), "{gone:?}");
    for kept in [("page", "key:kept"), ("article", "key:elsewhere")] {
        run(ctx, "content.show", json!({ "type": kept.0, "id": kept.1 })).await;
    }
}

async fn account(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            user.id,
            roles.iter().copied(),
        )
        .await
        .expect("roles");
    user
}

/// Exploit: the file tools are the command line's operator's only. A signed-in administrator
/// through the web API or the agent interface, and an administrator's session on the command
/// line's front, are refused every one of them, dry runs included, and nothing is written.
#[corlith_db::test]
async fn only_the_operator_may_use_the_file_tools(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    let principal = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let input = |tool: &str| match tool {
        "content.export" => json!({}),
        _ => json!({ "files": {
            "corlith-content.yml": "format: 1\ncontent:\n- page\n",
            "content/page/a.md": "---\ntype: page\nkey: a\ntitle: A\npublished: false\n---\n",
        }, }),
    };
    let before = revision_ids(ctx).await;
    for front in Front::ALL {
        let person = Invoker::of(
            principal.clone(),
            Actor::for_request(
                &principal,
                Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
                Source::Api,
            ),
            front,
        );
        for tool in ["content.export", "content.import", "content.prune"] {
            for flags in [
                CONFIRMED,
                tools::Flags {
                    confirmed: false,
                    dry_run: true,
                },
            ] {
                let refused = tools::run(ctx, &person, tool, input(tool), flags).await;
                // Refused: not offered on its front, not the operator, or (a dry run of export,
                // which has none) no dry run at all — never run.
                assert!(
                    matches!(
                        refused,
                        Err(Error::AccessDenied(_) | Error::NotFound(_) | Error::Validation(_))
                    ),
                    "{front:?} {tool}: {refused:?}"
                );
            }
        }
    }
    // Forty-seventh review AN18: a directory of nothing but the manifest reaches no read that
    // refuses by itself, so the plan's own check is what refuses it.
    let person = Invoker::of(
        principal.clone(),
        Actor::for_request(
            &principal,
            Origin::testing(Bearer::Session, true).with_session("0123456789abcdef".to_owned()),
            Source::Api,
        ),
        Front::Cli,
    );
    let empty = json!({ "files": { "corlith-content.yml": "format: 1\n" } });
    let refused = tools::run(ctx, &person, "content.import", empty.clone(), CONFIRMED).await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );
    assert!(audit(ctx, "content.import").await.is_empty());
    run(ctx, "content.import", empty).await;
    assert_eq!(revision_ids(ctx).await, before);
}

/// Exploit: a directory holding a link (to a file outside it) is refused before anything is read
/// or written, through the command line (Unix: symbolic links need no privilege there).
#[cfg(unix)]
#[corlith_db::test]
async fn a_directory_with_a_link_is_refused(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let outside = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        outside.path().join("secret.md"),
        "---\ntype: page\nkey: secret\ntitle: Secret\npublished: true\n---\n",
    )
    .expect("a file outside");
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("corlith-content.yml"),
        "format: 1\ncontent:\n- page\n",
    )
    .expect("manifest");
    std::fs::create_dir_all(dir.path().join("content/page")).expect("dirs");
    std::os::unix::fs::symlink(
        outside.path().join("secret.md"),
        dir.path().join("content/page/secret.md"),
    )
    .expect("a link");
    let before = revision_ids(ctx).await;
    let (ran, _) = cli(
        ctx,
        &operator(),
        &["content", "import", dir.path().to_str().expect("a path")],
        "",
    )
    .await;
    assert!(matches!(ran, Err(Error::Validation(_))), "{ran:?}");
    assert_eq!(revision_ids(ctx).await, before);
}

/// The dry run of `files` (a map of path → text) as the operator: its output.
async fn dry_import(ctx: &AppContext, files: Value) -> Result<Value> {
    tools::run(
        ctx,
        &operator(),
        "content.import",
        json!({ "files": files }),
        tools::Flags {
            confirmed: false,
            dry_run: true,
        },
    )
    .await
    .map(|ran| ran.output)
}

/// A site's own export imported onto it changes nothing and writes no revision (forty-fifth
/// review AL1, exploit): references to items without a key — one alone, and one among keyed ones
/// in a list — are marked `kept` and left as they are; a body stored with Windows line ends is no
/// change (AL13); an item of a staged type with a draft in review is exported, compared and left
/// as that draft (AL5). Before, the import emptied the references export could not write and
/// wrote the published version over the draft. On all four databases.
#[corlith_db::test]
async fn an_export_imported_on_its_own_site_changes_nothing(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let mut article = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("article");
    article.fields.push(
        corlith_entity::FieldDefinition::new(name("related"), "Related", name("entity_reference"))
            .settings(json!({ "target_type": "content", "on_delete": "set_null" }))
            .cardinality(corlith_entity::Cardinality::Unlimited),
    );
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), article)
        .await
        .expect("fields");
    let unkeyed_term = run(
        ctx,
        "term.create",
        json!({ "type": "tags", "title": "No key" }),
    )
    .await;
    let keyed_page = run(
        ctx,
        "content.create",
        json!({ "type": "page", "title": "Keyed", "key": "keyed", "values": { "body": "Line one\r\nLine two" } }),
    )
    .await;
    let unkeyed_page = run(
        ctx,
        "content.create",
        json!({ "type": "page", "title": "No key" }),
    )
    .await;
    let hello = run(
        ctx,
        "content.create",
        json!({ "type": "article", "title": "Hello", "key": "hello", "values": {
            "body": "Text",
            "topic": unkeyed_term["id"],
            "related": [keyed_page["id"], unkeyed_page["id"]],
        } }),
    )
    .await;
    // A staged type, an item published by a move, then a draft of it in review.
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            corlith_entity::Subtype::new(name("content"), name("report"), "Report").with_field(
                corlith_entity::FieldDefinition::new(name("body"), "Body", name("text")),
            ),
        )
        .await
        .expect("a type");
    corlith_kernel::stages::config::save(
        ctx,
        &Actor::testing_operator(),
        serde_json::from_value(json!({
            "name": "editorial",
            "label": "Editorial",
            "stages": [
                { "name": "draft", "label": "Draft" },
                { "name": "published", "label": "Published", "live": true }
            ],
            "start": "draft",
            "moves": [{ "name": "direct", "label": "Publish", "from": ["draft"], "to": "published" }],
            "subtypes": ["report"]
        }))
        .expect("a stage set"),
        true,
    )
    .await
    .expect("saved");
    let report = run(
        ctx,
        "content.create",
        json!({ "type": "report", "title": "Report", "key": "report", "values": { "body": "Published words" } }),
    )
    .await;
    let root = account(ctx, "root", &["administrator"]).await;
    let admin = ctx
        .access
        .principal_for(Some(root.id))
        .await
        .expect("principal");
    let report_id = Uuid::try_parse(report["id"].as_str().expect("an id")).expect("a uuid");
    let stored = ctx.entities.get_raw(report_id).await.expect("stored");
    ctx.entity_access
        .make_move(
            &admin,
            report_id,
            stored.revision_id,
            corlith_kernel::stages::items::Version::Latest,
            &corlith_kernel::stages::items::MoveRequest::new("direct", ""),
        )
        .await
        .expect("published");
    run(
        ctx,
        "content.update",
        json!({ "type": "report", "id": "key:report", "title": "Draft title", "values": { "body": "Draft words" } }),
    )
    .await;
    assert!(
        ctx.entities
            .get_raw(report_id)
            .await
            .expect("stored")
            .pending
            .is_some(),
        "a draft in review"
    );

    let out = tempfile::tempdir().expect("tempdir");
    let dir = out.path().join("content");
    let (ran, printed) = cli(
        ctx,
        &operator(),
        &["content", "export", dir.to_str().expect("a path")],
        "",
    )
    .await;
    ran.expect("exported");
    assert!(printed.contains("Kept as it is on import"), "{printed}");
    let files = files_of(&dir);
    let hello_file = &files["content/article/hello.md"];
    assert!(
        hello_file.contains("kept:\n- related\n- topic\n"),
        "{hello_file}"
    );
    assert!(
        files["content/report/report.md"].contains("Draft words"),
        "the version a change builds on is exported"
    );
    assert!(!files["content/page/keyed.md"].contains('\r'));

    let before = revision_ids(ctx).await;
    let dry = dry_import(ctx, serde_json::to_value(&files).expect("files"))
        .await
        .expect("a dry run");
    assert_eq!(
        (dry["created"].clone(), dry["updated"].clone()),
        (json!(0), json!(0)),
        "{}",
        dry
    );
    let (ran, printed) = cli(
        ctx,
        &operator(),
        &["content", "import", dir.to_str().expect("a path")],
        "",
    )
    .await;
    ran.expect("imported");
    assert!(printed.contains("0 created, 0 updated"), "{printed}");
    assert_eq!(revision_ids(ctx).await, before, "no revision written");
    let hello = ctx
        .entities
        .get_raw(Uuid::try_parse(hello["id"].as_str().expect("an id")).expect("a uuid"))
        .await
        .expect("hello");
    assert_eq!(hello.fields["topic"], unkeyed_term["id"], "kept");
    assert_eq!(
        hello.fields["related"],
        json!([keyed_page["id"], unkeyed_page["id"]]),
        "kept, every element"
    );
    let report = ctx.entities.get_raw(report_id).await.expect("stored");
    let draft = ctx.entities.latest(&report).await.expect("latest");
    assert_eq!(
        draft.title, "Draft title",
        "the draft in review is as it was"
    );
    assert_eq!(report.title, "Report", "and the published version too");
}

/// Forty-fifth review AL8: a file that changes a formatted body's text format is shown as a
/// change of format in the dry run, not as an edit of the text; AL7: a crafted file — an alias
/// expansion — is refused at once, its dry run included; AL13: a file beside the layout's
/// directories is passed over and listed.
#[corlith_db::test]
async fn a_dry_run_names_a_format_change_and_refuses_a_crafted_file(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            corlith_entity::Subtype::new(name("content"), name("story"), "Story").with_field(
                corlith_entity::FieldDefinition::new(name("body"), "Body", name("formatted_text")),
            ),
        )
        .await
        .expect("a type");
    run(
        ctx,
        "content.create",
        json!({ "type": "story", "title": "S", "key": "s", "values": { "body": { "value": "Words", "format": "plain" } } }),
    )
    .await;
    let manifest = "format: 1\ncontent:\n- story\n";
    let file = |format: &str| {
        json!({
            "corlith-content.yml": manifest,
            "content/story/s.md": format!("---\ntype: story\nkey: s\ntitle: S\npublished: false\nbody_format: {format}\n---\nWords\n"),
            "README.md": "# Our content",
        })
    };
    let same = dry_import(ctx, file("plain")).await.expect("a dry run");
    assert_eq!(same["unchanged"], 1, "{same}");
    assert_eq!(same["passed_over"], json!(["README.md"]));
    let changed = dry_import(ctx, file("basic")).await.expect("a dry run");
    assert_eq!(
        changed["files"][0]["changes"],
        json!(["fields.body (format plain → basic)"]),
        "{}",
        changed
    );
    // An expansion: each line repeats the one before a hundred times.
    let mut values = String::from("values:\n  l0: &l0 [x, x, x, x, x, x, x, x, x, x]\n");
    for level in 1..8 {
        let below = vec![format!("*l{}", level - 1); 100].join(", ");
        values.push_str(&format!("  l{level}: &l{level} [{below}]\n"));
    }
    let crafted = json!({
        "corlith-content.yml": manifest,
        "content/story/s.md": format!("---\ntype: story\nkey: s\ntitle: S\npublished: false\nbody_format: plain\n{values}---\nWords\n"),
    });
    let started = std::time::Instant::now();
    let refused = dry_import(ctx, crafted).await;
    let Err(Error::Validation(errors)) = refused else {
        panic!("refused: {refused:?}");
    };
    assert!(
        errors
            .iter()
            .any(|(field, _)| field == "files.content/story/s.md"),
        "{errors:?}"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "refused before anything is expanded"
    );
}

/// Forty-fifth review AL3 (exploit): a reference to an item the same import creates was checked
/// against the field's rules only at the commit, after earlier files were saved. It is checked
/// with the plan: a reference to an item of a type the field does not take refuses the import, and
/// nothing is written.
#[corlith_db::test]
async fn a_reference_to_an_item_the_import_creates_is_checked_before_anything_is_written(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let mut article = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("article");
    article.fields.push(
        corlith_entity::FieldDefinition::new(name("page"), "Page", name("entity_reference"))
            .settings(json!({ "target_type": "content", "target_subtypes": ["page"], "on_delete": "set_null" })),
    );
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), article)
        .await
        .expect("fields");
    let files = |target: &str| {
        json!({
            "corlith-content.yml": "format: 1\ncontent:\n- article\n- page\n",
            "content/page/first.md": "---\ntype: page\nkey: first\ntitle: First\npublished: false\n---\n",
            "content/article/other.md": "---\ntype: article\nkey: other\ntitle: Other\npublished: false\n---\nText\n",
            "content/article/zeta.md": format!("---\ntype: article\nkey: zeta\ntitle: Zeta\npublished: false\nvalues:\n  page: key:{target}\n---\nText\n"),
        })
    };
    let before = revision_ids(ctx).await;
    let refused = tools::run(
        ctx,
        &operator(),
        "content.import",
        json!({ "files": files("article/other") }),
        CONFIRMED,
    )
    .await;
    let Err(Error::Validation(errors)) = refused else {
        panic!("refused: {refused:?}");
    };
    assert!(
        errors
            .iter()
            .any(|(field, _)| field.starts_with("files.content/article/zeta.md")),
        "{errors:?}"
    );
    assert_eq!(revision_ids(ctx).await, before, "nothing written");
    let made = run(
        ctx,
        "content.import",
        json!({ "files": files("page/first") }),
    )
    .await;
    assert_eq!(made["created"], 3, "{made}");
}

/// Forty-fifth review AL2: a prune is refused for a type the manifest lists that has keyed items
/// and no file at all; a menu without its file keeps its links; what deleting an item removes
/// besides (here, an item whose reference to it cascades) is listed and counted.
#[corlith_db::test]
async fn a_prune_refuses_a_type_without_files_and_counts_what_goes_with_each(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let mut article = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("article");
    article.fields.push(
        corlith_entity::FieldDefinition::new(name("parent"), "Parent", name("entity_reference"))
            .settings(json!({ "target_type": "content", "on_delete": "cascade" })),
    );
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), article)
        .await
        .expect("fields");
    let gone = run(
        ctx,
        "content.create",
        json!({ "type": "page", "title": "Gone", "key": "gone" }),
    )
    .await;
    run(
        ctx,
        "content.create",
        json!({ "type": "page", "title": "Kept", "key": "kept" }),
    )
    .await;
    run(
        ctx,
        "content.create",
        json!({ "type": "article", "title": "Child", "key": "child", "values": { "body": "b", "parent": gone["id"] } }),
    )
    .await;
    let link = MenuLink {
        id: "contact".to_owned(),
        title: "Contact".to_owned(),
        target: LinkTarget::Path {
            path: "/contact".to_owned(),
        },
        position: 0,
        enabled: true,
        children: Vec::new(),
    };
    corlith_kernel::paths::save_menu(ctx, &Actor::testing_operator(), "main", "Main", vec![link])
        .await
        .expect("a menu");
    let dry = |files: Value| async move {
        tools::run(
            ctx,
            &operator(),
            "content.prune",
            json!({ "files": files }),
            tools::Flags {
                confirmed: false,
                dry_run: true,
            },
        )
        .await
    };
    let kept_page = "---\ntype: page\nkey: kept\ntitle: Kept\npublished: false\n---\n";
    let child = "---\ntype: article\nkey: child\ntitle: Child\npublished: false\n---\nb\n";
    // The manifest lists `article`, which has keyed items, and no article file is there.
    let refused = dry(json!({
        "corlith-content.yml": "format: 1\ncontent:\n- article\n- page\nmenu:\n- main\n",
        "content/page/kept.md": kept_page,
    }))
    .await;
    let Err(Error::Validation(errors)) = refused else {
        panic!("refused: {refused:?}");
    };
    assert!(
        errors
            .iter()
            .any(|(field, _)| field == "files.content/article"),
        "{errors:?}"
    );
    let listed = dry(json!({
        "corlith-content.yml": "format: 1\ncontent:\n- article\n- page\nmenu:\n- main\n",
        "content/page/kept.md": kept_page,
        "content/article/child.md": child,
    }))
    .await
    .expect("a dry run");
    assert_eq!(listed.output["items"], json!(["page/gone: Gone"]));
    let with = listed.output["with"].as_array().expect("a list");
    assert_eq!(with.len(), 1, "{with:?}");
    assert!(
        with[0].as_str().is_some_and(|line| line.contains("Child")),
        "{with:?}"
    );
    assert_eq!(listed.output["count"], 2, "the cascade is counted");
    assert_eq!(
        listed.output["links"],
        json!([]),
        "a menu without its file keeps its links"
    );
    let digest = listed.output["digest"].as_str().expect("a digest");
    run(
        ctx,
        "content.prune",
        json!({ "files": {
            "corlith-content.yml": "format: 1\ncontent:\n- article\n- page\nmenu:\n- main\n",
            "content/page/kept.md": kept_page,
            "content/article/child.md": child,
        }, "expect": digest }),
    )
    .await;
    assert_eq!(
        ctx.paths.menu("main").await.expect("the menu").links.len(),
        1,
        "the link is kept"
    );
}

/// The dry run of a prune of `files` as the operator.
async fn dry_prune(ctx: &AppContext, files: &Value) -> tools::Ran {
    tools::run(
        ctx,
        &operator(),
        "content.prune",
        json!({ "files": files }),
        tools::Flags {
            confirmed: false,
            dry_run: true,
        },
    )
    .await
    .expect("a dry run")
}

/// The changes the dry run `ran` lists for the file at `path`.
fn changes_at(ran: &Value, path: &str) -> Value {
    file_at(ran, path)["changes"].clone()
}

fn file_at<'a>(ran: &'a Value, path: &str) -> &'a Value {
    ran["files"]
        .as_array()
        .expect("files")
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path} in {ran}"))
}

/// Forty-seventh review AN2 (exploit): the dry run named a format only when a stored body changed
/// it, so a new item in the site's least filtered format showed as an ordinary new text. Every
/// formatted text a file gives is named with its format: on a new item, in a field that was
/// empty, under `values`, in a list, and when only the text changes. The other direction: a text
/// that does not change is no change, and one given empty is emptied, not written in a format.
#[corlith_db::test]
async fn a_dry_run_names_the_format_of_every_formatted_text_a_file_gives(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let formatted = |field: &str| {
        corlith_entity::FieldDefinition::new(name(field), field, name("formatted_text"))
    };
    ctx.entity_access
        .create_subtype(
            &Actor::testing_operator(),
            corlith_entity::Subtype::new(name("content"), name("story"), "Story")
                .with_field(formatted("body"))
                .with_field(formatted("summary"))
                .with_field(formatted("notes").cardinality(corlith_entity::Cardinality::Unlimited)),
        )
        .await
        .expect("a type");
    run(
        ctx,
        "content.create",
        json!({ "type": "story", "title": "S", "key": "s", "values": {
            "summary": { "value": "Short", "format": "plain" },
        } }),
    )
    .await;
    let files = |key: &str, front: &str, body: &str| {
        json!({
            "corlith-content.yml": "format: 1\ncontent:\n- story\n",
            format!("content/story/{key}.md"): format!(
                "---\ntype: story\nkey: {key}\ntitle: S\npublished: false\n{front}---\n{body}"
            ),
        })
    };
    let new = dry_import(
        ctx,
        files(
            "new",
            "body_format: basic\nvalues:\n  notes:\n  - format: plain\n    value: a\n  - format: basic\n    value: b\n  summary:\n    format: plain\n    value: c\n",
            "Words\n",
        ),
    )
    .await
    .expect("a dry run");
    let changes = changes_at(&new, "content/story/new.md");
    for named in [
        "fields.body (format basic)",
        "fields.notes (format 1: plain, 2: basic)",
        "fields.summary (format plain)",
    ] {
        assert!(
            changes
                .as_array()
                .is_some_and(|changes| changes.contains(&json!(named))),
            "{named}: {changes}"
        );
    }
    let path = "content/story/s.md";
    let summary = |format: &str, value: &str| {
        format!("values:\n  summary:\n    format: {format}\n    value: '{value}'\n")
    };
    for (front, body, expected) in [
        (
            "body_format: basic\n".to_owned(),
            "Words\n",
            json!(["fields.body (format basic)"]),
        ),
        (
            summary("basic", "Short"),
            "",
            json!(["fields.summary (format plain → basic)"]),
        ),
        (
            summary("plain", "Longer"),
            "",
            json!(["fields.summary (format plain)"]),
        ),
        (summary("plain", "Short"), "", json!([])),
        (
            summary("basic", ""),
            "",
            json!(["fields.summary (emptied)"]),
        ),
        // A body of nothing but an empty line, over an item without one.
        ("body_format: basic\n".to_owned(), "\n", json!([])),
    ] {
        let ran = dry_import(ctx, files("s", &front, body))
            .await
            .expect("a dry run");
        assert_eq!(changes_at(&ran, path), expected, "{front}{body}");
    }
}

/// Forty-seventh review AN3 (exploit): a reference to an item the same import creates was checked
/// in the plan for its type alone; two of them in a field of one value, or more than a field may
/// be given, passed the dry run and failed at the commit, after earlier files were saved. The
/// other direction: two in a field of several values are imported.
#[corlith_db::test]
async fn references_to_items_the_import_creates_are_counted_before_anything_is_written(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let mut article = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("article");
    let reference = |field: &str| {
        corlith_entity::FieldDefinition::new(name(field), field, name("entity_reference"))
            .settings(json!({ "target_type": "content", "on_delete": "set_null" }))
    };
    article.fields.push(reference("page"));
    article
        .fields
        .push(reference("pages").cardinality(corlith_entity::Cardinality::Unlimited));
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), article)
        .await
        .expect("fields");
    let page =
        |key: &str| format!("---\ntype: page\nkey: {key}\ntitle: {key}\npublished: false\n---\n");
    let files = |values: &str| {
        json!({
            "corlith-content.yml": "format: 1\ncontent:\n- article\n- page\n",
            "content/page/first.md": page("first"),
            "content/page/second.md": page("second"),
            "content/article/zeta.md": format!(
                "---\ntype: article\nkey: zeta\ntitle: Zeta\npublished: false\nvalues:\n{values}---\nText\n"
            ),
        })
    };
    let many = "  - key:page/first\n".repeat(corlith_kernel::items::MAX_FIELD_VALUES + 1);
    let before = revision_ids(ctx).await;
    for (values, field) in [
        (
            "  page:\n  - key:page/first\n  - key:page/second\n".to_owned(),
            "fields.page",
        ),
        ("  pages: key:page/first\n".to_owned(), "fields.pages"),
        (format!("  pages:\n{many}"), "fields.pages"),
    ] {
        for flags in [
            tools::Flags {
                confirmed: false,
                dry_run: true,
            },
            CONFIRMED,
        ] {
            let refused = tools::run(
                ctx,
                &operator(),
                "content.import",
                json!({ "files": files(&values) }),
                flags,
            )
            .await;
            let Err(Error::Validation(errors)) = refused else {
                panic!("{field}: refused: {refused:?}");
            };
            assert!(
                errors
                    .iter()
                    .any(|(at, _)| at == format!("files.content/article/zeta.md: {field}")),
                "{errors:?}"
            );
            assert_eq!(revision_ids(ctx).await, before, "nothing written");
        }
    }
    let made = run(
        ctx,
        "content.import",
        json!({ "files": files("  page: key:page/first\n  pages:\n  - key:page/first\n  - key:page/second\n") }),
    )
    .await;
    assert_eq!(made["created"], 3, "{made}");
}

/// Forty-seventh review AN5: a value taken out of a file stays on the site — the import changes
/// only what a file gives — and the dry run and the run both say so, naming the field, while they
/// call the item unchanged. The other direction: a field marked `kept`, one given empty, one the
/// item holds nothing in and a file that gives everything name nothing left.
#[corlith_db::test]
async fn a_value_its_file_does_not_give_is_left_and_named(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let made = run(
        ctx,
        "content.create",
        json!({ "type": "article", "title": "A", "key": "a", "values": { "body": "Text", "rating": 4 } }),
    )
    .await;
    let id = Uuid::try_parse(made["id"].as_str().expect("an id")).expect("a uuid");
    let path = "content/article/a.md";
    let files = |front: &str, body: &str| {
        json!({
            "corlith-content.yml": "format: 1\ncontent:\n- article\n",
            path: format!("---\ntype: article\nkey: a\ntitle: A\npublished: false\n{front}---\n{body}"),
        })
    };
    for (front, body, left) in [
        ("", "Text\n", json!(["fields.rating"])),
        ("", "", json!(["fields.body", "fields.rating"])),
        ("kept: [rating]\n", "Text\n", json!([])),
        ("values:\n  rating: null\n", "Text\n", json!([])),
        ("values:\n  rating: 4\n", "Text\n", json!([])),
    ] {
        let ran = dry_import(ctx, files(front, body))
            .await
            .expect("a dry run");
        assert_eq!(file_at(&ran, path)["left"], left, "{front}{body}");
    }
    let before = revision_ids(ctx).await;
    let ran = tools::run(
        ctx,
        &operator(),
        "content.import",
        json!({ "files": files("", "Text\n") }),
        CONFIRMED,
    )
    .await
    .expect("imported");
    assert_eq!(ran.output["unchanged"], 1);
    assert!(
        ran.text
            .join("\n")
            .contains("unchanged; left as it is, not in the file: fields.rating"),
        "{:?}",
        ran.text
    );
    assert_eq!(revision_ids(ctx).await, before);
    let stored = ctx.entities.get_raw(id).await.expect("stored");
    assert_eq!(stored.fields["rating"], json!(4), "the value stays");
}

/// Forty-seventh review AN13: an import given the digest its dry run printed does exactly that or
/// nothing: a file changed since — even one whose changes are listed alike — or an item changed
/// since refuses it before anything is written or recorded. The other direction: nothing changed,
/// it runs, and its `started` record names the digest.
#[corlith_db::test]
async fn an_import_can_be_held_to_its_dry_run(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    run(
        ctx,
        "content.create",
        json!({ "type": "page", "title": "P", "key": "p" }),
    )
    .await;
    let files = |title: &str| {
        json!({
            "corlith-content.yml": "format: 1\ncontent:\n- page\n",
            "content/page/p.md": format!("---\ntype: page\nkey: p\ntitle: {title}\npublished: false\n---\n"),
        })
    };
    let import = |files: Value, expect: String| async move {
        tools::run(
            ctx,
            &operator(),
            "content.import",
            json!({ "files": files, "expect": expect }),
            CONFIRMED,
        )
        .await
    };
    let digest = |ran: Value| ran["digest"].as_str().expect("a digest").to_owned();
    let expect = digest(dry_import(ctx, files("Q")).await.expect("a dry run"));
    let before = revision_ids(ctx).await;
    let other = import(files("Something else"), expect.clone()).await;
    assert!(matches!(other, Err(Error::Conflict(_))), "{other:?}");
    assert_eq!(revision_ids(ctx).await, before);
    run(
        ctx,
        "content.update",
        json!({ "type": "page", "id": "key:p", "title": "Meanwhile" }),
    )
    .await;
    let moved = import(files("Q"), expect).await;
    assert!(matches!(moved, Err(Error::Conflict(_))), "{moved:?}");
    assert!(audit(ctx, "content.import").await.is_empty());
    let expect = digest(dry_import(ctx, files("Q")).await.expect("a dry run"));
    import(files("Q"), expect.clone()).await.expect("imported");
    let runs = audit(ctx, "content.import").await;
    assert_eq!(runs[1].summary["plan"], json!(expect));
}

/// A site for prunes: articles name an item in `parent` (deleted with it) and in `about` (losing
/// the reference); pages `a` and `b`, both without a file, and `kept`, with one.
async fn prunable(ctx: &AppContext) -> (Uuid, Uuid, Value) {
    let mut article = ctx
        .subtypes
        .get(&name("content"), &name("article"))
        .await
        .expect("article");
    for (field, on_delete) in [("parent", "cascade"), ("about", "set_null")] {
        article.fields.push(
            corlith_entity::FieldDefinition::new(name(field), field, name("entity_reference"))
                .settings(json!({ "target_type": "content", "on_delete": on_delete })),
        );
    }
    ctx.entity_access
        .update_subtype(&Actor::testing_operator(), article)
        .await
        .expect("fields");
    let mut ids = Vec::new();
    for key in ["a", "b", "kept"] {
        let made = run(
            ctx,
            "content.create",
            json!({ "type": "page", "title": key, "key": key }),
        )
        .await;
        ids.push(Uuid::try_parse(made["id"].as_str().expect("an id")).expect("a uuid"));
    }
    let files = json!({
        "corlith-content.yml": "format: 1\ncontent:\n- page\nmenu:\n- main\n",
        "content/page/kept.md": "---\ntype: page\nkey: kept\ntitle: kept\npublished: false\n---\n",
        "menu/main.yml": "menu: main\nlinks: []\n",
    });
    (ids[0], ids[1], files)
}

/// An unkeyed article with `values`.
async fn article(ctx: &AppContext, title: &str, values: Value) -> Uuid {
    let mut values = values;
    values["body"] = json!("b");
    let made = run(
        ctx,
        "content.create",
        json!({ "type": "article", "title": title, "values": values }),
    )
    .await;
    Uuid::try_parse(made["id"].as_str().expect("an id")).expect("a uuid")
}

async fn there(ctx: &AppContext, id: Uuid) -> bool {
    ctx.entities.get_raw(id).await.is_ok()
}

/// Forty-seventh review AN4: the dry run names the items that stay and lose a reference to a
/// deleted one, and the digest covers them and the links as they are stored: one of them changed,
/// or a link pointed elsewhere under its key, refuses the prune with nothing deleted. The other
/// direction: nothing changed, the prune runs — over items that refer to one another and share
/// what goes with them, which its own deletions change on the way.
#[corlith_db::test]
async fn a_prune_lists_what_loses_a_reference_and_is_held_to_it(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let (a, b, files) = prunable(ctx).await;
    let stays = article(ctx, "Stays", json!({ "about": a })).await;
    // Deleted with `b`, and losing its reference to `a` first.
    let child = article(ctx, "Child", json!({ "parent": b, "about": a })).await;
    let menu = |path: &str| {
        vec![MenuLink {
            id: "old".to_owned(),
            title: "Old".to_owned(),
            target: LinkTarget::Path {
                path: path.to_owned(),
            },
            position: 0,
            enabled: true,
            children: Vec::new(),
        }]
    };
    let save_menu = |path: &'static str| async move {
        corlith_kernel::paths::save_menu(
            ctx,
            &Actor::testing_operator(),
            "main",
            "Main",
            menu(path),
        )
        .await
        .expect("a menu");
    };
    save_menu("/old").await;
    let prune = |digest: String| {
        let files = files.clone();
        async move {
            tools::run(
                ctx,
                &operator(),
                "content.prune",
                json!({ "files": files, "expect": digest }),
                CONFIRMED,
            )
            .await
        }
    };
    let digest = |ran: &tools::Ran| ran.output["digest"].as_str().expect("a digest").to_owned();
    let dry = dry_prune(ctx, &files).await;
    assert_eq!(
        dry.output["rewritten"],
        json!([format!("page/a → content/article {stays}: Stays")]),
        "what the run deletes itself is not listed as staying"
    );
    assert!(
        dry.text
            .iter()
            .any(|line| line.starts_with("Would remove a reference")),
        "{:?}",
        dry.text
    );
    assert_eq!(dry.output["count"], 4, "a, b, the child, the link");

    // The item that would lose its reference changes.
    run(
        ctx,
        "content.update",
        json!({ "type": "article", "id": stays, "title": "Stays, changed" }),
    )
    .await;
    let refused = prune(digest(&dry)).await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    // The link points elsewhere, under the same key.
    let dry = dry_prune(ctx, &files).await;
    save_menu("/new").await;
    let refused = prune(digest(&dry)).await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    assert!(there(ctx, a).await && there(ctx, b).await);

    let dry = dry_prune(ctx, &files).await;
    prune(digest(&dry)).await.expect("pruned");
    for gone in [a, b, child] {
        assert!(!there(ctx, gone).await);
    }
    let kept = ctx.entities.get_raw(stays).await.expect("it stays");
    assert!(!kept.fields.contains_key("about"), "without the reference");
    assert!(
        ctx.paths
            .menu("main")
            .await
            .expect("a menu")
            .links
            .is_empty()
    );
}

/// Forty-seventh review AN4 (exploit): each deletion of a prune planned its own set again and
/// deleted that, whatever the dry run had listed; an item that came to go with one — a new
/// reference that cascades —, an item listed with it that was changed, and one that came to
/// refer to it, while the deletions before it were made, were deleted or rewritten unseen. Each
/// deletion is held to its part of the listed set inside its own transaction: the run stops, and
/// what was not listed is there.
#[corlith_db::test]
async fn a_deletion_of_a_prune_touches_nothing_its_dry_run_did_not_list(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let (a, b, files) = prunable(ctx).await;
    let child = article(ctx, "Child", json!({ "parent": b })).await;
    for meanwhile in ["a new child", "a changed child", "a new reference"] {
        let first = if there(ctx, a).await {
            a
        } else {
            let made = run(
                ctx,
                "content.create",
                json!({ "type": "page", "title": "a", "key": format!("a{}", Uuid::now_v7().simple()) }),
            )
            .await;
            Uuid::try_parse(made["id"].as_str().expect("an id")).expect("a uuid")
        };
        let dry = dry_prune(ctx, &files).await;
        let added = std::sync::Arc::new(std::sync::Mutex::new(None));
        let (weak, seen) = (ctx.downgrade(), std::sync::Arc::clone(&added));
        // Once the first item is deleted, before the second one's turn.
        ctx.hooks.register(
            corlith_entity::EntityHook::Deleted.name(),
            "meanwhile",
            0,
            corlith_core::handler_fn(move |payload: Value| {
                let (weak, seen) = (weak.clone(), std::sync::Arc::clone(&seen));
                async move {
                    if payload["id"] != json!(first) {
                        return Ok(payload);
                    }
                    let ctx = weak.upgrade().expect("the application lives");
                    let id = match meanwhile {
                        "a changed child" => {
                            let stored = ctx.entities.get_raw(child).await?;
                            let mut data = stored.data();
                            data.title = "Child, changed".to_owned();
                            ctx.entities
                                .update(
                                    child,
                                    stored.revision_id,
                                    data,
                                    corlith_entity::RevisionMeta::default(),
                                )
                                .await?
                                .id
                        }
                        other => {
                            let field = if other == "a new child" {
                                "parent"
                            } else {
                                "about"
                            };
                            let mut data = corlith_entity::EntityData::new(other);
                            data.fields.insert("body".to_owned(), json!("b"));
                            data.fields.insert(field.to_owned(), json!(b));
                            ctx.entities
                                .create(
                                    corlith_entity::NewEntity::new(
                                        name("content"),
                                        name("article"),
                                        data,
                                    ),
                                    corlith_entity::RevisionMeta::default(),
                                )
                                .await?
                                .id
                        }
                    };
                    *seen.lock().expect("not poisoned") = Some(id);
                    Ok(payload)
                }
            }),
        );
        let ran = tools::run(
            ctx,
            &operator(),
            "content.prune",
            json!({ "files": files, "expect": dry.output["digest"] }),
            CONFIRMED,
        )
        .await;
        ctx.hooks.remove_provider("meanwhile");
        let added = added
            .lock()
            .expect("not poisoned")
            .expect("something happened meanwhile");
        assert!(
            matches!(ran, Err(Error::Conflict(_))),
            "{meanwhile}: {ran:?}"
        );
        assert!(
            !there(ctx, first).await,
            "{meanwhile}: the first was listed"
        );
        for kept in [b, child, added] {
            assert!(there(ctx, kept).await, "{meanwhile}: {kept}");
        }
        if added != child {
            ctx.entities.delete(added).await.expect("cleared");
        }
    }
    let dry = dry_prune(ctx, &files).await;
    run(
        ctx,
        "content.prune",
        json!({ "files": files, "expect": dry.output["digest"] }),
    )
    .await;
    assert!(!there(ctx, b).await && !there(ctx, child).await);
}

/// A file's `created` is given to an item the import creates, recorded on its first revision;
/// an item the site has keeps its own and is named; a date in the future is refused before
/// anything is written; and export writes the date back.
#[corlith_db::test]
async fn creation_dates_travel_with_new_items_only(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    let file = |title: &str, created: &str| {
        json!({
            "files": {
                "corlith-content.yml": "format: 1\ncontent: [article]\nterm: []\nmenu: []\n",
                "content/article/old.md": format!(
                    "---\ntype: article\nkey: old\ntitle: {title}\npublished: true\ncreated: {created}\n---\n"
                ),
            }
        })
    };
    let future = tools::run(
        ctx,
        &operator(),
        "content.import",
        file("Old news", "2999-01-01T00:00:00Z"),
        CONFIRMED,
    )
    .await
    .expect_err("a date to come");
    assert!(future.to_string().contains("created"), "{future}");

    let ran = run(
        ctx,
        "content.import",
        file("Old news", "2001-02-03T04:05:06Z"),
    )
    .await;
    assert!(
        ran["files"][0]["changes"]
            .as_array()
            .expect("changes")
            .contains(&json!("created")),
        "{ran}"
    );
    let shown = run(
        ctx,
        "content.show",
        json!({ "type": "article", "id": "key:old" }),
    )
    .await;
    let id: Uuid = serde_json::from_value(shown["id"].clone()).expect("id");
    let stored = ctx.entities.get_raw(id).await.expect("stored");
    assert_eq!(stored.created_at.to_rfc3339(), "2001-02-03T04:05:06+00:00");
    let revisions = run(
        ctx,
        "content.revisions",
        json!({ "type": "article", "id": "key:old" }),
    )
    .await;
    assert!(
        revisions.to_string().contains("2001-02-03T04:05:06Z"),
        "{revisions}"
    );

    let again = run(
        ctx,
        "content.import",
        file("Older news", "1999-01-01T00:00:00Z"),
    )
    .await;
    assert!(
        again["files"][0]["left"]
            .as_array()
            .expect("left")
            .contains(&json!("created")),
        "{again}"
    );
    let stored = ctx.entities.get_raw(id).await.expect("stored");
    assert_eq!(stored.created_at.to_rfc3339(), "2001-02-03T04:05:06+00:00");
    let exported = run(ctx, "content.export", json!({})).await;
    assert!(
        exported["files"]["content/article/old.md"]
            .as_str()
            .expect("the file")
            .contains("created: 2001-02-03T04:05:06.000000Z"),
        "{exported}"
    );
}

/// A site that also reads French, with a type `story` (each language its own `summary`, one `code`
/// for all) and a type `report` that is reviewed: `submit` by anybody who may, `approve` only by
/// somebody else than the author, `direct` straight to the published stage and `archive` from it.
async fn languages_and_stages(ctx: &AppContext) {
    let mut settings = corlith_kernel::language::LanguageSettings::default();
    settings.languages.push(corlith_kernel::language::Language {
        code: "fr".into(),
        name: "Français".into(),
        direction: corlith_kernel::language::Direction::Ltr,
        enabled: true,
        prefix: None,
        domain: None,
    });
    corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
    let text = |field: &str| {
        corlith_entity::FieldDefinition::new(name(field), field.to_uppercase(), name("text"))
    };
    for (subtype, label) in [("story", "Story"), ("report", "Report")] {
        ctx.entity_access
            .create_subtype(
                &Actor::testing_operator(),
                corlith_entity::Subtype::new(name("content"), name(subtype), label)
                    .with_field(text("summary").per_language(true))
                    .with_field(text("code")),
            )
            .await
            .expect("a type");
    }
    save_stages(ctx, false, true).await;
}

/// The review stages of reports ([`languages_and_stages`]), `direct` made only by somebody else than
/// the author when `by_another`; `create`d or changed.
async fn save_stages(ctx: &AppContext, by_another: bool, create: bool) {
    corlith_kernel::stages::config::save(
        ctx,
        &Actor::testing_operator(),
        serde_json::from_value(json!({
            "name": "editorial",
            "label": "Editorial",
            "stages": [
                { "name": "draft", "label": "Draft" },
                { "name": "review", "label": "Review" },
                { "name": "approved", "label": "Approved" },
                { "name": "published", "label": "Published", "live": true },
                { "name": "archived", "label": "Archived" }
            ],
            "start": "draft",
            "moves": [
                { "name": "submit", "label": "Submit", "from": ["draft"], "to": "review" },
                { "name": "approve", "label": "Approve", "from": ["review"], "to": "approved", "not_by_author": true },
                { "name": "direct", "label": "Publish", "from": ["review"], "to": "published", "not_by_author": by_another },
                { "name": "archive", "label": "Archive", "from": ["published"], "to": "archived" }
            ],
            "subtypes": ["report"]
        }))
        .expect("a stage set"),
        create,
    )
    .await
    .expect("saved");
}

/// `files` with the manifest of the types the tests of translations use.
fn with_manifest(files: &[(&str, &str)]) -> Value {
    let mut out = json!({
        "corlith-content.yml": "format: 1\ncontent:\n- report\n- story\nterm: []\nmenu: []\n",
    });
    for (path, text) in files {
        out[*path] = json!(text);
    }
    out
}

const STORY: &str = "---\ntype: story\nkey: hello\ntitle: Hello\npublished: true\naddress: /greetings/hello\nvalues:\n  code: A1\n  summary: Words\ntranslations:\n  fr:\n    title: Bonjour\n    published: true\n    address: /salutations/bonjour\n    values:\n      summary: Mots\n---\n";
const REPORT: &str = "---\ntype: report\nkey: figures\ntitle: Figures\npublished: false\nstage: review\nvalues:\n  code: R1\n  summary: Sums\ntranslations:\n  fr:\n    title: Chiffres\n    published: true\n    stage: published\n    values:\n      summary: Sommes\n---\n";

async fn keyed(ctx: &AppContext, subtype: &str, key: &str) -> Option<corlith_entity::Entity> {
    let found = run(ctx, "content.list", json!({ "type": subtype })).await;
    let id = found["items"]
        .as_array()?
        .iter()
        .find(|item| item["key"] == key)?["id"]
        .as_str()?
        .to_owned();
    let id = Uuid::try_parse(&id).expect("a uuid");
    Some(ctx.entities.get_raw(id).await.expect("stored"))
}

async fn translations(
    ctx: &AppContext,
    item: &corlith_entity::Entity,
) -> Vec<corlith_entity::Entity> {
    corlith_kernel::language::translation::translations_of(ctx, item)
        .await
        .expect("translations")
}

fn refusal(result: Result<Value>) -> String {
    match result.expect_err("refused") {
        Error::Validation(errors) => serde_json::to_string(&errors).expect("errors"),
        other => other.to_string(),
    }
}

/// Translations, typed addresses and review stages travel: the dry run names each and writes
/// nothing, the import makes them, an export says the same and importing that changes nothing.
/// The review stage is reached by the moves of the stage set, each recorded as one.
#[corlith_db::test]
async fn translations_addresses_and_stages_travel(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    languages_and_stages(ctx).await;
    let files = with_manifest(&[
        ("content/story/hello.md", STORY),
        ("content/report/figures.md", REPORT),
    ]);
    let before = revision_ids(ctx).await;
    let dry = dry_import(ctx, files.clone()).await.expect("a dry run");
    let told = changes_at(&dry, "content/story/hello.md").to_string();
    for change in [
        "address (/greetings/hello)",
        "translations.fr (new)",
        "translations.fr.fields.summary",
        "translations.fr.address (/salutations/bonjour)",
        "translations.fr.published",
    ] {
        assert!(told.contains(change), "{change} in {told}");
    }
    let told = changes_at(&dry, "content/report/figures.md").to_string();
    for change in [
        "stage (draft → review by submit)",
        "translations.fr.stage (draft → published by submit, direct)",
    ] {
        assert!(told.contains(change), "{change} in {told}");
    }
    assert_eq!(revision_ids(ctx).await, before, "a dry run writes nothing");
    let alias = ctx.paths.store().alias_at("und", "/greetings/hello").await;
    assert!(alias.expect("read").is_none(), "nor an address");

    run(ctx, "content.import", json!({ "files": files })).await;
    let story = keyed(ctx, "story", "hello").await.expect("made");
    let made = translations(ctx, &story).await;
    assert_eq!(made.len(), 1);
    let french = &made[0];
    assert_eq!(
        (
            french.title.as_str(),
            french.status,
            french.language.as_str()
        ),
        ("Bonjour", true, "fr")
    );
    assert_eq!(french.fields["summary"], "Mots");
    let address = async |slot: &str| {
        ctx.paths
            .store()
            .alias_of("content", story.id, slot)
            .await
            .expect("read")
            .map(|alias| (alias.path, alias.manual))
    };
    assert_eq!(
        address("und").await,
        Some(("/greetings/hello".to_owned(), true))
    );
    assert_eq!(
        address("fr").await,
        Some(("/salutations/bonjour".to_owned(), true))
    );
    let report = keyed(ctx, "report", "figures").await.expect("made");
    assert_eq!(
        (report.status, report.stage.as_deref()),
        (false, Some("review"))
    );
    let french = translations(ctx, &report).await;
    assert_eq!(
        (french[0].status, french[0].stage.as_deref()),
        (true, Some("published"))
    );
    assert_eq!(audit(ctx, "content.stage.move").await.len(), 3);
    assert_eq!(audit(ctx, "paths.alias.update").await.len(), 2);

    // Out again, and in again: nothing is left to do.
    let exported = run(ctx, "content.export", json!({})).await["files"].clone();
    for (path, holds) in [
        ("content/story/hello.md", "address: /salutations/bonjour"),
        ("content/story/hello.md", "address: /greetings/hello"),
        ("content/report/figures.md", "stage: review"),
        ("content/report/figures.md", "stage: published"),
    ] {
        let text = exported[path].as_str().expect("a file");
        assert!(text.contains(holds), "{holds} in {text}");
    }
    let before = revision_ids(ctx).await;
    for files in [exported.clone(), files] {
        let again = run(ctx, "content.import", json!({ "files": files })).await;
        assert_eq!(
            (again["created"].clone(), again["updated"].clone()),
            (json!(0), json!(0)),
            "{again}"
        );
    }
    assert_eq!(revision_ids(ctx).await, before, "no revision");

    // Onto another site, and out of it: the same files.
    let database = fresh_database().await;
    let other = site(database.db()).await;
    languages_and_stages(other.context()).await;
    run(
        other.context(),
        "content.import",
        json!({ "files": exported }),
    )
    .await;
    assert_eq!(
        run(other.context(), "content.export", json!({})).await["files"],
        exported
    );
    drop(other);
    database.drop_database().await.expect("dropped");
}

/// Files share an address as the store lets items share one, and the dry run says the same as the
/// import: an item with its own translation, and translations into two languages. What the store
/// refuses is in `what_an_import_may_not_give_refuses_it_whole`.
#[corlith_db::test]
async fn an_address_is_shared_where_the_store_allows_it(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    languages_and_stages(ctx).await;
    let mut settings = ctx.languages.settings().await.expect("languages");
    let mut german = settings.languages.last().expect("French").clone();
    german.code = "de".into();
    german.name = "Deutsch".into();
    settings.languages.push(german);
    corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("saved");
    let story = |key: &str, language: &str, translated: &str| {
        STORY
            .replace("key: hello", &format!("key: {key}"))
            .replace("/greetings/hello", &format!("/{key}"))
            .replace("  fr:\n", &format!("  {language}:\n"))
            .replace("/salutations/bonjour", translated)
    };
    let files = with_manifest(&[
        ("content/story/one.md", &story("one", "fr", "/one")),
        ("content/story/two.md", &story("two", "fr", "/shared")),
        ("content/story/three.md", &story("three", "de", "/shared")),
    ]);
    dry_import(ctx, files.clone()).await.expect("a dry run");
    let made = run(ctx, "content.import", json!({ "files": files })).await;
    assert_eq!(made["created"], 3, "{made}");
    for (slot, path, key) in [
        ("und", "/one", "one"),
        ("fr", "/one", "one"),
        ("fr", "/shared", "two"),
        ("de", "/shared", "three"),
    ] {
        let alias = ctx.paths.store().alias_at(slot, path).await.expect("read");
        let item = keyed(ctx, "story", key).await.expect("made");
        assert_eq!(
            alias.map(|alias| alias.entity_id),
            Some(item.id),
            "{slot} {path}"
        );
    }
}

/// A file written before translations, addresses and stages were carried still imports, and takes
/// none of them away: each it does not give is named as left. A change of one is named by itself.
#[corlith_db::test]
async fn an_older_file_imports_and_leaves_what_it_does_not_say(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    languages_and_stages(ctx).await;
    let story = |text: &str| with_manifest(&[("content/story/hello.md", text)]);
    run(ctx, "content.import", json!({ "files": story(STORY) })).await;
    let old = "---\ntype: story\nkey: hello\ntitle: Hello again\npublished: true\nvalues:\n  code: A1\n  summary: Words\n---\n";
    let dry = dry_import(ctx, story(old)).await.expect("a dry run");
    let file = file_at(&dry, "content/story/hello.md");
    assert_eq!(file["changes"], json!(["title"]), "{file}");
    assert_eq!(
        file["left"],
        json!(["address", "translations.fr"]),
        "{file}"
    );
    run(ctx, "content.import", json!({ "files": story(old) })).await;
    let stored = keyed(ctx, "story", "hello").await.expect("there");
    assert_eq!(stored.title, "Hello again");
    assert_eq!(translations(ctx, &stored).await.len(), 1);

    // A translation alone, and an address: the old one redirects.
    let changed = STORY
        .replace("title: Hello\n", "title: Hello again\n")
        .replace("summary: Mots", "summary: Paroles")
        .replace("/greetings/hello", "/greetings/again");
    let dry = dry_import(ctx, story(&changed)).await.expect("a dry run");
    assert_eq!(
        changes_at(&dry, "content/story/hello.md"),
        json!([
            "address (/greetings/hello → /greetings/again)",
            "translations.fr.fields.summary"
        ])
    );
    run(ctx, "content.import", json!({ "files": story(&changed) })).await;
    let french = translations(ctx, &stored).await;
    assert_eq!(french[0].fields["summary"], "Paroles");
}

/// Exploit: what a file asks for besides its values and the importer may not give refuses the
/// import, in the dry run too, and nothing of it is written: an address another item has or two
/// files claim, a language the site has not, a value every language shares, an unknown stage, a
/// stage only somebody else's approval leads to, one behind a published stage, a published stage
/// for a file that is not published, and a stage of a type without any.
#[corlith_db::test]
async fn what_an_import_may_not_give_refuses_it_whole(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    languages_and_stages(ctx).await;
    run(
        ctx,
        "content.import",
        json!({ "files": with_manifest(&[("content/story/hello.md", STORY)]) }),
    )
    .await;
    let story = "content/story/other.md";
    let report = "content/report/figures.md";
    let other = STORY.replace("key: hello", "key: other");
    let free = other
        .replace("/greetings/hello", "/greetings/other")
        .replace("/salutations/bonjour", "/salutations/autre");
    let plain =
        "---\ntype: report\nkey: figures\ntitle: Figures\npublished: false\nstage: review\n---\n";
    let staged = |stage: &str| plain.replace("stage: review", &format!("stage: {stage}"));
    // What is asked for, the files that do, and what the refusal says.
    type Case<'a> = (&'a str, Vec<(&'a str, String)>, &'a str);
    let cases: Vec<Case<'_>> = vec![
        (
            "a taken address",
            vec![(story, other.clone())],
            "/greetings/hello",
        ),
        (
            "an address claimed twice",
            vec![
                (story, free.clone()),
                (
                    "content/story/third.md",
                    free.replace("key: other", "key: third"),
                ),
            ],
            "is the address",
        ),
        (
            "an address of another item's translation",
            vec![
                (story, free.clone()),
                (
                    "content/story/third.md",
                    free.replace("key: other", "key: third")
                        .replace("/greetings/other", "/salutations/autre")
                        .replace("    address: /salutations/autre\n", ""),
                ),
            ],
            "is the address",
        ),
        (
            "an address claimed twice in one language",
            vec![
                (story, free.clone()),
                (
                    "content/story/third.md",
                    free.replace("key: other", "key: third")
                        .replace("/greetings/other", "/greetings/third"),
                ),
            ],
            "is the address",
        ),
        (
            "no language of the site",
            vec![(story, free.replace("  fr:\n", "  de:\n"))],
            "translations.de.language",
        ),
        (
            "a shared value",
            vec![(story, free.replace("      summary: Mots", "      code: B2"))],
            "translations.fr.fields.code",
        ),
        (
            "an unknown stage",
            vec![(report, staged("nowhere"))],
            "is no stage of",
        ),
        (
            "somebody else's approval",
            vec![(report, staged("approved"))],
            "no moves you may make",
        ),
        (
            "behind a published stage",
            vec![(report, staged("archived"))],
            "no moves you may make",
        ),
        (
            "published, and not",
            vec![(report, staged("published"))],
            "is a published stage",
        ),
        (
            "published without its stage",
            vec![(
                report,
                plain
                    .replace("stage: review\n", "")
                    .replace("published: false", "published: true"),
            )],
            "with a move",
        ),
        (
            "a type without stages",
            vec![(
                story,
                free.replace("key: other\n", "key: other\nstage: review\n"),
            )],
            "no review stages",
        ),
    ];
    let before = revision_ids(ctx).await;
    for (what, files, says) in cases {
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, text)| (*path, text.as_str()))
            .collect();
        let files = with_manifest(&files);
        let dry = refusal(dry_import(ctx, files.clone()).await);
        assert!(dry.contains(says), "{what}: {dry}");
        let ran = tools::run(
            ctx,
            &operator(),
            "content.import",
            json!({ "files": files }),
            CONFIRMED,
        )
        .await
        .map(|ran| ran.output);
        let ran = refusal(ran);
        assert!(ran.contains(says), "{what}: {ran}");
        assert_eq!(
            revision_ids(ctx).await,
            before,
            "{what}: nothing is written"
        );
    }
    // The same files without what is refused do import.
    let files = with_manifest(&[(story, &free), (report, plain)]);
    let made = run(ctx, "content.import", json!({ "files": files })).await;
    assert_eq!(made["created"], 2, "{made}");
}

/// The address of the story with key `key` in `slot`, and whether somebody typed it.
async fn address_of(ctx: &AppContext, key: &str, slot: &str) -> Option<(String, bool)> {
    let item = keyed(ctx, "story", key).await.expect("made");
    let alias = ctx.paths.store().alias_of("content", item.id, slot).await;
    alias.expect("read").map(|alias| (alias.path, alias.manual))
}

/// The import of `files`, held to what its dry run lists.
async fn import_as_listed(ctx: &AppContext, files: Value) -> Result<Value> {
    let dry = dry_import(ctx, files.clone()).await?;
    let input = json!({ "files": files, "expect": dry["digest"] });
    tools::run(ctx, &operator(), "content.import", input, CONFIRMED)
        .await
        .map(|ran| ran.output)
}

/// Exploit (eighty-first review BV5): an item of the import got from its type's pattern the address
/// a later file gives, so an import whose dry run agreed stopped half way. What a pattern makes
/// keeps off every address the files give to other items, whatever the order: for a new item, a
/// retitled one and a translation. An item given what its own title makes gets just that.
#[corlith_db::test]
async fn an_import_keeps_the_addresses_its_files_give_for_their_items(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    languages_and_stages(ctx).await;
    let pattern = ("content", "story", "/story/{title}");
    corlith_kernel::paths::save_pattern(
        ctx,
        &Actor::testing_operator(),
        pattern.0,
        pattern.1,
        pattern.2,
        "",
        "",
    )
    .await
    .expect("a pattern");
    // A story and its French translation, each a title and the address its file gives, if any.
    type Said<'a> = (&'a str, Option<&'a str>);
    let story = |key: &str, (title, address): Said<'_>, french: Option<Said<'_>>| {
        let typed = |indent: &str, address: Option<&str>| {
            address.map_or(String::new(), |path| format!("{indent}address: {path}\n"))
        };
        let french = french.map_or(String::new(), |(title, address)| {
            format!(
                "translations:\n  fr:\n    title: {title}\n    published: true\n{}",
                typed("    ", address)
            )
        });
        let text = format!(
            "---\ntype: story\nkey: {key}\ntitle: {title}\npublished: true\n{}{french}---\n",
            typed("", address)
        );
        (format!("content/story/{key}.md"), text)
    };
    let files = |stories: &[(String, String)]| {
        let stories: Vec<(&str, &str)> = stories
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        with_manifest(&stories)
    };
    let made = |path: &str| Some((path.to_owned(), false));
    let given = |path: &str| Some((path.to_owned(), true));

    let first = files(&[
        story("aa", ("Omega", None), None),
        story("mm", ("Middle", Some("/story/omega")), None),
        story("zz", ("Plain", None), None),
    ]);
    let ran = import_as_listed(ctx, first.clone()).await.expect("whole");
    assert_eq!(ran["created"], 3, "{ran}");
    assert_eq!(address_of(ctx, "aa", "und").await, made("/story/omega-2"));
    assert_eq!(address_of(ctx, "mm", "und").await, given("/story/omega"));
    assert_eq!(address_of(ctx, "zz", "und").await, made("/story/plain"));
    let again = import_as_listed(ctx, first).await.expect("again");
    assert_eq!(again["unchanged"], 3, "{again}");

    // Retitled, and by translations: into the same language, and against an item's own address.
    let second = files(&[
        story("aa", ("Sigma", None), Some(("Tau", None))),
        story("bb", ("Plenty", None), Some(("Upsilon", None))),
        story("nn", ("Own", Some("/story/own")), Some(("Own", None))),
        story(
            "pp",
            ("Phi", Some("/story/sigma")),
            Some(("Rho", Some("/story/tau"))),
        ),
        story("zz", ("Plain", Some("/story/upsilon")), None),
    ]);
    let ran = import_as_listed(ctx, second).await.expect("whole");
    assert_eq!(
        (&ran["created"], &ran["updated"]),
        (&json!(3), &json!(2)),
        "{ran}"
    );
    for (key, slot, address) in [
        ("aa", "und", made("/story/sigma-2")),
        ("aa", "fr", made("/story/tau-2")),
        ("bb", "fr", made("/story/upsilon-2")),
        ("nn", "und", given("/story/own")),
        ("nn", "fr", made("/story/own")),
        ("pp", "und", given("/story/sigma")),
        ("pp", "fr", given("/story/tau")),
        ("zz", "und", given("/story/upsilon")),
    ] {
        assert_eq!(address_of(ctx, key, slot).await, address, "{key} {slot}");
    }
    let numbered = ctx.paths.store().redirect_at("und", "/story/own-2").await;
    assert!(
        numbered.expect("read").is_none(),
        "its own address is no other's"
    );
    // The import over, an address nobody took is free for whoever comes.
    let next = run(
        ctx,
        "content.create",
        json!({ "type": "story", "title": "Middle", "key": "later" }),
    )
    .await;
    run(
        ctx,
        "content.publish",
        json!({ "type": "story", "id": next["id"] }),
    )
    .await;
    assert_eq!(
        address_of(ctx, "later", "und").await,
        made("/story/middle-2")
    );
}

/// An import that a save stops names the file it stopped at, as its plan does (eighty-first review
/// BV5): the item's own save, and that of its translation.
#[corlith_db::test]
async fn a_save_that_stops_an_import_names_its_file(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    languages_and_stages(ctx).await;
    // Only a save asks the handlers that may change what it writes.
    ctx.hooks.register(
        "entity.content.story.before_save",
        "test",
        corlith_core::HookBus::DEFAULT_PRIORITY,
        corlith_core::handler_fn(|payload: Value| async move {
            match payload["title"].as_str() {
                Some("Refused") => Err(Error::invalid("title", "not this one")),
                Some("Stale") => Err(Error::conflict("not now")),
                _ => Ok(payload),
            }
        }),
    );
    let files = |key: &str, title: &str, french: &str| {
        let text = STORY
            .replace("key: hello", &format!("key: {key}"))
            .replace("title: Hello", &format!("title: {title}"))
            .replace("title: Bonjour", &format!("title: {french}"))
            .replace("/greetings/hello", &format!("/greetings/{key}"))
            .replace("/salutations/bonjour", &format!("/salutations/{key}"));
        with_manifest(&[(&format!("content/story/{key}.md"), &text)])
    };
    for (key, title, french, says) in [
        ("one", "Refused", "Oui", "files.content/story/one.md: title"),
        (
            "two",
            "Yes",
            "Refused",
            "files.content/story/two.md: translations.fr.title",
        ),
        (
            "three",
            "Stale",
            "Oui",
            "conflict: content/story/three.md: ",
        ),
    ] {
        let refused = refusal(import_as_listed(ctx, files(key, title, french)).await);
        assert!(refused.contains(says), "{key}: {refused}");
    }
}

/// A translation the item has in a language that the site has no longer is not changed by a file,
/// and the import is refused before anything of it is written.
#[corlith_db::test]
async fn a_translation_into_a_language_that_is_gone_is_refused(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    languages_and_stages(ctx).await;
    let files = |text: &str| with_manifest(&[("content/story/hello.md", text)]);
    run(ctx, "content.import", json!({ "files": files(STORY) })).await;
    // The settings refuse to give up a language with content: past them, as another program would.
    let none = corlith_kernel::language::LanguageSettings::default();
    ctx.config
        .set_as(corlith_kernel::language::SETTINGS_DOCUMENT, &none)
        .await
        .expect("written");
    for text in [STORY.to_owned(), STORY.replace("Mots", "Paroles")] {
        let refused = refusal(dry_import(ctx, files(&text)).await);
        assert!(refused.contains("translations.fr.language"), "{refused}");
    }
}

/// An import held to its dry run is held to the versions of the translations too: one saved
/// meanwhile, whose file would change the same as before, is not written over.
#[corlith_db::test]
async fn an_import_is_held_to_the_versions_of_translations(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    languages_and_stages(ctx).await;
    let files = |title: &str| {
        let text = STORY.replace("title: Bonjour", &format!("title: {title}"));
        with_manifest(&[("content/story/hello.md", &text)])
    };
    run(ctx, "content.import", json!({ "files": files("Bonjour") })).await;
    let dry = dry_import(ctx, files("Salut")).await.expect("a dry run");
    run(ctx, "content.import", json!({ "files": files("Bonsoir") })).await;
    let after = dry_import(ctx, files("Salut")).await.expect("a dry run");
    assert_eq!(after["files"], dry["files"], "the same is listed");
    let input = json!({ "files": files("Salut"), "expect": dry["digest"] });
    let ran = tools::run(ctx, &operator(), "content.import", input, CONFIRMED).await;
    assert!(matches!(ran, Err(Error::Conflict(_))), "{ran:?}");
    let story = keyed(ctx, "story", "hello").await.expect("there");
    assert_eq!(translations(ctx, &story).await[0].title, "Bonsoir");
}

/// What there is of a translation before an import: none, one not published in a stage, one
/// published, or one published with a next version in a stage.
const HELD: [&str; 7] = [
    "absent",
    "draft",
    "review",
    "published",
    "next draft",
    "next review",
    "archived",
];

/// One case of the matrix: an item and what is held of its French translation, and what the file
/// says of that.
#[derive(Debug, Clone)]
struct Case {
    key: String,
    subtype: &'static str,
    /// The item itself is published.
    item_live: bool,
    held: &'static str,
    /// The file changes the translation's content.
    changed: bool,
    published: bool,
    stage: Option<&'static str>,
}

/// Whether a translation is published, the title visitors read, and the title and the stage of its
/// newest version.
type Stands = (bool, Option<String>, Option<(String, Option<String>)>);

impl Case {
    fn path(&self) -> String {
        format!("content/{}/{}.md", self.subtype, self.key)
    }

    fn staged(&self) -> bool {
        self.subtype == "report"
    }

    /// The file of the item with `french`: its title, whether it is published, and its stage.
    fn file(&self, french: Option<(&str, bool, Option<&str>)>) -> (String, String) {
        let stage = |indent: &str, stage: Option<&str>| {
            stage.map_or(String::new(), |stage| format!("{indent}stage: {stage}\n"))
        };
        let own = match (self.staged(), self.item_live) {
            (false, _) => None,
            (true, true) => Some("published"),
            (true, false) => Some("draft"),
        };
        let french = french.map_or(String::new(), |(title, published, at)| {
            format!(
                "translations:\n  fr:\n    title: {title}\n    published: {published}\n{}",
                stage("    ", at)
            )
        });
        let text = format!(
            "---\ntype: {}\nkey: {}\ntitle: Figures\npublished: {}\n{}{french}---\n",
            self.subtype,
            self.key,
            self.item_live,
            stage("", own)
        );
        (self.path(), text)
    }

    fn live(&self) -> bool {
        matches!(self.held, "published" | "next draft" | "next review")
    }

    /// The title of the newest version held.
    fn title(&self) -> &'static str {
        if self.held.starts_with("next") {
            "Suite"
        } else {
            "Chiffres"
        }
    }

    /// The file the import is asked for.
    fn asked(&self) -> (String, String) {
        let title = if self.changed { "Autre" } else { self.title() };
        self.file(Some((title, self.published, self.stage)))
    }

    /// How the translation stands after an import of its file, by the rules as the guide says them
    /// (`None`: the file is refused), and what the file says that is not done. `direct`: the
    /// importer may publish from review themselves.
    fn after(&self, direct: bool) -> Option<(Stands, Vec<&'static str>)> {
        let title = if self.changed { "Autre" } else { self.title() };
        let before = self.live().then_some("Chiffres");
        // Nothing published goes down.
        if self.live() && !self.published {
            return None;
        }
        let stands = |live: Option<&str>, stage: Option<&str>| -> Stands {
            (
                live.is_some(),
                live.map(str::to_owned),
                Some((title.to_owned(), stage.map(str::to_owned))),
            )
        };
        if !self.staged() {
            return Some((stands(self.published.then_some(title), None), Vec::new()));
        }
        let untouched = self.held == "published" && !self.changed;
        // The stage the version the file is about is in, once it is saved.
        let from = match self.held {
            "review" | "next review" => "review",
            "archived" => "archived",
            "published" if untouched => "published",
            _ => "draft",
        };
        let Some(stage) = self.stage else {
            // Only a move publishes.
            let refused = self.published && !self.live();
            let live = if untouched { Some(title) } else { before };
            return (!refused).then(|| (stands(live, Some(from)), Vec::new()));
        };
        if stage == "published" {
            let there = from == "published" || (direct && from != "archived");
            return (self.published && there)
                .then(|| (stands(Some(title), Some("published")), Vec::new()));
        }
        if untouched {
            return Some((stands(Some(title), Some("published")), vec!["stage"]));
        }
        let there = from == stage || (from == "draft" && stage == "review");
        let left = if self.published && !self.live() {
            vec!["published"]
        } else {
            Vec::new()
        };
        there.then(|| (stands(before, Some(stage)), left))
    }
}

async fn stands(ctx: &AppContext, case: &Case, ids: &BTreeMap<String, Uuid>) -> Stands {
    let item = ctx.entities.get_raw(ids[&case.key]).await.expect("an item");
    assert_eq!(
        item.status, case.item_live,
        "{case:?}: the item itself stays"
    );
    let Some(french) = translations(ctx, &item).await.pop() else {
        return (false, None, None);
    };
    let newest = match &french.pending {
        None => (french.title.clone(), french.stage.clone()),
        Some(pending) => {
            let revision = ctx.entities.get_revision(pending.revision_id).await;
            let title = revision.expect("a version").title;
            (title, Some(pending.stage.clone()))
        }
    };
    let live = french.status.then(|| french.title.clone());
    (french.status, live, Some(newest))
}

/// The items made for `cases`, by key.
async fn ids_of(ctx: &AppContext) -> BTreeMap<String, Uuid> {
    let rows: Vec<(String, Uuid)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["key", "entity_id"])
                .from("entity_keys")
                .to_owned(),
        )
        .await
        .expect("keys");
    rows.into_iter().collect()
}

fn files_from(files: Vec<(String, String)>) -> Value {
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    with_manifest(&files)
}

/// Bring the translations of `cases` to what they hold before the import.
async fn hold(ctx: &AppContext, cases: &[Case]) {
    let first = cases.iter().map(|case| {
        let french = match case.held {
            "absent" => None,
            "draft" | "review" if case.staged() => Some((case.title(), false, Some(case.held))),
            "draft" => Some((case.title(), false, None)),
            _ => Some(("Chiffres", true, case.staged().then_some("published"))),
        };
        case.file(french)
    });
    run(
        ctx,
        "content.import",
        json!({ "files": files_from(first.collect()) }),
    )
    .await;
    let next = cases
        .iter()
        .filter_map(|case| Some((case, case.held.strip_prefix("next ")?)))
        .map(|(case, stage)| case.file(Some((case.title(), true, Some(stage)))));
    run(
        ctx,
        "content.import",
        json!({ "files": files_from(next.collect()) }),
    )
    .await;
    let ids = ids_of(ctx).await;
    let archive = corlith_kernel::stages::items::MoveRequest::new("archive", "");
    for case in cases.iter().filter(|case| case.held == "archived") {
        let item = ctx.entities.get_raw(ids[&case.key]).await.expect("made");
        let french = translations(ctx, &item).await.pop().expect("French");
        ctx.entity_access
            .make_move(
                operator().principal(),
                french.id,
                french.revision_id,
                corlith_kernel::stages::items::Version::Live,
                &archive,
            )
            .await
            .expect("archived");
    }
}

/// Import the files of `cases`, dry and for good, and hold each to what the rules say.
async fn hold_to_the_rules(ctx: &AppContext, cases: &[Case], direct: bool) {
    let ids = ids_of(ctx).await;
    let mut before = BTreeMap::new();
    for case in cases {
        before.insert(&case.key, stands(ctx, case, &ids).await);
    }
    // All together: the refusal names every file that is refused, and no other.
    let all = files_from(cases.iter().map(Case::asked).collect());
    let written = revision_ids(ctx).await;
    let dry = refusal(dry_import(ctx, all.clone()).await);
    let input = json!({ "files": all });
    let ran = tools::run(ctx, &operator(), "content.import", input, CONFIRMED).await;
    assert_eq!(refusal(ran.map(|ran| ran.output)), dry);
    assert_eq!(revision_ids(ctx).await, written, "nothing is written");
    let mut taken = Vec::new();
    for case in cases {
        let refused = dry.contains(&format!("files.{}: translations.fr.", case.path()));
        let after = case.after(direct);
        assert_eq!(refused, after.is_none(), "{case:?}: {dry}");
        taken.extend(after.map(|after| (case, after)));
    }
    // The others alone: the run does what its dry run lists.
    let files = files_from(taken.iter().map(|(case, _)| case.asked()).collect());
    let dry = dry_import(ctx, files.clone()).await.expect("a dry run");
    assert_eq!(revision_ids(ctx).await, written, "a dry run writes nothing");
    let input = json!({ "files": files, "expect": dry["digest"] });
    let ran = run(ctx, "content.import", input).await;
    assert_eq!(ran["files"], dry["files"]);
    let listed: BTreeMap<&str, &Value> = ran["files"]
        .as_array()
        .expect("files")
        .iter()
        .filter_map(|file| Some((file["path"].as_str()?, file)))
        .collect();
    for (case, (wanted, left)) in &taken {
        let now = stands(ctx, case, &ids).await;
        assert_eq!(now, *wanted, "{case:?}");
        let told = listed[case.path().as_str()];
        let named: Vec<String> = left
            .iter()
            .map(|what| format!("translations.fr.{what}"))
            .collect();
        assert_eq!(told["left"], json!(named), "{case:?}: {told}");
        let held = &before[&case.key];
        assert_eq!(
            told["outcome"] == "unchanged",
            *held == now,
            "{case:?}: {told}"
        );
        assert!(now.0 || !held.0, "{case:?}: taken down");
        let went_live = now.0 && !held.0;
        assert_eq!(
            told["changes"]
                .to_string()
                .contains("translations.fr.published"),
            went_live,
            "{case:?}: {told}"
        );
    }
    let again = dry_import(ctx, files).await.expect("again");
    assert_eq!(again["unchanged"], json!(taken.len()), "{again}");
}

/// The review's matrix of imports (eighty-first review, part 2), for translations: every state one
/// can be in, by what its file can say of it, with the content changed or not, for a type with
/// review stages and one without, every other one below a published item. (Every case below both,
/// with the stages an import reaches from nowhere, takes over a minute; it was run on 2026-12-25.)
/// The dry run and the run agree in each case, nothing is taken down, nothing is published but what
/// the file says and the importer may publish, and the same files again change nothing. Then the
/// files that would publish once more where only somebody else than the author publishes: nothing
/// goes live.
#[corlith_db::test]
async fn translations_are_imported_by_the_rules_whatever_is_there(db: Db) {
    let app = site(db).await;
    let ctx = app.context();
    languages_and_stages(ctx).await;
    let cases = |of: &str, publishing_only: bool| {
        let mut cases: Vec<Case> = Vec::new();
        for (subtype, held, stages) in [
            (
                "report",
                &HELD[..],
                &[None, Some("draft"), Some("review"), Some("published")][..],
            ),
            ("story", &["absent", "draft", "published"][..], &[None][..]),
        ] {
            for number in 0..held.len() * stages.len() * 4 {
                let (rest, flags) = (number / 4, number % 4);
                let case = Case {
                    key: format!("{of}{}", cases.len()),
                    subtype,
                    held: held[rest / stages.len()],
                    stage: stages[rest % stages.len()],
                    // Every other case, whatever else it is.
                    item_live: (rest + flags.count_ones() as usize) % 2 == 0,
                    published: flags & 1 != 0,
                    changed: flags & 2 != 0,
                };
                // Nothing is changed where nothing is, and a file that takes down is refused
                // whatever else it says.
                let told_apart = if case.held == "absent" {
                    !case.changed
                } else {
                    !case.live() || case.published || case.changed
                };
                let may_go_live = case.published && !matches!(case.stage, Some("draft" | "review"));
                if told_apart && (may_go_live || !publishing_only) {
                    cases.push(case);
                }
            }
        }
        cases
    };
    let (open, closed) = (cases("open", false), cases("closed", true));
    hold(ctx, &open).await;
    hold(ctx, &closed).await;
    hold_to_the_rules(ctx, &open, true).await;
    save_stages(ctx, true, false).await;
    hold_to_the_rules(ctx, &closed, false).await;
}
