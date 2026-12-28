//! `corlith preview`: a copy to try changes on, what differs, and chosen changes brought to the
//! live site. The live site is in the database under test; the preview has a SQLite file, or an
//! empty database it is given. One test for each row of the threat table (ARCHITECTURE "Preview
//! environments") that is the command line's; the kernel's are beside it (`preview_site.rs`).

use std::path::{Path, PathBuf};

use clap::Parser;
use corlith_cli::{Cli, Environment, Io};
use corlith_core::settings::SecretText;
use corlith_core::{Result, Settings};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait as _, Query};
use corlith_db::testing::{TestDatabase, database_name, test_database_url};
use corlith_kernel::preview::kept;
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

/// A live site, and the directory it keeps its things in.
struct World {
    env: Environment,
    dir: tempfile::TempDir,
}

impl World {
    async fn new(db: &Db) -> Self {
        let dir = tempfile::tempdir().expect("dir");
        let mut settings = Settings::default();
        settings.plugins.dir = dir.path().join("plugins");
        settings.storage.files_dir = dir.path().join("files");
        settings.assets.build_dir = dir.path().join("build");
        let env = Environment {
            settings,
            db: Some(db.clone()),
            password_env: Some(PASSWORD.to_owned()),
            settings_from: dir.path().join("corlith.toml"),
            ..Environment::default()
        };
        let setup = env.setup().await.expect("set up");
        let tags = corlith_core::Identifier::new("tags").expect("a name");
        let by = corlith_kernel::governance::Actor::testing_operator();
        corlith_kernel::terms::create_set(setup.context(), &by, tags, "Tags", "")
            .await
            .expect("a term set");
        drop(setup);
        Self { env, dir }
    }

    async fn exec(&self, args: &[&str]) -> (Result<()>, String) {
        exec(&self.env, args, "").await
    }

    async fn ok(&self, args: &[&str]) -> String {
        let (result, out) = self.exec(args).await;
        if let Err(error) = result {
            panic!("{args:?} failed: {error}\n{out}");
        }
        out
    }

    async fn fails(&self, args: &[&str]) -> String {
        let (result, out) = self.exec(args).await;
        match result {
            Err(error) => error.to_string(),
            Ok(()) => panic!("{args:?} did not fail:\n{out}"),
        }
    }

    /// Run `args` at the preview `name`.
    async fn at(&self, name: &str, args: &[&str]) -> String {
        let all: Vec<&str> = ["preview", "run", name]
            .iter()
            .chain(args)
            .copied()
            .collect();
        self.ok(&all).await
    }

    async fn json(&self, args: &[&str]) -> Value {
        let out = self.ok(args).await;
        serde_json::from_str(&out).unwrap_or_else(|error| panic!("{args:?}: {error}\n{out}"))
    }

    /// Make a published article here; its id.
    async fn article(&self, key: &str, title: &str) -> String {
        let made = self
            .json(&[
                "content", "create", "article", title, "--key", key, "--format", "json",
            ])
            .await;
        self.ok(&["content", "publish", "article", &format!("key:{key}")])
            .await;
        id(&made)
    }

    async fn title(&self, key: &str) -> String {
        self.shown(key).await["title"]
            .as_str()
            .expect("a title")
            .to_owned()
    }

    async fn shown(&self, key: &str) -> Value {
        let key = format!("key:{key}");
        let out = self
            .json(&["content", "show", "article", &key, "--format", "json"])
            .await;
        out.get("item").cloned().unwrap_or(out)
    }

    /// What the page of previews at the site shows of the one there is.
    fn on_the_page(&self) -> kept::Preview {
        let may = corlith_auth::Principal::anonymous([kept::PREVIEWS_VIEW]);
        let shown = kept::shown(&self.env.settings, &may).expect("shown");
        shown.expect("no preview itself").remove(0)
    }

    async fn diff(&self, name: &str) -> Value {
        self.json(&["preview", "diff", name, "--json"]).await
    }

    /// The digest of what a promotion with `more` would do.
    async fn digest(&self, name: &str, more: &[&str]) -> String {
        self.plan(name, more).await["digest"]
            .as_str()
            .expect("a digest")
            .to_owned()
    }

    async fn plan(&self, name: &str, more: &[&str]) -> Value {
        let mut args = vec!["preview", "promote", name, "--dry-run", "--json"];
        args.extend(more);
        self.json(&args).await["plan"].clone()
    }

    async fn promote(&self, name: &str, more: &[&str]) -> String {
        let digest = self.digest(name, more).await;
        let mut args = vec!["preview", "promote", name, "--expect", &digest];
        args.extend(more);
        self.ok(&args).await
    }

    fn previews(&self) -> PathBuf {
        self.dir.path().join("previews")
    }

    fn directories(&self) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(self.previews()) else {
            return Vec::new();
        };
        entries
            .map(|entry| entry.expect("reads").path())
            .filter(|path| path.is_dir())
            .collect()
    }

    /// The one preview's directory.
    fn only(&self) -> PathBuf {
        let mut all = self.directories();
        assert_eq!(all.len(), 1, "{all:?}");
        all.remove(0)
    }

    /// The one preview's database.
    async fn preview_db(&self) -> Db {
        sqlite(&self.only().join("site.sqlite")).await
    }

    fn change_record(&self, change: impl FnOnce(&mut Value)) {
        let file = self.only().join("preview.json");
        let mut record: Value =
            serde_json::from_slice(&std::fs::read(&file).expect("reads")).expect("json");
        change(&mut record);
        std::fs::write(&file, record.to_string()).expect("writes");
    }
}

