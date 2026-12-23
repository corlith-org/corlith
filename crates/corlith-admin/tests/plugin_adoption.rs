//! The plugin crate's fourth-review interfaces through the admin interface and the kernel's
//! background work, end to end (kernel test constructor, `TestClient`): removed
//! restrictions acknowledged on approval, digest-bound confirmation of disabling,
//! recovery after a key revocation, the soak period and the probation rollback. Each
//! action goes through the authority gate and is audited.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use corlith_core::Identifier;
use corlith_core::settings::{InstallGateSetting, PluginSettings};
use corlith_db::Db;
use corlith_http::testing::{TestClient, TestResponse};
use corlith_kernel::governance::{Actor, AuditQuery, audit_log, maintain, plugins as gate};
use corlith_kernel::{App, AppContext};
use corlith_plugin::testing::{example_guest, examples_dir};
use corlith_plugin::{Capability, Limits, ManualClock, Package, generate_keypair};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};

const ACCESS: &str = "entity.content.access";
const GRANT: [&str; 3] = ["kv", "entity:read:content", "entity:write:content"];

fn guard() -> Identifier {
    name("guard")
}

/// A manifest for `guard` at `version` with the given hooks.
fn manifest(version: &str, api: &str, hooks: &[&str]) -> String {
    let mut text = format!(
        "id = \"guard\"\nname = \"Guard\"\nversion = \"{version}\"\napi_version = \"{api}\"\n\
         capabilities = [{}]\n",
        GRANT.map(|c| format!("\"{c}\"")).join(", ")
    );
    for hook in hooks {
        text.push_str(&format!("\n[[hooks]]\nname = \"{hook}\"\n"));
    }
    text
}

/// `manifest` with `guest`'s component, signed by `key` (at `published`, if given).
fn package(manifest: String, guest: &str, key: &SigningKey, published: Option<u64>) -> Vec<u8> {
    let component = example_guest(guest).unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    match published {
        Some(at) => package.sign_published(key, at),
        None => package.sign(key),
    }
    package.to_archive().expect("archive")
}

fn guard_v(version: &str, hooks: &[&str], key: &SigningKey) -> Vec<u8> {
    package(manifest(version, "0.3", hooks), "hostile", key, None)
}

fn grant(list: &[&str]) -> BTreeSet<Capability> {
    list.iter()
        .map(|c| c.parse().expect("capability"))
        .collect()
}

async fn install(ctx: &AppContext, bytes: &[u8]) -> corlith_plugin::InstalledPlugin {
    gate::install(ctx, &Actor::testing_operator(), bytes)
        .await
        .expect("installed")
}

async fn enable(ctx: &AppContext, id: &Identifier, granted: &[&str]) {
    let review = ctx.plugins.review(id).await.expect("review");
    gate::enable(
        ctx,
        &Actor::testing_operator(),
        None,
        id,
        grant(granted),
        &review.consent_sha256,
        &review.removed_restrictions,
    )
    .await
    .expect("enabled");
}

async fn site(db: Db, gate_setting: InstallGateSetting) -> (App, SigningKey, String) {
    let (key, public) = generate_keypair();
    let trusted = public.clone();
    let app = app_with(db, move |builder| {
        builder.settings(move |s| {
            s.plugins.trusted_keys = vec![trusted];
            s.plugins.install_gate = gate_setting;
        })
    })
    .await;
    (app, key, public)
}

async fn info(client: &mut TestClient, id: &str) -> Value {
    common::plugins(client).await.props["plugins"]
        .as_array()
        .expect("plugins")
        .iter()
        .find(|plugin| plugin["id"] == json!(id))
        .cloned()
        .unwrap_or_else(|| panic!("{id} listed"))
}

/// The validation errors shown after a refused request (redirects back to the page).
async fn refused(client: &mut TestClient, response: &TestResponse) -> Value {
    assert!(
        [StatusCode::FOUND, StatusCode::SEE_OTHER].contains(&response.status),
        "not a redirect: {} {}",
        response.status,
        response.text()
    );
    assert_eq!(response.location(), Some("/admin/plugins"));
    client.inertia_get("/admin/plugins").await.page().props["errors"].clone()
}

