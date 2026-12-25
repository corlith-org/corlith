//! `corlith assist`: the plan is printed as the site describes it, and nothing but a typed `yes`
//! carries it out. What the assistant may do is the kernel's (`tests/site_assistant.rs`).

use std::path::Path;
use std::sync::Arc;

use clap::Parser;
use corlith_ai::testing::{MockProvider, text_reply, tool_call};
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Error, Result, Settings};
use corlith_db::Db;
use serde_json::json;

fn environment(db: &Db, dir: &Path, model: &Arc<MockProvider>) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = dir.join("plugins");
    settings.assets.build_dir = dir.join("build");
    settings.ai.site_assistant = true;
    Environment {
        settings,
        db: Some(db.clone()),
        provider: Some(model.clone()),
        ..Environment::default()
    }
}

async fn exec(env: &Environment, args: &[&str], typed: &str) -> (String, Result<()>) {
    let cli = Cli::try_parse_from(["corlith"].iter().chain(args)).expect("parses");
    let mut out = Vec::new();
    let mut input = typed.as_bytes();
    let mut io = Io {
        out: &mut out,
        input: &mut input,
    };
    let operator = corlith_kernel::tools::OperatorKey::testing();
    let ran = corlith_cli::run(cli.command, env, &mut io, &operator).await;
    (String::from_utf8(out).expect("utf-8 output"), ran)
}

#[corlith_db::test]
async fn a_plan_runs_only_when_yes_is_typed(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let model = Arc::new(MockProvider::new());
    let env = environment(&db, dir.path(), &model);
    model.push(Ok(tool_call(
        "type_create",
        json!({ "name": "event", "label": "Event\u{1b}[2J", "new_fields": [
            { "name": "date", "label": "Date", "field_type": "datetime" }
        ] }),
    )));
    model.push(Ok(tool_call(
        "menu_add",
        json!({ "menu": "main", "id": "events", "title": "Events", "path": "/events" }),
    )));
    model.push(Ok(text_reply("1. Create nothing [content.list]")));
    let (out, ran) = exec(&env, &["assist", "Events, please"], "no\n").await;
    ran.expect("shown");
    assert!(out.contains("[type.create]"), "{out}");
    assert!(out.contains("new_fields.1.name: date"), "{out}");
    assert!(!out.contains('\u{1b}'), "{out}");
    // The model's words cannot pass for a step.
    assert!(out.contains("  | 1. Create nothing"), "{out}");
    assert!(out.contains("Nothing was done"), "{out}");
    let (types, _) = exec(&env, &["content", "types"], "").await;
    assert!(!types.contains("event"), "{types}");

    let (out, ran) = exec(&env, &["assist", "--remove", "1"], "").await;
    ran.expect("changed");
    assert!(!out.contains("[type.create]"), "{out}");
    let (out, ran) = exec(&env, &["assist"], "yes\n").await;
    ran.expect("carried out");
    assert!(
        out.contains("(main): done") || out.contains("main: done"),
        "{out}"
    );
    let (links, _) = exec(&env, &["menu", "list"], "").await;
    assert!(links.contains("Events"), "{links}");
    let (out, ran) = exec(&env, &["assist", "--new"], "yes\n").await;
    ran.expect("begun again");
    assert!(out.contains("There is no plan."), "{out}");
}

#[corlith_db::test]
async fn it_is_not_there_unless_it_is_turned_on(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let model = Arc::new(MockProvider::new());
    let mut env = environment(&db, dir.path(), &model);
    env.settings.ai.site_assistant = false;
    let (_, ran) = exec(&env, &["assist", "Events"], "").await;
    assert!(matches!(ran, Err(Error::NotFound(_))), "{ran:?}");
    assert!(model.requests().is_empty());
}

