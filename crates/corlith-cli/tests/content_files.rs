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
//! each item counted, never over a type without files nor a menu without its file (AL2); no other
//! front and no one but the operator may call them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use clap::Parser;
use corlith_auth::{NewUser, User};
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Error, Identifier, Result};
use corlith_db::Db;
use corlith_db::sea_query::Query;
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

/// The round trip: export → a fresh site → import → export gives the very same files; the
/// export holds no id, no account and nothing unkeyed; a second import changes nothing and writes
/// no revision; every save names the operator, the command line and the import, and the run is
/// one `content.import` audit record naming every revision it wrote.
#[corlith_db::test]
async fn content_goes_out_and_comes_back_as_the_same_files(db: Db) {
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