/// The change was made, and leads to `to`.
fn done_to(response: &TestResponse, to: &str) {
    assert!(
        [StatusCode::FOUND, StatusCode::SEE_OTHER].contains(&response.status),
        "not a redirect: {} {}",
        response.status,
        response.text()
    );
    assert_eq!(response.location(), Some(to));
}

fn done(response: &TestResponse) {
    done_to(response, "/admin/plugins/guard");
}

async fn post(client: &mut TestClient, path: &str, body: Value) -> TestResponse {
    send(client, Method::POST, path, body, "/admin/plugins").await
}

async fn records(ctx: &AppContext, action: &str) -> Vec<corlith_kernel::governance::AuditEntry> {
    audit_log(
        ctx,
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 50,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit log")
    .entries
}

async fn running(ctx: &AppContext, id: &str) -> corlith_plugin::InstalledPlugin {
    ctx.plugins
        .list()
        .await
        .expect("list")
        .into_iter()
        .find(|plugin| plugin.id.as_str() == id)
        .unwrap_or_else(|| panic!("{id} installed"))
}

// ---------------------------------------------------------------------------------------
// 1. Removed restrictions are listed, and approval must acknowledge them.
// ---------------------------------------------------------------------------------------

#[corlith_db::test]
async fn approving_a_candidate_that_drops_a_restriction_needs_it_acknowledged(db: Db) {
    let (app, key, _) = site(db, InstallGateSetting::StageSecurityCritical).await;
    let ctx = app.context();
    admin(ctx).await;
    install(ctx, &guard_v("1.0.0", &[ACCESS], &key)).await;
    enable(ctx, &guard(), &GRANT).await;
    // 2.0.0 no longer restricts access: staged for review, running 1.0.0 untouched.
    let staged = install(ctx, &guard_v("2.0.0", &["page.props"], &key)).await;
    assert!(staged.staged, "{staged:?}");
    let mut client = login(&app, "root").await;
    let listed = info(&mut client, "guard").await;
    let candidate = &listed["candidate"];
    assert_eq!(
        candidate["removed_restrictions"],
        json!([ACCESS]),
        "{listed}"
    );
    let approve = |ack: Value| {
        json!({
            "version": "2.0.0",
            "capabilities": GRANT,
            "consent_sha256": candidate["consent_sha256"],
            "password": PASSWORD,
            "acknowledge_removed": ack,
        })
    };

    // Not acknowledged (or not exactly): refused with 422 for a plain JSON client, and on
    // `acknowledge_removed` for the page, naming the restriction. Still running 1.0.0.
    let plain = client
        .post_json("/admin/plugins/guard/approve", &approve(json!([])))
        .await;
    assert_eq!(
        plain.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        plain.text()
    );
    for ack in [
        json!([]),
        json!(["something else"]),
        json!([ACCESS, "extra"]),
    ] {
        let response = post(
            &mut client,
            "/admin/plugins/guard/approve",
            approve(ack.clone()),
        )
        .await;
        let errors = refused(&mut client, &response).await;
        assert!(
            errors["acknowledge_removed"]
                .as_str()
                .is_some_and(
                    |message| message.contains("This change removes these restrictions")
                        && message.contains(ACCESS)
                ),
            "{ack}: {errors}"
        );
        let now = running(ctx, "guard").await;
        assert_eq!(now.version.to_string(), "1.0.0");
        assert!(now.candidate.is_some());
    }
    assert!(records(ctx, "plugin.approve").await.is_empty());

    // Acknowledged: approved, and the audit record names what it removed.
    let response = post(
        &mut client,
        "/admin/plugins/guard/approve",
        approve(json!([ACCESS])),
    )
    .await;
    done(&response);
    let now = running(ctx, "guard").await;
    assert_eq!(now.version.to_string(), "2.0.0");
    let approved = records(ctx, "plugin.approve").await;
    assert_eq!(approved.len(), 1);
    assert_eq!(approved[0].summary["removed_restrictions"], json!([ACCESS]));
    assert_eq!(approved[0].summary["version"], json!("2.0.0"));
}

#[corlith_db::test]
async fn enabling_acknowledges_what_it_removes_too(db: Db) {
    let (app, key, _) = site(db, InstallGateSetting::Auto).await;
    let ctx = app.context();
    admin(ctx).await;
    install(ctx, &guard_v("1.0.0", &[ACCESS], &key)).await;
    enable(ctx, &guard(), &GRANT).await;
    // 2.0.0 drops the restriction and is approved by the operator; the plugin is then
    // disabled and enabled again: nothing is removed by enabling it.
    let review = ctx.plugins.review(&guard()).await.expect("review");
    assert!(review.removed_restrictions.is_empty(), "{review:?}");
    let mut client = login(&app, "root").await;
    let listed = info(&mut client, "guard").await;
    assert_eq!(listed["removed_restrictions"], json!([]));
    // An acknowledgement of something that is not removed is refused as well.
    let response = post(
        &mut client,
        "/admin/plugins/guard/enable",
        json!({ "capabilities": GRANT, "consent_sha256": listed["consent_sha256"],
                "password": PASSWORD, "acknowledge_removed": [ACCESS] }),
    )
    .await;
    let errors = refused(&mut client, &response).await;
    assert!(errors["acknowledge_removed"].is_string(), "{errors}");
}

// ---------------------------------------------------------------------------------------
// 2. Disabling or uninstalling is bound to the version and digest shown.
// ---------------------------------------------------------------------------------------

#[corlith_db::test]
async fn a_removal_confirmation_is_refused_after_the_plugin_is_upgraded(db: Db) {
    let (app, key, _) = site(db, InstallGateSetting::Auto).await;
    let ctx = app.context();
    admin(ctx).await;
    install(ctx, &guard_v("1.0.0", &[ACCESS], &key)).await;
    enable(ctx, &guard(), &GRANT).await;
    let mut client = login(&app, "root").await;
    let before = info(&mut client, "guard").await;
    assert_eq!(before["removal_version"], json!("1.0.0"));
    let items = before["removal"].clone();
    assert!(!items.as_array().expect("items").is_empty(), "{before}");
    let confirm = |shown: &Value| {
        json!({
            "confirm_version": shown["removal_version"],
            "confirm_consent_sha256": shown["removal_consent_sha256"],
            "confirm_restrictions": shown["removal"],
            "password": PASSWORD,
        })
    };

    // The plugin is upgraded after the confirmation was shown.
    let upgraded = install(ctx, &guard_v("1.1.0", &[ACCESS], &key)).await;
    assert!(upgraded.active && !upgraded.staged, "{upgraded:?}");
    for (method, path) in [
        (Method::POST, "/admin/plugins/guard/disable"),
        (Method::DELETE, "/admin/plugins/guard"),
    ] {
        let response = send(
            &mut client,
            method.clone(),
            path,
            confirm(&before),
            "/admin/plugins",
        )
        .await;
        let errors = refused(&mut client, &response).await;
        assert!(
            errors["plugin"]
                .as_str()
                .is_some_and(|message| message.contains("changed since the confirmation was shown")),
            "{method}: {errors}"
        );
        assert!(running(ctx, "guard").await.active, "{method}: removed");
    }
    // Without the version it is no confirmation at all.
    let response = post(
        &mut client,
        "/admin/plugins/guard/disable",
        json!({ "confirm_restrictions": items }),
    )
    .await;
    let errors = refused(&mut client, &response).await;
    assert!(errors["confirm_version"].is_string(), "{errors}");
    assert!(running(ctx, "guard").await.active);

    // Shown again for what runs now: confirmed, disabled, and the audit record names it.
    let after = info(&mut client, "guard").await;
    assert_eq!(after["removal_version"], json!("1.1.0"));
    assert_ne!(
        after["removal_consent_sha256"],
        before["removal_consent_sha256"]
    );
    done(&post(&mut client, "/admin/plugins/guard/disable", confirm(&after)).await);
    assert!(!running(ctx, "guard").await.active);
    let disabled = records(ctx, "plugin.disable").await;
    assert_eq!(disabled[0].summary["confirmed"]["version"], json!("1.1.0"));
    assert_eq!(
        disabled[0].summary["confirmed"]["restrictions"],
        after["removal"]
    );
}

// ---------------------------------------------------------------------------------------
// 3. The incident: revoke, held and denying, recover an earlier version.
// ---------------------------------------------------------------------------------------

#[corlith_db::test]
async fn the_incident_revoke_the_key_then_recover_an_earlier_version(db: Db) {
    let (app, key, public) = site(db, InstallGateSetting::Auto).await;
    let ctx = app.context();
    let root = admin(ctx).await;
    role(ctx, "plugin_admin", &["admin.access", "plugin.administer"]).await;
    user(ctx, "pam", &["plugin_admin"]).await;
    let story = article(ctx, "Story", true, Some(&root)).await;
    let path = format!("/content/{}", story.id);
    install(ctx, &guard_v("1.0.0", &[ACCESS], &key)).await;
    enable(ctx, &guard(), &GRANT).await;
    // The bad release: same restrictions, activates on its own.
    let bad = install(ctx, &guard_v("1.1.0", &[ACCESS], &key)).await;
    assert!(bad.active && !bad.staged, "{bad:?}");
    assert_eq!(
        visitor(&app).await.inertia_get(&path).await.status,
        StatusCode::OK
    );

    // Detected: the key is revoked. The plugin is held and its restriction still denies.
    let mut client = login(&app, "root").await;
    assert_eq!(info(&mut client, "guard").await["recoverable"], json!([]));
    done_to(
        &post(
            &mut client,
            "/admin/plugins/keys/revoke",
            json!({ "key": public, "reason": "malicious release 1.1.0", "password": PASSWORD }),
        )
        .await,
        "/admin/plugins",
    );
    assert_eq!(
        visitor(&app).await.inertia_get(&path).await.status,
        StatusCode::NOT_FOUND
    );
    let held = info(&mut client, "guard").await;
    assert!(held["held"].is_string(), "{held}");
    let versions = held["recoverable"].as_array().expect("recoverable");
    let earlier = versions
        .iter()
        .find(|version| version["version"] == json!("1.0.0"))
        .unwrap_or_else(|| panic!("1.0.0 is recoverable: {held}"));
    let digest = earlier["contents_sha256"]
        .as_str()
        .expect("digest")
        .to_owned();
    assert_eq!(digest.len(), 64);
    assert_eq!(earlier["current"], json!(false));
    assert_eq!(earlier["restrictions"], json!([ACCESS]));
    assert_eq!(earlier["removes"], json!([]));
    assert!(
        versions.iter().any(
            |version| version["version"] == json!("1.1.0") && version["current"] == json!(true)
        )
    );
    let recover = |version: &str, digest: &str, accept: Value, reason: &str, password: &str| {
        json!({ "version": version, "contents_sha256": digest, "accept_removed": accept,
                "reason": reason, "password": password })
    };

    // Administrators only: a plugin administrator who is not one is refused outright.
    let mut pam = login(&app, "pam").await;
    let response = post(
        &mut pam,
        "/admin/plugins/guard/recover",
        recover("1.0.0", &digest, json!([]), "incident", PASSWORD),
    )
    .await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    // Step-up, a reason, the recorded digest and the exact list are all required.
    for (body, field) in [
        (
            recover("1.0.0", &digest, json!([]), "incident", "nope"),
            "password",
        ),
        (
            recover("1.0.0", &digest, json!([]), "  ", PASSWORD),
            "reason",
        ),
        (
            recover("1.0.0", &"0".repeat(64), json!([]), "incident", PASSWORD),
            "plugin",
        ),
        (
            recover("1.0.0", &digest, json!([ACCESS]), "incident", PASSWORD),
            "plugin",
        ),
        (
            recover("9.9.9", &digest, json!([]), "incident", PASSWORD),
            "version",
        ),
    ] {
        let response = post(&mut client, "/admin/plugins/guard/recover", body.clone()).await;
        let errors = refused(&mut client, &response).await;
        assert!(errors[field].is_string(), "{body}: {errors}");
        assert_eq!(
            visitor(&app).await.inertia_get(&path).await.status,
            StatusCode::NOT_FOUND
        );
    }
    assert!(records(ctx, "plugin.recover").await.is_empty());

    // Recovered: running again, restrictions in force, the revoked key's other release is not.
    done(
        &post(
            &mut client,
            "/admin/plugins/guard/recover",
            recover("1.0.0", &digest, json!([]), "incident", PASSWORD),
        )
        .await,
    );
    let now = running(ctx, "guard").await;
    assert!(now.active && now.held.is_none(), "{now:?}");
    assert_eq!(now.version.to_string(), "1.0.0");
    assert_eq!(ctx.hooks.providers(ACCESS), ["plugin:guard"]);
    assert_eq!(
        visitor(&app).await.inertia_get(&path).await.status,
        StatusCode::OK
    );
    let again = gate::activate(
        ctx,
        &Actor::testing_operator(),
        &guard(),
        &"1.1.0".parse().expect("v"),
    )
    .await;
    assert!(
        again.is_err(),
        "the revoked key's other release ran again: {again:?}"
    );

    // The audit log shows the revocation and the recovery, itemised.
    assert_eq!(records(ctx, "plugin.key_revoked").await.len(), 1);
    let recovered = records(ctx, "plugin.recover").await;
    assert_eq!(recovered.len(), 1);
    let summary = &recovered[0].summary;
    assert_eq!(summary["version"], json!("1.0.0"));
    assert_eq!(summary["contents_sha256"], json!(digest));
    assert_eq!(summary["signer"], json!(public));
    assert_eq!(summary["replaced"], json!("1.1.0"));
    assert_eq!(summary["reason"], json!("incident"));
    assert_eq!(summary["removed_restrictions"], json!([]));
    assert_eq!(recovered[0].actor_name, "root");
}

// ---------------------------------------------------------------------------------------
// 4. Soak period: a young release stays staged until the clock passes the minimum age.
// ---------------------------------------------------------------------------------------

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
}

