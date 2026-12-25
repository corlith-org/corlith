//! More than one model provider (ARCHITECTURE "The data policy"): each assistant asks the one
//! chosen for it under that provider's own policy, another choice does not loosen what an earlier
//! conversation holds, and no key is in what the site says of its providers.

use std::sync::Arc;

use corlith_ai::testing::{MockProvider, text_reply, tool_call};
use corlith_core::Settings;
use corlith_core::settings::DataClass;
use corlith_db::Db;
use corlith_kernel::site_assistant::{self, Shown};
use corlith_kernel::tools::{Invoker, OperatorKey};
use corlith_kernel::{App, AppBuilder, doctor};
use serde_json::{Value, json};

const KEY: &str = "key-that-nobody-may-read";

/// `ours` may be sent the configuration, `theirs` published content and `silent` has no list.
fn providers(settings: &mut Settings, site_assistant: &str) {
    settings.ai.site_assistant = true;
    settings.ai.site_assistant_provider = Some(site_assistant.to_owned());
    // What `[ai]` itself allows does not count for a named one.
    settings.ai.data.outside = DataClass::ALL.to_vec();
    settings.ai.data.self_hosted = DataClass::ALL.to_vec();
    let named = |data: Option<Value>| {
        let mut described = json!({
            "provider": "openai_compatible",
            "base_url": "http://127.0.0.1:9/v1",
            "model": "m",
            "api_key": KEY,
        });
        if let Some(data) = data {
            described["data"] = data;
        }
        serde_json::from_value(described).expect("a provider")
    };
    let both = json!(["configuration", "published_content"]);
    settings.ai.providers = [
        ("ours".to_owned(), named(Some(both))),
        (
            "theirs".to_owned(),
            named(Some(json!(["published_content"]))),
        ),
        ("silent".to_owned(), named(None)),
    ]
    .into();
}

async fn app(db: Db, model: &Arc<MockProvider>, site_assistant: &'static str) -> App {
    AppBuilder::testing(db)
        .settings(move |settings| providers(settings, site_assistant))
        .model_provider(model.clone())
        .build()
        .await
        .expect("builds")
}

async fn ask(app: &App, message: &str) -> corlith_core::Result<Shown> {
    let operator = Invoker::operator(&OperatorKey::testing());
    site_assistant::ask(app.context(), &operator, message, &mut |_| {}).await
}

fn offered(model: &MockProvider) -> Vec<String> {
    let request = model.requests().pop().expect("asked");
    request.tools.into_iter().map(|tool| tool.name).collect()
}

/// What the site assistant reads and says goes by the list of the provider chosen for it. A
/// conversation that holds the configuration does not go to one that may not have it, once the
/// administrator has chosen that one; begun again, it goes.
#[corlith_db::test]
async fn a_conversation_does_not_follow_to_a_provider_with_another_policy(db: Db) {
    let model = Arc::new(MockProvider::new());
    let ours = app(db.clone(), &model, "ours").await;
    model.push(Ok(tool_call("menu_list", json!({}))));
    model.push(Ok(text_reply("There is a menu.")));
    let shown = ask(&ours, "Which menus are there?")
        .await
        .expect("answered");
    assert_eq!(
        shown.withheld,
        [DataClass::UnpublishedContent, DataClass::PersonalData]
    );
    assert!(offered(&model).contains(&"menu_list".to_owned()));

    for other in ["theirs", "silent"] {
        let there = app(db.clone(), &model, other).await;
        let asked = model.requests().len();
        // Nothing is sent, so the turn ends with a note or an error that names the setting.
        let said = match ask(&there, "And now?").await {
            Ok(shown) => shown.note.unwrap_or_default(),
            Err(error) => error.to_string(),
        };
        let setting = format!("ai.providers.{other}.data");
        assert!(said.contains(&setting), "{said}");
        assert_eq!(model.requests().len(), asked, "nothing is sent");
    }

    let silent = app(db, &model, "silent").await;
    let operator = Invoker::operator(&OperatorKey::testing());
    site_assistant::clear(silent.context(), &operator)
        .await
        .expect("begun again");
    model.push(Ok(text_reply("Hello.")));
    let shown = ask(&silent, "Hello").await.expect("holds nothing");
    assert_eq!(shown.withheld.len(), 4);
    let tools = offered(&model);
    let reads = ["menu_list", "content_describe", "content_list"];
    assert!(
        !tools.iter().any(|tool| reads.contains(&tool.as_str())),
        "{tools:?}"
    );
}

/// A chosen provider without its key leaves its assistant off and the other as it was, though
/// `[ai]` itself could answer; the doctor says what is missing. No key is said anywhere.
#[corlith_db::test]
async fn an_assistant_without_its_provider_is_off_and_the_doctor_says_so(db: Db) {
    let app = AppBuilder::testing(db)
        .settings(|settings| {
            providers(settings, "keyless");
            settings.ai.api_key = Some(KEY.into());
            settings.ai.providers.insert(
                "keyless".to_owned(),
                serde_json::from_value(json!({ "provider": "anthropic" })).expect("a provider"),
            );
            settings.ai.plugin_assistant_provider = Some("ours".to_owned());
        })
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    assert!(ctx.site_assistant.is_none(), "nobody stands in");
    assert!(ctx.assistant.is_some());
    let checks = doctor::examine(ctx).await;
    let said = serde_json::to_string(&checks).expect("json");
    assert!(said.contains("ai.providers.keyless.api_key"), "{said}");
    assert!(said.contains("plugin_assistant asks ours"), "{said}");
    let policies = corlith_kernel::governance::agents::data_policies(ctx);
    for shown in [
        said,
        format!("{policies:?}"),
        format!("{:?}", ctx.settings),
        serde_json::to_string(&ctx.settings).expect("json"),
    ] {
        assert!(!shown.contains(KEY), "{shown}");
    }
}