fn id(made: &Value) -> String {
    made.pointer("/item/id")
        .or_else(|| made.get("id"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no id in {made}"))
        .to_owned()
}

async fn sqlite(file: &Path) -> Db {
    let mut settings = Settings::default().database;
    settings.url = format!("sqlite://{}", file.display().to_string().replace('\\', "/"));
    Db::connect(&settings).await.expect("connects")
}

async fn exec(env: &Environment, args: &[&str], input: &str) -> (Result<()>, String) {
    let cli = Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
        .unwrap_or_else(|error| panic!("{args:?} does not parse: {error}"));
    let mut out = Vec::new();
    let mut input = input.as_bytes();
    let mut io = Io {
        out: &mut out,
        input: &mut input,
    };
    let operator = corlith_kernel::tools::OperatorKey::testing();
    let result = Box::pin(corlith_cli::run(cli.command, env, &mut io, &operator)).await;
    (result, String::from_utf8(out).expect("utf-8 output"))
}

/// The changes of a diff on `side`, by name.
fn on<'a>(diff: &'a Value, side: &str) -> Vec<&'a str> {
    let mut names: Vec<_> = diff["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .filter(|change| change["side"] == side)
        .map(|change| change["name"].as_str().expect("a name"))
        .collect();
    names.sort_unstable();
    names
}

fn has(list: &Value, name: &str) -> bool {
    list.as_array()
        .is_some_and(|list| list.iter().any(|one| one["name"] == name))
}

/// A whole round: a copy, changes of each kind there, the comparison, the plan, and the live site
/// afterwards. On all four databases, for the live site's part.
#[corlith_db::test]
async fn changes_tried_in_a_preview_come_to_the_live_site(db: Db) {
    let world = World::new(&db).await;
    let first = world.article("first", "First").await;
    world.article("second", "Second").await;
    let out = world.ok(&["preview", "create", "spring"]).await;
    assert!(out.contains("Made the preview spring"), "{out}");
    let page = world.on_the_page();
    assert_eq!(
        (page.name.as_str(), page.state),
        ("spring", kept::State::Ready)
    );
    assert_eq!(page.comparison, None, "nobody compared them");
    let diff = world.diff("spring").await;
    assert_eq!(diff["changes"], json!([]), "a new one differs in nothing");

    // In the preview: a change, a new item that names nothing here, one that it names, a term, a
    // setting, and a menu link to the new item.
    world
        .at(
            "spring",
            &[
                "content",
                "update",
                "article",
                "key:first",
                "--title",
                "First, better",
            ],
        )
        .await;
    let body = json!({ "body": { "format": "plain", "value": "Better words" } }).to_string();
    let values = [
        "content",
        "update",
        "article",
        "key:first",
        "--values",
        &body,
    ];
    world.at("spring", &values).await;
    let out = world
        .at(
            "spring",
            &[
                "content", "create", "article", "Third", "--key", "third", "--format", "json",
            ],
        )
        .await;
    let third = id(&serde_json::from_str(&out).expect("json"));
    world
        .at("spring", &["content", "publish", "article", "key:third"])
        .await;
    world
        .at(
            "spring",
            &["term", "create", "tags", "News", "--key", "news"],
        )
        .await;
    world
        .at(
            "spring",
            &[
                "config",
                "set",
                "system.site",
                "Spring site",
                "--key",
                "name",
                "--yes",
            ],
        )
        .await;
    world
        .at(
            "spring",
            &[
                "menu",
                "add",
                "main",
                "third",
                "--item",
                "key:article/third",
            ],
        )
        .await;
    // On the live site meanwhile.
    world
        .ok(&[
            "content",
            "update",
            "article",
            "key:second",
            "--title",
            "Second, live",
        ])
        .await;

    let diff = world.diff("spring").await;
    let changed = on(&diff, "preview");
    for name in [
        "config:menu.main",
        "config:system.site",
        "content/article/first",
        "content/article/third",
        "term/tags/news",
    ] {
        assert!(changed.contains(&name), "{name}: {changed:?}");
    }
    assert_eq!(on(&diff, "live"), ["content/article/second"]);
    assert!(on(&diff, "both").is_empty(), "{diff}");
    // Names, never what is written.
    let text = diff.to_string() + &world.ok(&["preview", "diff", "spring"]).await;
    assert!(text.contains("fields.body"), "{text}");
    let page = world.on_the_page().comparison.expect("it was compared");
    assert_eq!(json!(page.counts), diff["counts"]);
    let first_there = page
        .changes
        .iter()
        .any(|one| one.name == "content/article/first");
    assert!(first_there, "{page:?}");
    let text = text + &json!(page).to_string();
    for written in ["better", "Better", "Spring site", "Third", "News"] {
        assert!(!text.contains(written), "{written}: {text}");
    }

    assert_eq!(world.title("first").await, "First", "nothing yet");
    let out = world.promote("spring", &[]).await;
    assert!(out.contains("Backed up what is here"), "{out}");
    assert_eq!(world.title("first").await, "First, better");
    assert_eq!(world.on_the_page().comparison, None, "it is no longer so");
    let first_now = world.shown("first").await.to_string();
    assert!(first_now.contains("Better words"), "{first_now}");
    assert_eq!(world.title("second").await, "Second, live");
    let shown = world.shown("third").await;
    assert_eq!(shown["id"], third.as_str(), "it keeps its id");
    assert_eq!(shown["published"], true, "{shown}");
    let site = world.ok(&["config", "get", "system.site"]).await;
    assert!(site.contains("Spring site"), "{site}");
    let menu = world.ok(&["menu", "list", "--format", "json"]).await;
    assert!(menu.contains(&third), "{menu}");
    // Who and from where.
    let revisions = world
        .ok(&[
            "content",
            "revisions",
            "article",
            "key:first",
            "--format",
            "json",
        ])
        .await;
    assert!(
        revisions.contains("Brought from the preview spring"),
        "{revisions}"
    );
    let log = world
        .ok(&["log", "list", "--log", "audit", "--format", "json"])
        .await;
    assert_eq!(log.matches("preview.promote").count(), 2, "{log}");
    assert_eq!(first, id(&json!({"item": world.shown("first").await})));

    // It is no change any more.
    let diff = world.diff("spring").await;
    assert!(on(&diff, "preview").is_empty(), "{diff}");
    assert!(on(&diff, "both").is_empty(), "{diff}");
    let nothing = world.ok(&["preview", "promote", "spring"]).await;
    assert!(nothing.contains("nothing to bring"), "{nothing}");

    world.ok(&["preview", "delete", "spring"]).await;
    assert!(world.directories().is_empty());
    assert_eq!(world.title("first").await, "First, better");
}

/// Changed on both sides: a person decides. Changed alike: there is nothing to bring.
#[corlith_db::test]
async fn a_conflict_stops_that_item_and_no_other(db: Db) {
    let world = World::new(&db).await;
    world.article("both", "Begun").await;
    world.article("alike", "Begun").await;
    world.article("free", "Begun").await;
    world.ok(&["preview", "create", "spring"]).await;
    for key in ["both", "free"] {
        let key = format!("key:{key}");
        world
            .at(
                "spring",
                &[
                    "content",
                    "update",
                    "article",
                    &key,
                    "--title",
                    "In the preview",
                ],
            )
            .await;
    }
    world
        .ok(&[
            "content",
            "update",
            "article",
            "key:both",
            "--title",
            "On the live site",
        ])
        .await;
    let same = [
        "content",
        "update",
        "article",
        "key:alike",
        "--title",
        "The same",
    ];
    world.at("spring", &same).await;
    world.ok(&same).await;

    let diff = world.diff("spring").await;
    assert_eq!(on(&diff, "both"), ["content/article/both"]);
    assert_eq!(on(&diff, "preview"), ["content/article/free"]);
    assert_eq!(on(&diff, "same"), ["content/article/alike"]);
    let plan = world.plan("spring", &[]).await;
    assert!(has(&plan["conflicts"], "content/article/both"), "{plan}");
    // Not even when it is named.
    let named = world
        .plan("spring", &["--only", "content/article/both"])
        .await;
    assert_eq!(named["brings"], json!([]), "{named}");
    world.promote("spring", &[]).await;
    assert_eq!(world.title("both").await, "On the live site");
    assert_eq!(world.title("free").await, "In the preview");
}

/// A new item names a new item: the one named is made first, whatever their ids.
#[corlith_db::test]
async fn new_items_come_after_the_ones_they_name(db: Db) {
    let world = World::new(&db).await;
    world.ok(&["preview", "create", "spring"]).await;
    // Terms refer to their parent.
    let child = world
        .at(
            "spring",
            &[
                "term", "create", "tags", "Child", "--key", "child", "--format", "json",
            ],
        )
        .await;
    let parent = world
        .at(
            "spring",
            &[
                "term", "create", "tags", "Parent", "--key", "parent", "--format", "json",
            ],
        )
        .await;
    let of = |out: &str| id(&serde_json::from_str(out).expect("json"));
    let (child, parent) = (of(&child), of(&parent));
    assert!(child < parent, "the child is older");
    let values = json!({ "parent": parent }).to_string();
    world
        .at(
            "spring",
            &["term", "update", "tags", "key:child", "--values", &values],
        )
        .await;
    world.promote("spring", &["--only", "term"]).await;
    let terms = world
        .ok(&["term", "list", "tags", "--format", "json"])
        .await;
    assert!(terms.contains(&child) && terms.contains(&parent), "{terms}");
}

/// A run does what was shown: with the digest of another plan, or once either site changed, it
/// does nothing.
#[corlith_db::test]
async fn a_promotion_is_held_to_the_plan_that_was_shown(db: Db) {
    let world = World::new(&db).await;
    world.article("one", "Begun").await;
    world.ok(&["preview", "create", "spring"]).await;
    let change =
        |title: &'static str| ["content", "update", "article", "key:one", "--title", title];
    world.at("spring", &change("Shown")).await;
    let digest = world.digest("spring", &[]).await;
    let run = ["preview", "promote", "spring", "--expect", digest.as_str()];

    let error = world.fails(&["preview", "promote", "spring"]).await;
    assert!(error.contains("--dry-run"), "nobody was asked: {error}");
    let error = world
        .fails(&["preview", "promote", "spring", "--expect", "00"])
        .await;
    assert!(error.contains("Nothing was brought"), "{error}");

    // Another value under the same names.
    world.at("spring", &change("Slipped in")).await;
    let error = world.fails(&run).await;
    assert!(error.contains("Nothing was brought"), "{error}");
    assert_eq!(world.title("one").await, "Begun");

    world.at("spring", &change("Shown")).await;
    world.ok(&run).await;
    assert_eq!(world.title("one").await, "Shown");
}

/// At a terminal the plan is shown and `yes` asked for.
#[corlith_db::test]
async fn a_person_at_a_terminal_is_asked(db: Db) {
    let mut world = World::new(&db).await;
    world.article("one", "Begun").await;
    world.ok(&["preview", "create", "spring"]).await;
    world
        .at(
            "spring",
            &["content", "update", "article", "key:one", "--title", "New"],
        )
        .await;
    world.env.terminal = true;
    let promote = ["preview", "promote", "spring"];
    let (result, out) = exec(&world.env, &promote, "no\n").await;
    result.expect_err("nobody agreed");
    assert!(out.contains("change content/article/one (title)"), "{out}");
    assert_eq!(world.title("one").await, "Begun");
    let (result, out) = exec(&world.env, &promote, "yes\n").await;
    result.unwrap_or_else(|error| panic!("{error}\n{out}"));
    assert_eq!(world.title("one").await, "New");
}

/// Deleted in the preview stays here until somebody names it, whole.
#[corlith_db::test]
async fn a_deletion_comes_only_by_its_name(db: Db) {
    let world = World::new(&db).await;
    world.article("gone", "Goes").await;
    world.article("kept", "Stays").await;
    world.ok(&["preview", "create", "spring"]).await;
    for key in ["key:gone", "key:kept"] {
        world
            .at("spring", &["content", "delete", "article", key, "--yes"])
            .await;
    }
    let plan = world.plan("spring", &[]).await;
    assert_eq!(plan["brings"], json!([]), "{plan}");
    assert!(has(&plan["left"], "content/article/gone"), "{plan}");
    for wide in ["content", "content/article"] {
        let error = world
            .fails(&[
                "preview",
                "promote",
                "spring",
                "--dry-run",
                "--delete",
                wide,
            ])
            .await;
        assert!(error.contains("whole name"), "{wide}: {error}");
    }
    world
        .promote("spring", &["--delete", "content/article/gone"])
        .await;
    world
        .fails(&["content", "show", "article", "key:gone"])
        .await;
    assert_eq!(world.title("kept").await, "Stays");
}

/// What a promotion never brings, whoever changed it in the preview.
#[corlith_db::test]
async fn authority_and_accounts_stay_in_the_preview(db: Db) {
    let world = World::new(&db).await;
    world.ok(&["preview", "create", "spring"]).await;
    world
        .at(
            "spring",
            &["user", "create", "mallory", "mallory@example.org"],
        )
        .await;
    world
        .at("spring", &["role", "create", "owners", "Owners"])
        .await;
    world
        .at(
            "spring",
            &[
                "role",
                "grant",
                "owners",
                "--permission",
                "content.view_published",
            ],
        )
        .await;
    let out = world.ok(&["preview", "diff", "spring"]).await;
    assert!(out.contains("Not compared: accounts, roles"), "{out}");
    let plan = world.plan("spring", &[]).await;
    assert_eq!(plan["brings"], json!([]), "{plan}");
    let users = world.ok(&["user", "list"]).await;
    let roles = world.ok(&["role", "list"]).await;
    assert!(!users.contains("mallory") && !roles.contains("owners"));
}

/// Personal data is taken out, and what stands in for it never comes back as a change.
#[corlith_db::test]
async fn a_copy_has_no_personal_data_and_its_stand_ins_stay_there(db: Db) {
    let world = World::new(&db).await;
    world
        .ok(&["user", "create", "ada", "ada@example.org"])
        .await;
    world.article("contact", "Write to ada@example.org").await;
    world.ok(&["preview", "create", "spring"]).await;
    let there = world.at("spring", &["user", "list"]).await;
    // Whole words: an id may have `ada` in it.
    assert!(
        !there.split_whitespace().any(|word| word == "ada"),
        "{there}"
    );
    assert!(!there.contains("ada@"), "{there}");
    let shown = world
        .at("spring", &["content", "show", "article", "key:contact"])
        .await;
    assert!(!shown.contains("ada@"), "{shown}");
    let diff = world.diff("spring").await;
    assert_eq!(diff["changes"], json!([]), "the copy is no change");

    // Changed around the stand-in, and one carried into another item.
    let out = world
        .at(
            "spring",
            &[
                "content",
                "show",
                "article",
                "key:contact",
                "--format",
                "json",
            ],
        )
        .await;
    let stand_in = out
        .split(|c: char| c.is_whitespace() || c == '"')
        .find(|word| word.ends_with("@example.invalid"))
        .unwrap_or_else(|| panic!("no stand-in: {out}"))
        .to_owned();
    let better = format!("Please write to {stand_in}");
    world
        .at(
            "spring",
            &[
                "content",
                "update",
                "article",
                "key:contact",
                "--title",
                &better,
            ],
        )
        .await;
    world
        .at(
            "spring",
            &["content", "create", "article", &better, "--key", "other"],
        )
        .await;
    let plan = world.plan("spring", &[]).await;
    assert_eq!(plan["brings"], json!([]), "{plan}");
    assert!(has(&plan["refused"], "content/article/contact"), "{plan}");
    assert!(has(&plan["refused"], "content/article/other"), "{plan}");
    // Nor when the stand-in is gone from it: what the copy took out is not known to its writer.
    world
        .at(
            "spring",
            &[
                "content",
                "update",
                "article",
                "key:contact",
                "--title",
                "Write to us",
            ],
        )
        .await;
    let plan = world.plan("spring", &[]).await;
    assert!(has(&plan["refused"], "content/article/contact"), "{plan}");
    let text = std::fs::read_to_string(world.only().join("begun.json")).expect("reads");
    assert!(
        !text.contains("ada") && !text.contains("Write to"),
        "digests"
    );

    world.ok(&["preview", "create", "whole", "--whole"]).await;
    let there = world.at("whole", &["user", "list"]).await;
    assert!(there.contains("ada@example.org"), "{there}");
}

/// The keys a site signs and seals with, as its database has them.
async fn keys(db: &Db) -> Vec<(String, String, String)> {
    let mut found: Vec<(String, String, Value)> = db
        .fetch_all(
            &Query::select()
                .columns(["namespace", "key", "value"])
                .from("kv")
                .to_owned(),
        )
        .await
        .expect("reads");
    found.retain(|(namespace, key, _)| {
        ["auth", "api", "plugins", "listings", "shared_preview"].contains(&namespace.as_str())
            || (namespace == "media" && key == "url_signing_key")
    });
    found
        .into_iter()
        .map(|(namespace, key, value)| (namespace, key, value.to_string()))
        .collect()
}

/// No secret of the live site is in a preview, whole or not: not in its database, not in its
/// settings, not beside it.
#[corlith_db::test]
async fn a_preview_has_secrets_of_its_own(db: Db) {
    const SECRET: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    let mut world = World::new(&db).await;
    world.env.settings.backup.key = Some(SecretText::new(SECRET));
    world.env.settings.plugins.ledger_key = Some(SecretText::new(SECRET));
    world.env.settings.ai.api_key = Some(format!("ai-{SECRET}").into());
    world.env.settings.mail = serde_json::from_value(json!({
        "transport": "smtp", "host": "mail.example.org", "from": "a@example.org",
        "username": "site", "password": format!("mail-{SECRET}"),
    }))
    .expect("mail settings");
    world.env.settings.media = serde_json::from_value(json!({
        "s3": {
            "endpoint": "https://objects.example.org", "region": "r", "bucket": "b",
            "access_key_id": "id", "secret_access_key": format!("s3-{SECRET}"),
        },
    }))
    .expect("media settings");
    world
        .ok(&["user", "create", "ada", "ada@example.org"])
        .await;
    let ours = keys(&db).await;
    assert!(!ours.is_empty(), "the site has keys");
    world.ok(&["preview", "create", "spring", "--whole"]).await;
    let there = world.preview_db().await;
    for (namespace, key, value) in keys(&there).await {
        assert!(
            !ours.iter().any(|(_, _, own)| *own == value),
            "{namespace}/{key} is the live site's"
        );
    }
    there.close().await;
    let mut files = vec![world.only()];
    while let Some(path) = files.pop() {
        if path.is_dir() {
            let entries = std::fs::read_dir(&path).expect("reads");
            files.extend(entries.map(|entry| entry.expect("reads").path()));
            continue;
        }
        let bytes = std::fs::read(&path).expect("reads");
        let secret = SECRET.as_bytes();
        assert!(
            !bytes.windows(secret.len()).any(|part| part == secret),
            "{} has a secret",
            path.display()
        );
    }
}

/// A preview has no way to a language model unless the operator lends it one for a command, and
/// then the plan is made and carried out there: the live site stays as it is.
#[corlith_db::test]
async fn the_assistant_works_in_a_preview_only_when_it_is_lent_the_model(db: Db) {
    use corlith_ai::testing::{MockProvider, text_reply, tool_call};
    let mut world = World::new(&db).await;
    let model = std::sync::Arc::new(MockProvider::new());
    world.env.settings.ai.api_key = Some("the-key-of-the-model".into());
    world.env.provider = Some(model.clone());
    world.ok(&["preview", "create", "spring"]).await;
    let off = world
        .fails(&["preview", "run", "spring", "assist", "A menu link"])
        .await;
    assert!(off.contains("not available"), "{off}");
    assert!(model.requests().is_empty());

    model.push(Ok(tool_call(
        "menu_add",
        json!({ "menu": "main", "id": "tried", "title": "Tried", "path": "/tried" }),
    )));
    model.push(Ok(text_reply("One link.")));
    let assist = |more: &'static [&'static str]| {
        let start = ["preview", "run", "--with-assistant", "spring", "assist"];
        [&start[..], more].concat()
    };
    let out = world.ok(&assist(&["A menu link"])).await;
    assert!(out.contains("[menu.add]"), "{out}");
    let record = std::fs::read_to_string(world.only().join("preview.json")).expect("reads");
    assert!(!record.contains("the-key-of-the-model"), "{record}");
    let live = world.ok(&["menu", "list"]).await;
    assert!(!live.contains("Tried"), "{live}");

    // It is lent to the site assistant alone: nothing else sends the live site's provider anything
    // (seventy-ninth review BT1).
    let asked = model.requests().len();
    let start = ["preview", "run", "--with-assistant", "spring"];
    let draft = [
        "ai",
        "draft",
        "--instructions",
        "Greet",
        "--out",
        "never-made",
    ];
    let refused = world.fails(&[&start[..], &draft[..]].concat()).await;
    assert!(refused.contains("not configured"), "{refused}");
    assert_eq!(model.requests().len(), asked);
}