/// `hello` at `version`, published at `published`.
fn hello(key: &SigningKey, version: &str, published: u64) -> Vec<u8> {
    let manifest = std::fs::read_to_string(examples_dir().join("hello/plugin.toml"))
        .expect("manifest")
        .replace("version = \"0.1.0\"", &format!("version = \"{version}\""));
    package(manifest, "hello", key, Some(published))
}

/// [`hello`] with a registry's (non-urgent) attestation that it was released at `published`:
/// the only evidence besides the site's own first sighting that starts the wait earlier.
fn hello_attested(
    key: &SigningKey,
    registry: &SigningKey,
    version: &str,
    published: u64,
) -> Vec<u8> {
    let manifest = std::fs::read_to_string(examples_dir().join("hello/plugin.toml"))
        .expect("manifest")
        .replace("version = \"0.1.0\"", &format!("version = \"{version}\""));
    let component = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    package.sign_published(key, published);
    let attestation = corlith_plugin::ReleaseAttestation::sign(
        registry,
        &name("hello"),
        &package.manifest.version,
        &package.contents_digest(),
        false,
        published,
    );
    package.set_attestation(Some(attestation));
    package.to_archive().expect("archive")
}

#[corlith_db::test]
async fn a_young_release_stays_staged_until_it_has_soaked(db: Db) {
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder.settings(move |s| {
            s.plugins.trusted_keys = vec![public];
            // The default soak period.
            s.plugins.release_age.minimum_hours = 24;
        })
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    let hello_id = name("hello");
    let day = 86_400;
    let published = unix_now() - 3_600;
    install(ctx, &hello(&key, "0.1.0", published - 10 * day)).await;
    enable(ctx, &hello_id, &["log", "kv"]).await;
    let young = install(ctx, &hello(&key, "0.2.0", published)).await;
    assert!(young.staged, "a one-hour-old release activated: {young:?}");
    // The wait runs from when this site first saw the release (fifth review V1), not from the
    // publication time the publisher signed: it is a full day from now, not an hour less.
    let until = running(ctx, "hello")
        .await
        .candidate
        .expect("staged")
        .soak_until
        .expect("a soak time");
    assert!(until >= unix_now() + day - 120, "{until}");

    // The page says when it may activate.
    let mut client = login(&app, "root").await;
    let listed = info(&mut client, "hello").await;
    assert_eq!(listed["candidate"]["version"], json!("0.2.0"));
    let soak = listed["candidate"]["soak_until"]
        .as_str()
        .expect("soak_until");
    assert_eq!(
        chrono::DateTime::parse_from_rfc3339(soak)
            .expect("RFC 3339")
            .timestamp(),
        i64::try_from(until).expect("fits")
    );
    assert_eq!(listed["candidate"]["rolled_back"], Value::Null);

    // Not yet, with the real clock or just before the minimum age: nothing happens.
    for now in [None, Some(until - 1)] {
        let done = maintain(ctx, now).await.expect("maintains");
        assert!(done.promoted.is_empty(), "{now:?}: {done:?}");
        assert_eq!(running(ctx, "hello").await.version.to_string(), "0.1.0");
    }
    assert!(records(ctx, "plugin.promote_soaked").await.is_empty());

    // The clock passes the minimum age: promoted, once, and audited.
    assert!(ctx.plugins.maintenance_due(until).await.expect("due"));
    let done = maintain(ctx, Some(until)).await.expect("maintains");
    assert_eq!(
        done.promoted,
        [(hello_id.clone(), "0.2.0".parse().expect("v"))]
    );
    let now = running(ctx, "hello").await;
    assert_eq!(now.version.to_string(), "0.2.0");
    assert!(now.active && now.candidate.is_none(), "{now:?}");
    let promoted = records(ctx, "plugin.promote_soaked").await;
    assert_eq!(promoted.len(), 1);
    assert_eq!(promoted[0].summary["version"], json!("0.2.0"));
    assert_eq!(promoted[0].actor_name, "system");
    assert!(
        maintain(ctx, Some(until + day))
            .await
            .expect("maintains")
            .promoted
            .is_empty()
    );
    assert!(info(&mut client, "hello").await["candidate"].is_null());
}

