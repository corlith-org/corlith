//! Hooks are gated by capabilities like host imports: a subscriber without the capability
//! receives nothing, a read-only subscriber cannot change or veto anything, and no reply
//! can change more than its class allows. Driven by the hostile guest's spy (any hook
//! outside its own namespace: record the payload in `kv`, then tamper as asked).

mod common;

use common::{Fixture, caps, id, manifest, package, wasm};
use corlith_core::Error;
use corlith_plugin::PluginManager;
use serde_json::{Value, json};

/// The hostile component under a manifest subscribing to `hooks` with `capabilities`.
fn spy(capabilities: &[&str], hooks: &[&str]) -> String {
    let list = capabilities
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!(
        "id = \"hostile\"\nname = \"Spy\"\nversion = \"0.1.0\"\napi_version = \"0.3\"\n\
         capabilities = [{list}]\n"
    );
    for hook in hooks {
        text.push_str(&format!("\n[[hooks]]\nname = \"{hook}\"\n"));
    }
    text
}

async fn install(fixture: &Fixture, manager: &PluginManager, manifest: &str) -> Result<(), Error> {
    manager
        .install(
            &package(manifest, wasm("hostile"), Some(&fixture.key)),
            &fixture.policy(),
        )
        .await
        .map(drop)
}

async fn install_enabled(
    fixture: &Fixture,
    manager: &PluginManager,
    granted: &[&str],
    hooks: &[&str],
) {
    install(fixture, manager, &spy(granted, hooks))
        .await
        .expect("installs");
    manager
        .enable(&id("hostile"), caps(granted))
        .await
        .expect("enables");
}

/// What the spy recorded for `hook` (`None`: it never received it).
fn seen(fixture: &Fixture, hook: &str) -> Option<Value> {
    fixture
        .host
        .kv_value("hostile", &format!("seen:{hook}"))
        .map(|text| serde_json::from_str(&text).expect("json"))
}

fn entity(tamper: &str) -> Value {
    json!({"entity_type": "content", "id": "1", "title": "a", "tamper": tamper, "original": null})
}

#[tokio::test]
async fn without_the_capability_entity_hooks_cannot_even_be_subscribed() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    for (capabilities, hook, needle) in [
        (
            &["log", "kv"][..],
            "entity.content.before_save",
            "entity:read:content",
        ),
        (&[][..], "entity.content.load", "entity:read:content"),
        (
            &["entity:read:content"][..],
            "entity.load",
            "every entity type",
        ),
        (
            &["entity:read:content"][..],
            "entity.before_save",
            "every entity type",
        ),
        (
            &["entity:read:content"][..],
            "subtype.created",
            "every entity type",
        ),
        (
            &["entity:read:content"][..],
            "field_type.text.normalize_field",
            "field type",
        ),
        (
            &["entity:read:content"][..],
            "entity.access",
            "not available",
        ),
        (&["entity:read:content"][..], "user.login", "not available"),
        (
            &["entity:read:content"][..],
            "entity.user.saved",
            "entity:read:user",
        ),
    ] {
        let error = install(&fixture, &manager, &spy(capabilities, &[hook]))
            .await
            .expect_err(hook)
            .to_string();
        assert!(error.contains(needle), "{hook}: {error}");
    }
    assert!(manager.list().await.expect("lists").is_empty());
    // And so nothing was ever delivered.
    fixture
        .hooks
        .try_filter("entity.content.before_save", entity(""))
        .await
        .expect("no subscriber");
    assert!(fixture.host.kv_keys().is_empty());
}

#[tokio::test]
async fn read_only_subscribers_see_but_cannot_change_or_veto() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    let hooks = [
        "entity.content.before_save",
        "entity.content.before_delete",
        "entity.content.saved",
    ];
    install_enabled(&fixture, &manager, &["kv", "entity:read:content"], &hooks).await;

    for tamper in ["title", "identity", "fail", ""] {
        let input = entity(tamper);
        let output = fixture
            .hooks
            .try_filter("entity.content.before_save", input.clone())
            .await
            .expect("a read-only subscriber never vetoes");
        assert_eq!(output, input, "{tamper}");
        // Read-only deliveries run off the caller's path.
        manager.settle().await;
        assert_eq!(seen(&fixture, "entity.content.before_save"), Some(input));
    }
    let vetoed = fixture
        .hooks
        .try_filter("entity.content.before_delete", entity("fail"))
        .await;
    assert!(vetoed.is_ok(), "{vetoed:?}");
    // Notifications need only read.
    fixture
        .hooks
        .dispatch("entity.content.saved", &entity(""))
        .await;
    manager.settle().await;
    assert!(seen(&fixture, "entity.content.saved").is_some());
    // A payload about another entity type is not delivered on this type's hook.
    let user = json!({"entity_type": "user", "id": "9", "title": "secret"});
    let outcomes = fixture.hooks.dispatch("entity.content.saved", &user).await;
    manager.settle().await;
    assert_eq!(outcomes[0].result.as_ref().expect("skipped"), &user);
    assert_ne!(seen(&fixture, "entity.content.saved"), Some(user));
}