/// The URL of the database of `db`.
async fn url(test: &TestDatabase) -> String {
    let base = test_database_url().expect("a URL");
    let name = database_name(&test.db()).await.expect("asks");
    match name {
        Some(name) if !base.starts_with("sqlite") => {
            let (server, _) = base.rsplit_once('/').expect("a path");
            format!("{server}/{name}")
        }
        _ => panic!("a server's database"),
    }
}

/// An empty database to give a preview.
struct Named {
    address: String,
    db: Db,
    given: TestDatabase,
    _own: tempfile::TempDir,
}

impl Named {
    /// With its URL in the one variable a test can set ([`IN_NAMED`]).
    async fn new(world: &mut World) -> Self {
        let base = test_database_url().expect("a URL");
        let own = tempfile::tempdir().expect("dir");
        let given = TestDatabase::create(&base).await.expect("made");
        let (address, db) = if base.starts_with("sqlite") {
            let file = own.path().join("named.sqlite");
            std::fs::write(&file, b"").expect("writes");
            let address = format!("sqlite://{}", file.display().to_string().replace('\\', "/"));
            (address, sqlite(&file).await)
        } else {
            (
                url(&given).await,
                given.reconnect().await.expect("connects"),
            )
        };
        world.env.password_env = Some(address.clone());
        Self {
            address,
            db,
            given,
            _own: own,
        }
    }