#[corlith_db::test]
async fn a_release_that_needs_review_is_never_promoted_by_the_soak_period(db: Db) {
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder.settings(move |s| {
            s.plugins.trusted_keys = vec![public];
            s.plugins.release_age.minimum_hours = 24;
        })
    })
    .await;
    let ctx = app.context();
    let published = unix_now() - 3_600;
    install(ctx, &hello(&key, "0.1.0", published - 864_000)).await;
    enable(ctx, &name("hello"), &["log", "kv"]).await;
    // The wider release asks for another capability: it waits for review, not for time.
    let manifest = std::fs::read_to_string(examples_dir().join("hello/plugin.toml"))
        .expect("manifest")
        .replace("version = \"0.1.0\"", "version = \"0.2.0\"")
        .replace(
            "capabilities = [\"log\", \"kv\"]",
            "capabilities = [\"log\", \"kv\", \"config:read\"]",
        );
    let wide = install(
        ctx,
        &package(manifest, "hello", &key, Some(published - 864_000)),
    )
    .await;
    assert!(wide.staged);
    let done = maintain(ctx, Some(unix_now() + 10 * 864_000))
        .await
        .expect("maintains");
    assert!(done.promoted.is_empty(), "{done:?}");
    assert_eq!(running(ctx, "hello").await.version.to_string(), "0.1.0");
}