/// The commands of the new tools: a list of objects is one option each.
#[corlith_db::test]
async fn a_type_and_a_listing_are_made_from_the_command_line(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let env = environment(&db, dir.path(), &Arc::new(MockProvider::new()));
    let date = r#"{"name": "date", "label": "Date", "field_type": "datetime"}"#;
    let place = r#"{"name": "place", "label": "Place", "field_type": "text"}"#;
    let (_, ran) = exec(
        &env,
        &["type", "create", "event", "Event", "--field", date],
        "",
    )
    .await;
    ran.expect("made");
    let (out, ran) = exec(&env, &["type", "add-field", "event", "--field", place], "").await;
    ran.expect("given a field");
    assert!(out.contains("place (text): Place"), "{out}");
    let upcoming = r#"{"on": "field", "field": "date", "op": "upcoming"}"#;
    let listing = [
        "listing",
        "create",
        "coming",
        "Coming",
        "--type",
        "event",
        "--condition",
        upcoming,
        "--path",
        "/events",
    ];
    let (_, ran) = exec(&env, &listing, "").await;
    ran.expect("made");
    let (out, _) = exec(&env, &["listing", "list"], "").await;
    assert!(out.contains("coming (Coming): event /events"), "{out}");
    let (_, ran) = exec(&env, &["type", "create", "x", "X", "--field", "date"], "").await;
    assert!(matches!(ran, Err(Error::Validation(_))), "{ran:?}");
}

/// A step is moved and edited by its number, a value by the name that the plan prints; and one that
/// destroys something asks for its own number before the `yes`.
#[corlith_db::test]
async fn a_step_is_moved_edited_and_confirmed_by_its_number(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let model = Arc::new(MockProvider::new());
    let env = environment(&db, dir.path(), &model);
    let body = r#"{"name": "body", "label": "Body", "field_type": "text"}"#;
    let made = ["type", "create", "note", "Note", "--field", body];
    exec(&env, &made, "").await.1.expect("made");
    let values = r#"{"body": "kept"}"#;
    let create = ["content", "create", "note", "One", "--values", values];
    exec(&env, &create, "").await.1.expect("made");

    model.push(Ok(tool_call(
        "menu_add",
        json!({ "menu": "main", "id": "notes", "title": "Notes", "path": "/notes" }),
    )));
    model.push(Ok(tool_call(
        "type_remove_field",
        json!({ "type": "note", "field": "body" }),
    )));
    model.push(Ok(text_reply("Two steps.")));
    let (out, ran) = exec(&env, &["assist", "No text"], "yes\nyes\n").await;
    ran.expect("shown");
    assert!(
        out.contains("DESTROYS: This destroys content: one item"),
        "{out}"
    );
    assert!(
        out.contains("Nothing was done"),
        "a yes is not its number: {out}"
    );
    let (out, ran) = exec(&env, &["assist"], "2\n\n").await;
    ran.expect("shown");
    assert!(
        out.contains("Nothing was done"),
        "the number is no yes: {out}"
    );

    let (out, ran) = exec(&env, &["assist", "--move", "2", "--to", "1"], "").await;
    ran.expect("moved");
    let at = |text: &str| out.find(text).unwrap_or_else(|| panic!("{text}: {out}"));
    assert!(at("[type.remove_field]") < at("[menu.add]"), "{out}");
    let edit = ["assist", "--edit", "2", "--set", "title=All = notes"];
    let (out, ran) = exec(&env, &edit, "").await;
    ran.expect("edited");
    assert!(out.contains("title: All = notes"), "{out}");
    for wrong in ["colour=red", "title"] {
        let (_, ran) = exec(&env, &["assist", "--edit", "2", "--set", wrong], "").await;
        assert!(matches!(ran, Err(Error::Validation(_))), "{wrong}: {ran:?}");
    }
    let (out, ran) = exec(&env, &["assist"], "1\nyes\n").await;
    ran.expect("carried out");
    let (links, _) = exec(&env, &["menu", "list"], "").await;
    assert!(links.contains("All = notes"), "{out} {links}");
    let gone = ["type", "remove-field", "note", "body", "--dry-run"];
    let (_, ran) = exec(&env, &gone, "").await;
    assert!(matches!(ran, Err(Error::NotFound(_))), "{ran:?}");
}

const KEY: &str = "key-that-nobody-may-read";

/// Two named providers: `local`, which the site assistant asks, and `spare`, which has no key.
fn two_providers(env: &mut Environment) {
    let ai = &mut env.settings.ai;
    ai.api_key = Some(KEY.into());
    ai.site_assistant_provider = Some("local".to_owned());
    for (name, described) in [
        (
            "local",
            json!({
                "provider": "openai_compatible",
                "base_url": "http://127.0.0.1:9/v1",
                "model": "m",
                "api_key": KEY,
                "data": ["configuration"],
            }),
        ),
        ("spare", json!({ "provider": "anthropic" })),
    ] {
        let described = serde_json::from_value(described).expect("a provider");
        ai.providers.insert(name.to_owned(), described);
    }
}