    async fn end(self) {
        self.db.close().await;
        self.given.drop_database().await.expect("dropped");
    }
}

/// Make the preview `spring` in the database of [`Named`].
const IN_NAMED: [&str; 5] = [
    "preview",
    "create",
    "spring",
    "--database-url-env",
    "CORLITH_PASSWORD",
];

/// The entries of the kernel's own namespace in `db`, the mark of a preview among them.
fn kernel_entries(db: &Db) -> corlith_entity::KvNamespace {
    let kernel = corlith_core::Identifier::new("kernel").expect("a name");
    corlith_entity::KvStore::new(db.clone()).namespace(kernel)
}

/// A database that is named: only an empty one is taken, it holds the preview, and it is emptied
/// only while it says that it is this preview's.
#[corlith_db::test]
async fn a_named_database_is_taken_empty_and_left_empty(db: Db) {
    let mut world = World::new(&db).await;
    world.article("one", "Begun").await;
    let named = Named::new(&mut world).await;
    let (address, other) = (named.address.clone(), named.db.clone());
    let create = IN_NAMED;

    corlith_db::testing::execute_raw(&other, "CREATE TABLE somebodys (id INTEGER)")
        .await
        .expect("creates");
    let error = world.fails(&create).await;
    assert!(error.contains("holds something"), "{error}");
    assert!(world.directories().is_empty());
    assert!(other.table_exists("somebodys").await.expect("asks"));
    corlith_db::testing::execute_raw(&other, "DROP TABLE somebodys")
        .await
        .expect("drops");

    let out = world.ok(&create).await + &world.ok(&["preview", "list", "--json"]).await;
    assert!(!out.contains(&address), "the URL is not told: {out}");
    assert!(!world.only().join("site.sqlite").exists());
    world
        .at(
            "spring",
            &["content", "update", "article", "key:one", "--title", "New"],
        )
        .await;
    world.promote("spring", &[]).await;
    assert_eq!(world.title("one").await, "New");
    // Taken: by this one.
    let mut again = create;
    again[2] = "summer";
    let error = world.fails(&again).await;
    assert!(error.contains("holds something"), "{error}");

    world.ok(&["preview", "delete", "spring"]).await;
    assert!(corlith_backup::holds_nothing(&other).await.expect("asks"));

    // One that is another's by now is left, whatever the record says.
    world.ok(&create).await;
    kernel_entries(&other)
        .set("preview", &json!(Uuid::now_v7()))
        .await
        .expect("sets");
    let out = world.ok(&["preview", "delete", "spring"]).await;
    assert!(out.contains("was left as it is"), "{out}");
    assert!(other.table_exists("entities").await.expect("asks"));
    drop(other);
    named.end().await;
}