// ---------------------------------------------------------------------------------------
// 5. Probation: a release that traps right after activating is rolled back.
// ---------------------------------------------------------------------------------------

/// `guard` 1.0.0 (the legacy-interface component) running, then 1.1.0 (the hostile one,
/// which passes the start probe and traps on demand) activated on its own; the trapping
/// calls then fail it.
async fn failed_release(db: Db) -> App {
    let clock = Arc::new(ManualClock::new());
    let limits = Limits {
        fuel: 2_000_000_000,
        max_memory_bytes: 32 * 1024 * 1024,
        timeout: Duration::from_millis(1_500),
        ..Limits::from_settings(&PluginSettings::default())
    };
    let (key, public) = generate_keypair();
    let admission = Arc::clone(&clock);
    let app = app_with(db, move |builder| {
        builder
            .settings(move |s| {
                s.plugins.trusted_keys = vec![public];
                s.plugins.install_gate = InstallGateSetting::Auto;
            })
            .plugin_admission(limits, admission)
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    install(
        ctx,
        &package(manifest("1.0.0", "0.1", &[ACCESS]), "legacy", &key, None),
    )
    .await;
    enable(ctx, &guard(), &GRANT).await;
    let upgrade = install(ctx, &guard_v("1.1.0", &[ACCESS], &key)).await;
    assert!(upgrade.active && !upgrade.staged, "{upgrade:?}");
    let trapping = json!({
        "operation": "view", "entity_type": "content", "subtype": "article",
        "entity": {"entity_type": "content", "id": "1", "revision_id": 1},
        "account": null, "roles": [], "allowed": true, "trap": true,
    });
    let mut answered = false;
    for _ in 0..10 {
        let outcomes = ctx.hooks.dispatch(ACCESS, &trapping).await;
        if outcomes.iter().all(|outcome| outcome.result.is_ok()) {
            answered = true;
            break;
        }
    }
    assert!(answered, "the trapping version was never rolled back");
    app
}

async fn assert_rolled_back_and_said_so(
    app: &App,
    events_expected: bool,
    done: &corlith_kernel::governance::Maintenance,
) {
    let ctx = app.context();
    let now = running(ctx, "guard").await;
    assert_eq!(now.version.to_string(), "1.0.0", "{now:?}");
    let candidate = now
        .candidate
        .expect("the failed version is staged for review");
    assert_eq!(candidate.version.to_string(), "1.1.0");
    assert!(
        candidate
            .reasons
            .iter()
            .any(|reason| reason.contains("failed its probation"))
    );
    assert_eq!(done.probation.len(), 1, "{done:?}");
    assert_eq!(done.probation[0].version.to_string(), "1.1.0");
    if events_expected {
        assert_eq!(
            done.probation[0]
                .rolled_back_to
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            Some("1.0.0")
        );
        assert!(done.probation[0].faults >= 3, "{done:?}");
    }

    // The page says so.
    let mut client = login(app, "root").await;
    let listed = info(&mut client, "guard").await;
    assert_eq!(listed["version"], json!("1.0.0"));
    let message = listed["candidate"]["rolled_back"]
        .as_str()
        .expect("rolled_back");
    assert!(
        message.contains("failed its probation") && message.contains("rolled back to 1.0.0"),
        "{message}"
    );

    // The audit log says so, once.
    let failed = records(ctx, "plugin.probation_failed").await;
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0].target, "guard");
    assert_eq!(failed[0].summary["version"], json!("1.1.0"));
    assert_eq!(failed[0].actor_name, "system");
    // Later rounds do not record it again.
    assert!(
        maintain(ctx, None)
            .await
            .expect("maintains")
            .probation
            .is_empty()
    );
    assert_eq!(records(ctx, "plugin.probation_failed").await.len(), 1);
}