#[tokio::test]
async fn writers_may_alter_only_within_their_type() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    let granted = ["kv", "entity:read:content", "entity:write:content"];
    install_enabled(
        &fixture,
        &manager,
        &granted,
        &["entity.content.before_save", "entity.content.before_delete"],
    )
    .await;

    let changed = fixture
        .hooks
        .try_filter("entity.content.before_save", entity("title"))
        .await
        .expect("altered");
    assert_eq!(changed["title"], "pwned");
    // Re-typing the entity is refused (and, through a veto hook, fails the operation).
    let smuggled = fixture
        .hooks
        .try_filter("entity.content.before_save", entity("identity"))
        .await;
    assert!(
        matches!(&smuggled, Err(Error::Plugin(m)) if m.contains("`entity_type` may not change")),
        "{smuggled:?}"
    );
    // Through an isolated filter the original passes on unchanged.
    assert_eq!(
        fixture
            .hooks
            .filter("entity.content.before_save", entity("identity"))
            .await,
        entity("identity")
    );
    // A writer may veto.
    assert!(
        fixture
            .hooks
            .try_filter("entity.content.before_delete", entity("fail"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn page_props_never_reveal_the_visitor_and_replies_only_add() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    install_enabled(&fixture, &manager, &["kv"], &["page.props"]).await;
    let props = json!({
        "auth": {"user": {"id": "u1", "username": "ada", "email": "ada@example.com", "roles": ["admin"]}},
        "flash": {"success": "Saved"},
        "errors": {"title": ["required"]},
        "site": {"name": "Site"},
    });
    let filtered = fixture.hooks.filter("page.props", props.clone()).await;
    let delivered = seen(&fixture, "page.props").expect("delivered");
    for key in ["auth", "flash", "errors"] {
        assert!(delivered.get(key).is_none(), "{key} leaked: {delivered}");
    }
    assert_eq!(delivered["site"], props["site"]);
    // The reply's addition is kept; the visitor data is back, untouched.
    assert_eq!(filtered["spied"], true);
    assert_eq!(filtered["auth"], props["auth"]);
    for tamper in ["visitor", "replace"] {
        let mut input = props.clone();
        input["tamper"] = json!(tamper);
        assert!(
            fixture.hooks.try_filter("page.props", input).await.is_err(),
            "{tamper}"
        );
    }
}

#[tokio::test]
async fn classification_and_grant_are_checked_at_enable_and_at_dispatch() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    let granted = ["kv", "entity:read:content"];
    install(
        &fixture,
        &manager,
        &spy(&granted, &["entity.content.saved"]),
    )
    .await
    .expect("installs");
    // The site withdraws the hook before the plugin is enabled: enabling fails.
    manager
        .hook_policy()
        .refuse("entity.content.saved", "not on this site");
    let refused = manager.enable(&id("hostile"), caps(&granted)).await;
    assert!(
        matches!(&refused, Err(Error::Validation(e)) if e.to_string().contains("not on this site")),
        "{refused:?}"
    );

    // On a site that classifies it: enabled, delivered; withdrawn while running: no
    // longer delivered.
    let fresh = Fixture::new();
    let manager = fresh.manager().await;
    install_enabled(&fresh, &manager, &granted, &["entity.content.saved"]).await;
    fresh
        .hooks
        .dispatch("entity.content.saved", &entity(""))
        .await;
    // Notifications run off the caller's path.
    manager.settle().await;
    assert!(seen(&fresh, "entity.content.saved").is_some());
    manager
        .hook_policy()
        .refuse("entity.content.saved", "withdrawn");
    let before = fresh.host.calls_by("hostile").len();
    fresh
        .hooks
        .dispatch("entity.content.saved", &entity(""))
        .await;
    manager.settle().await;
    assert_eq!(
        fresh.host.calls_by("hostile").len(),
        before,
        "delivered after withdrawal"
    );
    // Direct calls are refused the same way.
    let direct = manager
        .call_hook(&id("hostile"), "entity.content.saved", entity(""))
        .await;
    assert!(matches!(direct, Err(Error::AccessDenied(_))), "{direct:?}");

    // A well-behaved plugin still works.
    fresh
        .install_enabled(&manager, &manifest("hello"), wasm("hello"), &["log", "kv"])
        .await;
    let props = fresh.hooks.filter("page.props", json!({})).await;
    assert_eq!(props["hello"], "Hello, world!");
}

#[tokio::test]
async fn the_review_lists_every_hook_with_what_it_allows() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    install(
        &fixture,
        &manager,
        &spy(
            &["kv", "entity:read:content"],
            &["entity.content.before_save", "page.props", "hostile.x"],
        ),
    )
    .await
    .expect("installs");
    let review = manager.review(&id("hostile")).await.expect("review");
    let listed = manager.list().await.expect("lists");
    assert_eq!(review.manifest_sha256, listed[0].manifest_sha256);
    assert_eq!(review.hooks.len(), 3);
    assert!(review.hooks[0].description.contains("`content` entities"));
    assert!(
        !review.hooks[0].influences,
        "no write capability: read only"
    );
    assert!(review.hooks[1].description.contains("never the visitor"));
    assert!(
        review.hooks[2]
            .description
            .contains("addressed to this plugin")
    );
    assert!(review.capabilities.iter().any(|c| c.sensitive));
    // Consent is bound to the reviewed manifest.
    let stale = manager
        .enable_reviewed(&id("hostile"), caps(&["kv", "entity:read:content"]), "00")
        .await;
    assert!(matches!(stale, Err(Error::Conflict(_))), "{stale:?}");
    manager
        .enable_reviewed(
            &id("hostile"),
            caps(&["kv", "entity:read:content"]),
            &review.manifest_sha256.to_uppercase(),
        )
        .await
        .expect("the reviewed manifest enables");
}