/// Exploit (seventy-eighth review BS1): the database of a preview becomes the live site's. When the
/// preview's age is over, nothing empties it; the site does not start on it until somebody says
/// that it is the site's own.
#[corlith_db::test]
async fn a_previews_database_that_became_the_sites_is_not_emptied(db: Db) {
    let mut world = World::new(&db).await;
    world.article("one", "Begun").await;
    let named = Named::new(&mut world).await;
    world.ok(&IN_NAMED).await;
    world.change_record(|record| record["expires"] = json!("2020-01-01T00:00:00Z"));
    // Its operator goes live on it.
    world.env.db = Some(named.db.clone());
    for args in [
        &["user", "list"][..],
        &["migrate"],
        &["preview", "create", "summer"],
    ] {
        let error = world.fails(args).await;
        assert!(error.contains("corlith preview adopt"), "{args:?}: {error}");
    }
    for args in [
        &["preview", "delete", "--expired"][..],
        &["preview", "delete", "spring"],
        &["preview", "delete", "spring", "--leave-database"],
    ] {
        let error = world.fails(args).await;
        assert!(error.contains("runs on the database"), "{args:?}: {error}");
    }
    let entities = Query::select().column("title").from("entities").to_owned();
    let titles: Vec<(String,)> = named.db.fetch_all(&entities).await.expect("reads");
    assert!(titles.iter().any(|(title,)| title == "Begun"), "{titles:?}");
    // What an operator looks with, or saves the site with, says what to do.
    let (result, out) = world.exec(&["doctor"]).await;
    result.expect_err("a problem");
    assert!(out.contains("corlith preview adopt"), "{out}");
    let file = world.dir.path().join("site.backup");
    let file = file.to_str().expect("a path");
    let out = world.ok(&["backup", "create", file]).await;
    assert!(out.contains("corlith preview adopt"), "{out}");
    world.ok(&["backup", "verify", file, "--unencrypted"]).await;

    let error = world.fails(&["preview", "adopt"]).await;
    assert!(error.contains("--yes"), "nobody was asked: {error}");
    world.fails(&["user", "list"]).await;
    let out = world.ok(&["preview", "adopt", "--yes"]).await;
    assert!(out.contains("this site's own now"), "{out}");
    assert_eq!(world.title("one").await, "Begun");
    let log = world
        .ok(&["log", "list", "--log", "audit", "--format", "json"])
        .await;
    assert!(log.contains("preview.adopt"), "{log}");
    let listed = world.json(&["preview", "list", "--json"]).await;
    assert_eq!(listed["previews"], json!([]), "forgotten");
    let error = world.fails(&["preview", "adopt", "--yes"]).await;
    assert!(error.contains("nothing to adopt"), "{error}");
    world.env.password_env = Some(PASSWORD.to_owned());
    world.ok(&["preview", "create", "summer"]).await;
    assert_eq!(world.title("one").await, "Begun");
    world.env.db = None;
    named.end().await;
}

/// The same of a preview in a file: its directory is not deleted under the site.
#[corlith_db::test]
async fn a_previews_file_that_became_the_sites_database_is_not_deleted(db: Db) {
    let mut world = World::new(&db).await;
    world.article("one", "Begun").await;
    world.ok(&["preview", "create", "spring"]).await;
    let file = world.only().join("site.sqlite");
    world.env.db = Some(sqlite(&file).await);
    let error = world.fails(&["preview", "delete", "spring"]).await;
    assert!(error.contains("corlith preview adopt"), "{error}");
    let out = world.ok(&["preview", "adopt", "--yes"]).await;
    assert!(out.contains("not deleted for you"), "{out}");
    world.fails(&["preview", "delete", "spring"]).await;
    let out = world.ok(&["preview", "delete", "--expired"]).await;
    assert!(out.contains("No preview is over"), "{out}");
    assert!(file.is_file());
    assert_eq!(world.title("one").await, "Begun");
}

/// Exploit (seventy-eighth review BS7): a `create` that is killed after its restore leaves the
/// whole copy in a named database, unmarked. The preview stays listed until that is dealt with.
#[corlith_db::test]
async fn a_copy_that_was_never_marked_stays_listed(db: Db) {
    let mut world = World::new(&db).await;
    let named = Named::new(&mut world).await;
    world.ok(&IN_NAMED).await;
    // As the kill leaves it.
    let marks = kernel_entries(&named.db);
    assert!(marks.delete("preview").await.expect("deletes"));
    world.change_record(|record| record["ready"] = json!(false));
    world.env.password_env = Some(PASSWORD.to_owned());
    let out = world.ok(&["preview", "create", "autumn"]).await;
    assert!(out.contains("could not be deleted"), "{out}");
    assert!(out.contains("--leave-database"), "{out}");
    world.ok(&["preview", "delete", "autumn"]).await;
    let listed = world.ok(&["preview", "list"]).await;
    assert!(
        listed.contains("spring") && listed.contains("not finished"),
        "{listed}"
    );
    assert!(named.db.table_exists("entities").await.expect("asks"));
    let error = world.fails(&["preview", "delete", "spring"]).await;
    assert!(error.contains("whole copy"), "{error}");
    // Left on purpose.
    world
        .ok(&["preview", "delete", "spring", "--leave-database"])
        .await;
    assert!(named.db.table_exists("entities").await.expect("asks"));
    assert!(world.directories().is_empty());
    world.env.db = None;
    named.end().await;
}

/// Exploit (seventy-eighth review BS2): what a dry run showed became a conflict, so nothing is left
/// to bring. A script that gave its digest is told so, and does not take the changes as brought.
#[corlith_db::test]
async fn an_expected_plan_that_became_empty_is_refused(db: Db) {
    let world = World::new(&db).await;
    world.article("one", "Begun").await;
    world.ok(&["preview", "create", "spring"]).await;
    let change =
        |title: &'static str| ["content", "update", "article", "key:one", "--title", title];
    world.at("spring", &change("Tried")).await;
    let shown = world.digest("spring", &[]).await;
    world.ok(&change("Meanwhile")).await;
    let run = ["preview", "promote", "spring", "--expect", shown.as_str()];
    for more in [&[][..], &["--json"]] {
        let error = world.fails(&[&run[..], more].concat()).await;
        assert!(error.contains("Nothing was brought"), "{error}");
    }
    // The digest of the empty plan itself: nothing was to be done, and nothing is.
    let empty = world.digest("spring", &[]).await;
    let out = world
        .ok(&["preview", "promote", "spring", "--expect", &empty])
        .await;
    assert!(out.contains("nothing to bring"), "{out}");
    assert_eq!(world.title("one").await, "Meanwhile");
}

/// Review stages for articles, whose publishing move is called `label`.
fn stages(label: &str) -> Value {
    json!({
        "name": "editorial", "label": "Editorial",
        "stages": [
            { "name": "draft", "label": "Draft" },
            { "name": "published", "label": "Published", "live": true },
            { "name": "retired", "label": "Retired" }
        ],
        "start": "draft",
        "moves": [
            { "name": "publish", "label": label, "from": ["draft", "published"], "to": "published" },
            { "name": "retire", "label": "Retire", "from": ["published"], "to": "retired" }
        ],
        "subtypes": ["article"],
    })
}

impl World {
    /// A directory to import: this site's configuration, with `documents` in place of its own.
    async fn documents(&self, name: &str, documents: &[(&str, Value)]) -> String {
        let dir = self.dir.path().join(name);
        self.ok(&["config", "export", dir.to_str().expect("a path")])
            .await;
        for (name, value) in documents {
            std::fs::write(dir.join(format!("{name}.yml")), value.to_string()).expect("writes");
        }
        dir.to_str().expect("a path").to_owned()
    }