#[corlith_db::test]
async fn a_release_on_probation_that_traps_is_rolled_back_and_audited(db: Db) {
    let app = failed_release(db).await;
    let ctx = app.context();
    let done = maintain(ctx, None).await.expect("maintains");
    assert_rolled_back_and_said_so(&app, true, &done).await;
}

/// Ninth review Z3: a version fails its probation in this process, and before any gated step
/// records it another instance changes the plugin state, so this process reopens its plugin
/// manager (the failed version is the stored active one, and runs again). The failure must
/// survive the reopen: the next maintenance (here, or the watch woken by the failure) rolls
/// it back and records it, whether or not this process runs workers.
#[corlith_db::test]
async fn z3_a_failed_probation_survives_a_reopen_of_the_plugin_manager(db: Db) {
    use corlith_db::sea_query::{Expr, ExprTrait, Query};
    let app = failed_release(db.clone()).await;
    let ctx = app.context();
    assert!(
        ctx.plugins.manager().probation_tripped(),
        "the failure is waiting to be recorded"
    );
    // Another instance's change: the stored revision moves on.
    db.execute(
        &Query::update()
            .table(corlith_kernel::plugins::STATE_TABLE)
            .value("revision", Expr::col("revision").add(1))
            .to_owned(),
    )
    .await
    .expect("bumped");
    assert!(ctx.plugins.refresh().await.expect("refreshes"), "reopened");
    let done = maintain(ctx, None).await.expect("maintains");
    let now = running(ctx, "guard").await;
    assert_eq!(
        now.version.to_string(),
        "1.0.0",
        "Z3: the failed version is active again after the manager reopened: {done:?}"
    );
    assert_eq!(records(ctx, "plugin.probation_failed").await.len(), 1);
}

