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