    /// The title everybody reads of `id`, and whether it is published.
    async fn public(&self, id: &str) -> (String, bool) {
        let select = Query::select()
            .columns(["title", "status"])
            .from("entities")
            .and_where(Expr::col("id").eq(Uuid::parse_str(id).expect("an id")))
            .to_owned();
        let db = self.env.db.as_ref().expect("a database");
        db.fetch_one(&select).await.expect("reads")
    }
}

/// The entry of `name` in a list of a plan.
fn entry<'a>(list: &'a Value, name: &str) -> &'a Value {
    let found = list.as_array().expect("a list");
    found
        .iter()
        .find(|one| one["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {list}"))
}

/// What a document decides, and which of its values changed, is in the plan (seventy-eighth review
/// BS3).
#[corlith_db::test]
async fn a_plan_says_what_a_document_decides(db: Db) {
    let world = World::new(&db).await;
    let cards = |bylines: bool| json!({ "pages": "authors", "bylines": bylines, "fields": {} });
    let of = |label: &str, bylines: bool| {
        [
            ("stage_set.editorial", stages(label)),
            ("card.settings", cards(bylines)),
        ]
    };
    let begun = world.documents("begun", &of("Publish", false)).await;
    world.ok(&["config", "import", &begun, "--yes"]).await;
    world.ok(&["preview", "create", "spring"]).await;
    let tried = world.documents("tried", &of("Put online", true)).await;
    world
        .at("spring", &["config", "import", &tried, "--yes"])
        .await;
    let plan = world.plan("spring", &[]).await;
    let set = entry(&plan["brings"], "config:stage_set.editorial");
    assert!(set["notes"].to_string().contains("who publishes"), "{plan}");
    assert!(set["parts"].to_string().contains("moves"), "{plan}");
    let cards = entry(&plan["brings"], "config:card.settings");
    assert!(cards["notes"].to_string().contains("public"), "{plan}");
    assert!(cards["parts"].to_string().contains("bylines"), "{plan}");
    let shown = world
        .ok(&["preview", "promote", "spring", "--dry-run"])
        .await;
    assert!(shown.contains("bylines"), "{shown}");
}

/// Exploit (seventy-eighth review BS6): the preview gives articles review stages, and somebody who
/// may not publish writes a version there that waits. Brought without the stages it would be public
/// at once; brought with them it waits here too.
#[corlith_db::test]
async fn a_version_in_review_does_not_come_out_as_published(db: Db) {
    let world = World::new(&db).await;
    let one = world.article("one", "Begun").await;
    world.ok(&["preview", "create", "spring"]).await;
    let documents = world
        .documents("staged", &[("stage_set.editorial", stages("Publish"))])
        .await;
    world
        .at("spring", &["config", "import", &documents, "--yes"])
        .await;
    world
        .at(
            "spring",
            &[
                "content", "update", "article", "key:one", "--title", "Waits",
            ],
        )
        .await;

    let only = ["--only", "content"];
    let plan = world.plan("spring", &only).await;
    assert_eq!(plan["brings"], json!([]), "{plan}");
    let left = entry(&plan["left"], "content/article/one");
    assert!(left["why"].to_string().contains("in review"), "{plan}");
    world.promote("spring", &only).await;
    assert_eq!(world.public(&one).await, ("Begun".to_owned(), true));

    let plan = world.plan("spring", &[]).await;
    let brings = entry(&plan["brings"], "content/article/one");
    assert!(brings["notes"].to_string().contains("in review"), "{plan}");
    world.promote("spring", &[]).await;
    assert_eq!(world.public(&one).await, ("Begun".to_owned(), true));
    let revisions = [
        "content",
        "revisions",
        "article",
        "key:one",
        "--format",
        "json",
    ];
    let revisions = world.ok(&revisions).await;
    assert!(
        revisions.contains("Brought from the preview"),
        "{revisions}"
    );
}

/// The other way round (seventy-eighth review BS9): the live type has the stages. That what the
/// preview published cannot be published here is known when the plan is made, and the run does not
/// stop half way.
#[corlith_db::test]
async fn what_the_live_sites_stages_do_not_take_is_said_in_the_plan(db: Db) {
    let world = World::new(&db).await;
    let one = world.article("one", "Begun").await;
    world.ok(&["preview", "create", "spring"]).await;
    let documents = world
        .documents("staged", &[("stage_set.editorial", stages("Publish"))])
        .await;
    world.ok(&["config", "import", &documents, "--yes"]).await;
    let new = [
        "content", "create", "article", "New", "--key", "new", "--format", "json",
    ];
    let new = id(&serde_json::from_str(&world.at("spring", &new).await).expect("json"));
    world
        .at("spring", &["content", "publish", "article", "key:new"])
        .await;
    world
        .at(
            "spring",
            &[
                "content", "update", "article", "key:one", "--title", "Better",
            ],
        )
        .await;
    let plan = world.plan("spring", &[]).await;
    let left = entry(&plan["left"], "content/article/new");
    assert!(left["why"].to_string().contains("stage"), "{plan}");
    let notes = &entry(&plan["brings"], "content/article/new")["notes"];
    assert!(notes.to_string().contains("in review"), "{plan}");
    // Its stage is new here, its title there: a person decides.
    entry(&plan["conflicts"], "content/article/one");
    world.promote("spring", &[]).await;
    assert_eq!(world.public(&new).await, ("New".to_owned(), false));
    assert_eq!(world.public(&one).await, ("Begun".to_owned(), true));
}

/// Ask the server at `port`, a preview's of the name `name`, with `token`: the status and the
/// answer. Waits for the server to come up.
async fn ask(name: &str, port: u16, path: &str, token: &str, body: &str) -> (u16, String) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let mut stream = loop {
        match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
            Ok(stream) => break stream,
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
        }
    };
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {name}.localhost:{port}\r\nAuthorization: Bearer \
         {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: \
         close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.expect("sends");
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.expect("an answer");
    let answer = String::from_utf8_lossy(&answer).into_owned();
    let status = answer
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or_else(|| panic!("no status in {answer}"));
    (status, answer)
}

fn free_port() -> String {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a port")
        .port()
        .to_string()
}

impl World {
    /// What a server needs of the frontend.
    fn frontend(&self) {
        let vite = self.dir.path().join("build/.vite");
        std::fs::create_dir_all(&vite).expect("dir");
        let manifest = r#"{"src/main.tsx":{"file":"main.js","src":"src/main.tsx","isEntry":true}}"#;
        std::fs::write(vite.join("manifest.json"), manifest).expect("writes");
    }
}

/// An agent works in a preview the command made, over its web API, with a token made there: only
/// where the preview was made for that, and never at the live site (seventy-eighth review BS4).
#[corlith_db::test]
async fn an_agent_works_in_a_preview_that_was_made_for_it(db: Db) {
    let mut world = World::new(&db).await;
    world.env.settings.api.cors_origins = vec!["https://app.example.org".to_owned()];
    world.frontend();
    world.article("one", "Begun").await;
    for (name, open) in [("spring", true), ("summer", false)] {
        let port = free_port();
        let mut create = vec!["preview", "create", name, "--port", &port];
        create.extend(open.then_some("--web-api"));
        world.ok(&create).await;
        world
            .at(name, &["user", "create", "ada", "ada@example.org"])
            .await;
        world
            .at(name, &["agent", "create", "helper", "--owner", "ada"])
            .await;
        let made = world
            .at(
                name,
                &[
                    "agent",
                    "create-token",
                    "helper",
                    "--name",
                    "work",
                    "--scopes",
                    "content.view_published",
                    "--expires-in-days",
                    "1",
                ],
            )
            .await;
        let token = made
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .find(|word| word.starts_with("crlt_"))
            .unwrap_or_else(|| panic!("no token: {made}"))
            .to_owned();
        world
            .at(
                name,
                &["content", "update", "article", "key:one", "--title", "New"],
            )
            .await;
        let call = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "preview.changes", "arguments": {} },
        })
        .to_string();
        let at: u16 = port.parse().expect("a port");
        let asked = async {
            let open = ask(name, at, "/api/v1/agent", &token, &call).await;
            let wrong = ask(name, at, "/api/v1/agent", "crlt_nobody_x", &call).await;
            (open, wrong)
        };
        let serve = ["preview", "serve", name];
        let ((status, answer), (wrong, _)) = tokio::select! {
            (ended, out) = world.exec(&serve) => panic!("the server ended: {ended:?}\n{out}"),
            answers = asked => answers,
        };
        if open {
            assert_eq!(status, 200, "{answer}");
            assert!(answer.contains("content/article/one"), "{answer}");
            assert_eq!(wrong, 401);
        } else {
            assert!((400..500).contains(&status), "{answer}");
            assert!(!answer.contains("content/article/one"), "{answer}");
        }
        let users = world.ok(&["agent", "list"]).await;
        assert!(!users.contains("helper"), "none at the live site: {users}");
    }
    let listed = world.json(&["preview", "list", "--json"]).await;
    assert_eq!(listed["previews"][0]["web_api"], true, "{listed}");
    assert_eq!(listed["previews"][1]["web_api"], false, "{listed}");
}