/// Every lifecycle call enforces probations first (a listing never does: eighth review Y11): a
/// rollback another call already recorded is still audited, once, from the candidate it left
/// behind.
#[corlith_db::test]
async fn a_rollback_seen_by_an_earlier_listing_is_audited_all_the_same(db: Db) {
    let app = failed_release(db).await;
    let ctx = app.context();
    // What a lifecycle call does before anything else.
    assert_eq!(ctx.plugins.manager().enforce_probation().await.len(), 1);
    let seen = running(ctx, "guard").await;
    assert_eq!(seen.version.to_string(), "1.0.0");
    let done = maintain(ctx, None).await.expect("maintains");
    assert_rolled_back_and_said_so(&app, false, &done).await;
}

/// The server's own background watch (no test calls `maintain`): a release that only waited
/// for its age is activated once the real clock passes it, and the audit log says so.
#[corlith_db::test]
async fn the_background_watch_activates_a_soaked_release_on_its_own(db: Db) {
    let (registry, registry_public) = generate_keypair();
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder
            .settings(move |s| {
                s.plugins.trusted_keys = vec![public];
                s.plugins.release_age.minimum_hours = 1;
                s.plugins.release_age.registry_keys = vec![registry_public];
            })
            .plugin_watch(Some(Duration::from_millis(100)))
    })
    .await;
    let ctx = app.context();
    // The release must still be young when it is installed, however slowly a loaded database
    // answers (the margin was 2 s once and the install took longer on a busy MySQL).
    let published = unix_now() - 3_600 + 8;
    install(ctx, &hello(&key, "0.1.0", published - 864_000)).await;
    enable(ctx, &name("hello"), &["log", "kv"]).await;
    let young = install(ctx, &hello_attested(&key, &registry, "0.2.0", published)).await;
    assert!(young.staged, "{young:?}");
    let mut promoted = false;
    for _ in 0..200 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if running(ctx, "hello").await.version.to_string() == "0.2.0" {
            promoted = true;
            break;
        }
    }
    assert!(promoted, "the watch never activated the soaked release");
    let audited = records(ctx, "plugin.promote_soaked").await;
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].actor_name, "system");
}