/// `agent policy` shows every provider with its own list and who asks it, and no key.
#[corlith_db::test]
async fn the_policy_of_every_provider_is_shown_without_its_key(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let mut env = environment(&db, dir.path(), &Arc::new(MockProvider::new()));
    let (alone, ran) = exec(&env, &["agent", "policy"], "").await;
    ran.expect("shown");
    assert!(alone.contains("ai.data.outside"), "{alone}");
    assert!(!alone.contains("Asked by"), "{alone}");

    two_providers(&mut env);
    let (out, ran) = exec(&env, &["agent", "policy"], "").await;
    ran.expect("shown");
    let parts: Vec<&str> = out.split("Provider: ").collect();
    let [_, own, local, spare] = parts[..] else {
        panic!("three providers: {out}");
    };
    assert!(own.contains("Asked by: plugin_assistant"), "{own}");
    assert!(own.contains("package_source: allowed"), "{own}");
    assert!(local.contains("Asked by: site_assistant"), "{local}");
    assert!(local.contains("ai.providers.local.data"), "{local}");
    assert!(local.contains("configuration: allowed"), "{local}");
    assert!(local.contains("published_content: denied"), "{local}");
    assert!(spare.contains("Asked by: nobody"), "{spare}");
    assert!(spare.contains("key is missing"), "{spare}");
    assert!(!spare.contains("allowed"), "{spare}");
    for asked in [
        &["agent", "policy", "--format", "json"][..],
        &["doctor"],
        &["status"],
    ] {
        let (out, _) = exec(&env, asked, "").await;
        assert!(!out.is_empty() && !out.contains(KEY), "{asked:?}: {out}");
    }
}

/// The commands for plugins ask the provider chosen for them. Without its key they say which
/// setting is missing, though the provider of `[ai]` itself has one.
#[tokio::test]
async fn a_command_without_its_provider_says_what_is_missing() {
    let mut env = Environment::default();
    two_providers(&mut env);
    let unknown = ["ai", "qualify", "--no-compile", "--provider", "nobody"];
    let (_, ran) = exec(&env, &unknown, "").await;
    let error = ran.expect_err("no such provider").to_string();
    assert!(error.contains("`nobody`"), "{error}");

    env.settings.ai.plugin_assistant_provider = Some("spare".to_owned());
    let draft = ["ai", "draft", "--instructions", "x", "--out", "never-made"];
    let spare = ["ai", "qualify", "--no-compile", "--provider", "spare"];
    for asked in [&draft[..], &spare[..], &spare[..3]] {
        let (_, ran) = exec(&env, asked, "").await;
        let error = ran.expect_err("no key").to_string();
        assert!(error.contains("ai.providers.spare.api_key"), "{error}");
        let variable = "CORLITH_AI__PROVIDERS__SPARE__API_KEY";
        assert!(error.contains(variable), "{error}");
    }
}

/// A provider can be described in the environment alone, its key among it, and a key that reads
/// like a number is refused without being repeated.
#[test]
fn a_named_provider_is_read_from_the_environment() {
    let dir = tempfile::tempdir().expect("dir");
    let run = |key: &str| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_corlith"))
            .args(["ai", "qualify", "--no-compile", "--provider", "local"])
            .current_dir(dir.path())
            .env(
                "CORLITH_AI__PROVIDERS__LOCAL__PROVIDER",
                "openai_compatible",
            )
            // Nothing listens there.
            .env(
                "CORLITH_AI__PROVIDERS__LOCAL__BASE_URL",
                "http://127.0.0.1:9/v1",
            )
            .env("CORLITH_AI__PROVIDERS__LOCAL__MODEL", "m")
            .env("CORLITH_AI__PROVIDERS__LOCAL__MAX_RETRIES", "0")
            .env("CORLITH_AI__PROVIDERS__LOCAL__TIMEOUT_SECS", "5")
            .env("CORLITH_AI__PROVIDERS__LOCAL__API_KEY", key)
            .output()
            .expect("runs");
        assert!(!output.status.success());
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    };
    let asked = run(KEY);
    assert!(asked.contains("could not connect"), "{asked}");
    assert!(!asked.contains(KEY), "{asked}");
    let refused = run("918273645");
    assert!(refused.contains("must be text"), "{refused}");
    assert!(!refused.contains("918273645"), "{refused}");
}