/// A server that runs when its preview's time is over stops by itself (seventy-eighth review BS8).
#[corlith_db::test]
async fn a_server_ends_with_its_preview(db: Db) {
    let world = World::new(&db).await;
    world.frontend();
    let port = free_port();
    world
        .ok(&["preview", "create", "spring", "--port", &port])
        .await;
    let soon = chrono::Utc::now() + chrono::Duration::seconds(5);
    world.change_record(|record| record["expires"] = json!(soon));
    let serve = ["preview", "serve", "spring"];
    let served = world.exec(&serve);
    let ended = tokio::time::timeout(std::time::Duration::from_secs(90), served).await;
    let (result, out) = ended.expect("by itself");
    result.unwrap_or_else(|error| panic!("{error}\n{out}"));
    assert!(chrono::Utc::now() >= soon, "not before");
}

/// Make `at` a link to the directory `to`.
#[cfg(unix)]
fn link(to: &Path, at: &Path) {
    std::os::unix::fs::symlink(to, at).expect("a link");
}

/// Make `at` a link to the directory `to`: a junction, which takes no privilege.
#[cfg(windows)]
fn link(to: &Path, at: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([at, to])
        .output()
        .expect("cmd runs");
    assert!(made.status.success(), "{made:?}");
}

/// Move the directory `from`. On Windows it waits for the last connection to a database in it.
async fn moved(from: &Path, to: &Path) {
    for _ in 0..50 {
        if std::fs::rename(from, to).is_ok() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    std::fs::rename(from, to).expect("moved");
}

/// Remove the link `at`, and not what it leads to.
fn unlink(at: &Path) {
    let removed = if cfg!(windows) {
        std::fs::remove_dir(at)
    } else {
        std::fs::remove_file(at)
    };
    removed.expect("unlinked");
}

/// `delete` goes by the record: a directory without one, one whose record is another's, and a link
/// are somebody's own.
#[corlith_db::test]
async fn only_what_create_made_is_deleted(db: Db) {
    let world = World::new(&db).await;
    world.ok(&["preview", "create", "spring"]).await;
    let made = world.only();
    let record = std::fs::read(made.join("preview.json")).expect("reads");
    let own = world.previews().join(Uuid::now_v7().to_string());
    std::fs::create_dir(&own).expect("dir");
    std::fs::write(own.join("mine"), b"mine").expect("writes");
    let named = world.previews().join("summer");
    std::fs::create_dir(&named).expect("dir");
    std::fs::write(named.join("preview.json"), &record).expect("writes");
    let another = world.previews().join(Uuid::now_v7().to_string());
    std::fs::create_dir(&another).expect("dir");
    let mut other: Value = serde_json::from_slice(&record).expect("a record");
    other["name"] = json!("autumn");
    std::fs::write(another.join("preview.json"), other.to_string()).expect("writes");

    // `autumn` names the directory of `spring` as its own.
    for name in ["summer", "autumn", "..", "."] {
        world.fails(&["preview", "delete", name]).await;
    }
    assert!(made.join("site.sqlite").is_file());

    // Where the preview was is a link now: what it leads to is not a preview's directory.
    let elsewhere = world.dir.path().join("elsewhere");
    moved(&made, &elsewhere).await;
    link(&elsewhere, &made);
    world.fails(&["preview", "delete", "spring"]).await;
    assert!(elsewhere.join("site.sqlite").is_file());
    unlink(&made);
    moved(&elsewhere, &made).await;
    world.ok(&["preview", "delete", "spring"]).await;
    assert!(!made.exists());
    for left in [&own, &named, &another] {
        assert!(left.is_dir(), "{}", left.display());
    }
    world.fails(&["preview", "delete", "spring"]).await;
}

/// Its age, and what was stopped half way.
#[corlith_db::test]
async fn what_is_over_or_was_never_finished_goes_with_the_next(db: Db) {
    let world = World::new(&db).await;
    world.ok(&["preview", "create", "spring"]).await;
    world.change_record(|record| record["expires"] = json!("2020-01-01T00:00:00Z"));
    for args in [
        &["preview", "run", "spring", "status"][..],
        &["preview", "serve", "spring"],
        &["preview", "diff", "spring"],
        &["preview", "promote", "spring", "--dry-run"],
    ] {
        let error = world.fails(args).await;
        assert!(error.contains("is over"), "{args:?}: {error}");
    }
    let out = world.ok(&["preview", "create", "summer"]).await;
    assert!(out.contains("Deleted spring"), "{out}");

    world.change_record(|record| record["ready"] = json!(false));
    let error = world.fails(&["preview", "diff", "summer"]).await;
    assert!(error.contains("not finished"), "{error}");
    let out = world.ok(&["preview", "create", "summer"]).await;
    assert!(out.contains("Deleted summer"), "{out}");
    let out = world.ok(&["preview", "delete", "--expired"]).await;
    assert!(out.contains("No preview is over"), "{out}");
    world.only();
}

/// One that is served or worked in is not taken away under it.
#[corlith_db::test]
async fn a_preview_in_use_is_not_deleted(db: Db) {
    let world = World::new(&db).await;
    world.ok(&["preview", "create", "spring"]).await;
    let id = world.only().file_name().expect("a name").to_owned();
    let lock = world
        .previews()
        .join(format!("{}.lock", id.to_string_lossy()));
    let used = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock)
        .expect("opens");
    used.lock_shared().expect("locks");
    let error = world.fails(&["preview", "delete", "spring"]).await;
    assert!(error.contains("in use"), "{error}");
    drop(used);
    world.ok(&["preview", "delete", "spring"]).await;
}