/// The cluster-wide part of the plugin maintenance is a schedule of the jobs system
/// (`kernel.plugins_maintain`), not the per-process watch: with the watch off, a release
/// that only waited for its age is activated by the scheduler's job, and the audit log says
/// so (as the system).
#[corlith_db::test]
async fn the_maintenance_schedule_activates_a_soaked_release_without_the_watch(db: Db) {
    let (registry, registry_public) = generate_keypair();
    let (key, public) = generate_keypair();
    let app = app_with(db, move |builder| {
        builder
            .settings(move |s| {
                s.plugins.trusted_keys = vec![public];
                s.plugins.release_age.minimum_hours = 1;
                s.plugins.release_age.registry_keys = vec![registry_public];
                s.jobs.maintenance_interval_secs = 1;
            })
            .plugin_watch(None)
            .jobs_workers(true)
            .worker_config(|config| {
                config.poll_interval = Duration::from_millis(50);
                config.schedule_interval = Some(Duration::from_millis(200));
            })
    })
    .await;
    let ctx = app.context();
    let published = unix_now() - 3_600 + 10;
    install(ctx, &hello(&key, "0.1.0", published - 864_000)).await;
    enable(ctx, &name("hello"), &["log", "kv"]).await;
    let young = install(ctx, &hello_attested(&key, &registry, "0.2.0", published)).await;
    assert!(young.staged, "{young:?}");
    let mut promoted = false;
    for _ in 0..300 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if running(ctx, "hello").await.version.to_string() == "0.2.0" {
            promoted = true;
            break;
        }
    }
    assert!(
        promoted,
        "the maintenance schedule never activated the soaked release"
    );
    let audited = records(ctx, "plugin.promote_soaked").await;
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].actor_name, "system");
}