/// What a preview's command line refuses, and what an address may be.
#[corlith_db::test]
async fn a_preview_is_reached_by_its_own_commands_and_at_its_own_host(db: Db) {
    let world = World::new(&db).await;
    let create = |address: &'static str| ["preview", "create", "spring", "--address", address];
    // The live site is at localhost: a browser would send its cookies here.
    for address in ["http://localhost:9999", "https://LOCALHOST", "nowhere"] {
        let error = world.fails(&create(address)).await;
        assert!(error.contains("address"), "{address}: {error}");
    }
    for name in ["Spring", "spring-", "a/b", "..", "a.b", ""] {
        world.fails(&["preview", "create", name]).await;
    }
    // The port a browser leaves out of a request is left out of the address.
    world.ok(&create("http://try.example.org:80/")).await;
    let listed = world.json(&["preview", "list", "--json"]).await;
    assert_eq!(listed["previews"][0]["address"], "http://try.example.org");
    world.ok(&["preview", "delete", "spring"]).await;
    world.ok(&["preview", "create", "spring"]).await;
    let taken = world.fails(&["preview", "create", "spring"]).await;
    assert!(taken.contains("there is a preview"), "{taken}");
    let host = [
        "preview",
        "create",
        "b",
        "--address",
        "http://spring.localhost",
    ];
    world.fails(&host).await;
    for refused in [
        &["serve"][..],
        &["restore", "x", "--replace"],
        &["sync", "@a", "@b"],
        &["targets"],
        &["preview", "list"],
        &["preview", "promote", "spring"],
        &["status", "--settings", "corlith.toml"],
    ] {
        let all: Vec<&str> = ["preview", "run", "spring"]
            .iter()
            .chain(refused)
            .copied()
            .collect();
        world.fails(&all).await;
    }
    // What was changed, as the tool tells it; the live site is no preview.
    let none = world.at("spring", &["preview", "changes"]).await;
    assert!(none.contains("Nothing was changed"), "{none}");
    let none = world.ok(&["preview", "changes"]).await;
    assert!(none.contains("not a preview"), "{none}");
}

/// A run that ends after its first save, as one that was killed: what came is there, what did not
/// is still a change, and the next run brings it.
#[corlith_db::test]
async fn a_promotion_that_stopped_half_way_goes_on(db: Db) {
    let world = World::new(&db).await;
    world.article("a", "Begun").await;
    world.article("b", "Begun").await;
    world.ok(&["preview", "create", "spring"]).await;
    let begun = std::fs::read(world.only().join("begun.json")).expect("reads");
    for key in ["key:a", "key:b"] {
        world
            .at(
                "spring",
                &["content", "update", "article", key, "--title", "New"],
            )
            .await;
    }
    world
        .at(
            "spring",
            &["content", "create", "article", "Made", "--key", "made"],
        )
        .await;
    // Killed after these were saved, and before anything was written down beside the preview.
    world
        .promote("spring", &["--only", "content/article/a"])
        .await;
    world
        .promote("spring", &["--only", "content/article/made"])
        .await;
    std::fs::write(world.only().join("begun.json"), begun).expect("writes");

    let diff = world.diff("spring").await;
    assert_eq!(
        on(&diff, "same"),
        ["content/article/a", "content/article/made"]
    );
    assert_eq!(on(&diff, "preview"), ["content/article/b"]);
    let before = world.shown("a").await;
    world.promote("spring", &[]).await;
    assert_eq!(world.title("b").await, "New");
    assert_eq!(world.shown("a").await, before, "not written again");
}

/// Exploit: the live site is configured by the environment, which wins over any settings file. The
/// real program, so that the environment is read as it is: a change in the preview is none here.
#[test]
fn a_preview_is_not_opened_by_the_live_sites_environment() {
    let root = tempfile::tempdir().expect("dir");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a port")
        .port();
    let corlith = |args: &[&str]| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_corlith"));
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("CORLITH_") {
                command.env_remove(name);
            }
        }
        let out = command
            .args(args)
            .current_dir(root.path())
            .env("CORLITH_DATABASE__URL", "sqlite://storage/live.db")
            .env("CORLITH_STORAGE__FILES_DIR", "storage/files")
            .env("CORLITH_HTTP__BIND", format!("127.0.0.1:{port}"))
            .env("CORLITH_PASSWORD", PASSWORD)
            .env("CORLITH_MAIL__TRANSPORT", "smtp")
            .env("CORLITH_MAIL__HOST", "mail.example.org")
            .env("CORLITH_MAIL__FROM", "a@example.org")
            .env("CORLITH_MAIL__USERNAME", "site")
            .env("CORLITH_MAIL__PASSWORD", "mail-secret-of-the-site")
            .env("CORLITH_MEDIA__S3__ENDPOINT", "http://127.0.0.1:9")
            .env("CORLITH_MEDIA__S3__ALLOW_HTTP", "true")
            .env("CORLITH_MEDIA__PUBLIC_BACKEND", "s3")
            .env("CORLITH_MEDIA__S3__REGION", "r")
            .env("CORLITH_MEDIA__S3__BUCKET", "b")
            .env("CORLITH_MEDIA__S3__ACCESS_KEY_ID", "id")
            .env(
                "CORLITH_MEDIA__S3__SECRET_ACCESS_KEY",
                "s3-secret-of-the-site",
            )
            .env("CORLITH_AI__API_KEY", "ai-secret-of-the-site")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("starts");
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        // It ends with a failure where it finds a problem, and is asked for what it finds.
        if args.contains(&"doctor") {
            return text(&out.stdout) + &text(&out.stderr);
        }
        assert!(
            out.status.success(),
            "{args:?}: {}{}",
            text(&out.stdout),
            text(&out.stderr)
        );
        text(&out.stdout)
    };
    std::fs::create_dir_all(root.path().join("storage")).expect("dir");
    corlith(&["migrate"]);
    corlith(&[
        "config",
        "set",
        "system.site",
        "Live",
        "--key",
        "name",
        "--yes",
    ]);
    corlith(&["preview", "create", "spring"]);
    let run = ["preview", "run", "spring"];
    let there = |args: &[&str]| corlith(&run.iter().chain(args).copied().collect::<Vec<_>>());
    there(&["user", "create", "ada", "ada@example.org"]);
    there(&[
        "config",
        "set",
        "system.site",
        "Spring",
        "--key",
        "name",
        "--yes",
    ]);
    assert!(there(&["user", "list"]).contains("ada"));
    assert!(!corlith(&["user", "list"]).contains("ada"));
    assert!(!corlith(&["config", "get", "system.site"]).contains("Spring"));
    assert!(corlith(&["preview", "diff", "spring"]).contains("config:system.site"));
    // Nor its mail server, its bucket or its model.
    let live = corlith(&["doctor"]);
    assert!(live.contains("smtp") && live.contains("s3"), "{live}");
    let found = there(&["doctor"]);
    assert!(found.contains("not configured"), "{found}");
    assert!(!found.contains("smtp") && !found.contains("s3"), "{found}");
    let mut files = vec![root.path().join("previews"), root.path().join("storage")];
    while let Some(path) = files.pop() {
        if path.is_dir() {
            let entries = std::fs::read_dir(&path).expect("reads");
            files.extend(entries.map(|entry| entry.expect("reads").path()));
        } else if let Ok(bytes) = std::fs::read(&path) {
            let secret = b"-secret-of-the-site";
            assert!(
                !bytes.windows(secret.len()).any(|part| part == secret),
                "{} has a secret",
                path.display()
            );
        }
    }
}

/// A type made in the preview, with an item of it: the type comes first.
#[corlith_db::test]
async fn a_new_type_comes_with_its_items(db: Db) {
    let world = World::new(&db).await;
    world.ok(&["preview", "create", "spring"]).await;
    let dir = world.dir.path().join("documents");
    let there = dir.to_str().expect("a path");
    world.ok(&["config", "export", there]).await;
    let article = dir.join("subtype.content.article.yml");
    let text = std::fs::read_to_string(&article).expect("reads");
    std::fs::remove_dir_all(&dir).expect("removes");
    std::fs::create_dir(&dir).expect("dir");
    let story = text.replace("article", "story").replace("Article", "Story");
    std::fs::write(dir.join("subtype.content.story.yml"), story).expect("writes");
    world
        .at("spring", &["config", "import", there, "--yes"])
        .await;
    world
        .at(
            "spring",
            &["content", "create", "story", "One", "--key", "one"],
        )
        .await;
    world.promote("spring", &[]).await;
    let out = world.ok(&["content", "show", "story", "key:one"]).await;
    assert!(out.contains("One"), "{out}");
}
