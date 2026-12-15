//! End-to-end plugin lifecycle through `PluginManager` with the real `hello` guest.

mod common;

use std::time::Instant;

use common::{Fixture, caps, id, manifest, package, wasm, with_capabilities, with_version};
use corlith_core::Error;
use corlith_plugin::{
    InstallPolicy, Package, PluginPrincipal, PluginRequest, PluginStatus, UiDocument, Verification,
    pack,
};
use serde_json::json;

fn visitor(permissions: &[&str]) -> PluginPrincipal {
    PluginPrincipal {
        user_id: Some("0190a2c4-0000-7000-8000-000000000001".into()),
        permissions: permissions.iter().map(|p| (*p).to_owned()).collect(),
    }
}

fn get(path: &str, principal: PluginPrincipal) -> PluginRequest {
    PluginRequest {
        method: "GET".into(),
        path: path.into(),
        headers: vec![
            ("Cookie".into(), "session=secret".into()),
            ("Authorization".into(), "Bearer secret".into()),
            ("Accept".into(), "application/json".into()),
        ],
        principal,
        ..PluginRequest::default()
    }
}

fn text_of(document: &UiDocument) -> String {
    serde_json::to_string(document).expect("serializes")
}

on_both_runtimes! {
async fn hello_end_to_end() {
    let started = Instant::now();
    let mut fixture = Fixture::new();
    let manager = fixture.manager().await;
    let hello = id("hello");

    // Install a signed package built with `pack` from a plugin directory.
    let source = fixture.root.path().join("src");
    std::fs::create_dir_all(source.join("assets")).expect("mkdir");
    std::fs::write(source.join("plugin.toml"), manifest("hello")).expect("write");
    std::fs::write(source.join("plugin.wasm"), wasm("hello")).expect("write");
    std::fs::write(source.join("assets/readme.txt"), "hi").expect("write");
    let bytes =
        corlith_plugin::sign_package(&pack(&source).expect("packs"), &fixture.key).expect("signs");
    let installed = manager
        .install(&bytes, &fixture.policy())
        .await
        .expect("installs");
    assert_eq!(installed.status, PluginStatus::Disabled);
    assert!(!installed.active);
    assert_eq!(
        installed.verification,
        Verification::Trusted {
            key: fixture.public_key.clone()
        }
    );
    let version_dir = fixture.settings().dir.join("hello/0.1.0");
    assert!(version_dir.join("plugin.wasm").is_file());
    assert!(version_dir.join("assets/readme.txt").is_file());
    assert!(fixture.hooks.providers("page.props").is_empty());

    // Grants must be exactly what is requested.
    let partial = manager.enable(&hello, caps(&["log"])).await;
    assert!(matches!(partial, Err(Error::Validation(_))), "{partial:?}");
    let extra = manager
        .enable(&hello, caps(&["log", "kv", "entity:read:content"]))
        .await;
    assert!(matches!(extra, Err(Error::Validation(_))), "{extra:?}");
    assert!(fixture.hooks.providers("page.props").is_empty());
    assert!(!fixture.permissions.contains("plugin.hello.view"));

    manager
        .enable(&hello, caps(&["log", "kv"]))
        .await
        .expect("enables");
    assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
    let permission = fixture
        .permissions
        .get("plugin.hello.view")
        .expect("permission registered");
    assert_eq!(permission.provider, "plugin:hello");

    // The hook filter alters the value through the bus.
    let props = fixture
        .hooks
        .filter("page.props", json!({ "title": "Home" }))
        .await;
    assert_eq!(props, json!({ "title": "Home", "hello": "Hello, world!" }));

    // The route returns a validated UI document; kv state persists across fresh stores.
    let principal = visitor(&["plugin.hello.view", "plugin.hello.greet"]);
    for expected_visits in ["1", "2"] {
        let response = manager
            .handle_request(&hello, get("", principal.clone()))
            .await
            .expect("route answers");
        assert_eq!(response.status, 200);
        let document = response.ui.expect("UI document");
        assert_eq!(document.title, "Hello");
        assert!(
            text_of(&document).contains(&format!("\"value\":\"{expected_visits}\"")),
            "{document:?}"
        );
        assert!(response.headers.iter().any(
            |(name, value)| name == "content-type" && value == corlith_plugin::UI_CONTENT_TYPE
        ));
    }
    assert_eq!(
        fixture.host.kv_value("hello", "visits").as_deref(),
        Some("2")
    );
    assert!(
        fixture
            .host
            .logs()
            .iter()
            .any(|(plugin, _, message)| plugin == "hello" && message.contains("visit 2"))
    );

    // Posting the form changes what the hook adds.
    let post = PluginRequest {
        method: "POST".into(),
        path: "greet".into(),
        headers: vec![(
            "content-type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: b"name=Ada+Lovelace".to_vec(),
        principal: principal.clone(),
        ..PluginRequest::default()
    };
    let saved = manager.handle_request(&hello, post).await.expect("posts");
    assert!(text_of(&saved.ui.expect("UI")).contains("Now greeting Ada Lovelace."));
    let props = fixture.hooks.filter("page.props", json!({})).await;
    assert_eq!(props, json!({ "hello": "Hello, Ada Lovelace!" }));

    // Route permissions are enforced; undeclared routes do not exist.
    let anonymous = manager
        .handle_request(&hello, get("", PluginPrincipal::default()))
        .await;
    assert!(
        matches!(anonymous, Err(Error::Unauthenticated)),
        "{anonymous:?}"
    );
    let forbidden = manager.handle_request(&hello, get("", visitor(&[]))).await;
    assert!(
        matches!(forbidden, Err(Error::AccessDenied(_))),
        "{forbidden:?}"
    );
    for path in ["nope", "../admin", "greet"] {
        let missing = manager
            .handle_request(&hello, get(path, principal.clone()))
            .await;
        assert!(
            matches!(missing, Err(Error::NotFound(_))),
            "{path}: {missing:?}"
        );
    }

    // Disabling removes hooks and permissions and stops routing.
    manager.disable(&hello).await.expect("disables");
    assert!(fixture.hooks.providers("page.props").is_empty());
    assert!(!fixture.permissions.contains("plugin.hello.view"));
    assert!(matches!(
        manager
            .handle_request(&hello, get("", principal.clone()))
            .await,
        Err(Error::NotFound(_))
    ));

    // State survives a restart: disabled stays disabled with its grants.
    drop(manager);
    fixture.restart();
    let manager = fixture.manager().await;
    let listed = manager.list().await.expect("lists");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].status, PluginStatus::Disabled);
    assert_eq!(listed[0].granted, caps(&["log", "kv"]));
    assert!(!listed[0].active);
    assert!(fixture.hooks.providers("page.props").is_empty());

    // Enabled survives a restart too, and starts automatically.
    manager
        .enable(&hello, caps(&["log", "kv"]))
        .await
        .expect("enables");
    drop(manager);
    fixture.restart();
    let manager = fixture.manager().await;
    assert!(manager.list().await.expect("lists")[0].active);
    assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
    assert!(fixture.permissions.contains("plugin.hello.greet"));
    let props = fixture.hooks.filter("page.props", json!({})).await;
    assert_eq!(props, json!({ "hello": "Hello, Ada Lovelace!" }));

    // Uninstall removes everything.
    manager.uninstall(&hello).await.expect("uninstalls");
    assert!(manager.list().await.expect("lists").is_empty());
    assert!(fixture.hooks.providers("page.props").is_empty());
    assert!(!fixture.settings().dir.join("hello").exists());
    assert!(matches!(
        manager.uninstall(&hello).await,
        Err(Error::NotFound(_))
    ));
    assert!(
        started.elapsed().as_secs() < 60,
        "took {:?}",
        started.elapsed()
    );
}

async fn install_policy_is_enforced() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    let manifest = manifest("hello");
    let strict = fixture.policy();
    let lax = InstallPolicy {
        allow_unsigned: true,
        ..fixture.policy()
    };

    let unsigned = package(&manifest, wasm("hello"), None);
    let denied = manager.install(&unsigned, &strict).await;
    assert!(matches!(denied, Err(Error::AccessDenied(_))), "{denied:?}");

    let (stranger, _) = corlith_plugin::generate_keypair();
    let untrusted = package(&manifest, wasm("hello"), Some(&stranger));
    assert!(matches!(
        manager.install(&untrusted, &strict).await,
        Err(Error::AccessDenied(_))
    ));

    // A signature that does not match the contents never installs, even when lax:
    // graft a genuine signature onto a package whose manifest asks for more.
    let original = Package::from_archive(&package(&manifest, wasm("hello"), Some(&fixture.key)))
        .expect("parses");
    let forged = Package::new(
        with_capabilities(&manifest, &["log", "kv", "entity:write:user"]).into_bytes(),
        original.component().to_vec(),
    )
    .expect("valid");
    let dir = fixture.root.path().join("forged");
    std::fs::create_dir_all(&dir).expect("mkdir");
    forged.write_to(&dir).expect("writes");
    let signature = serde_json::to_vec(original.signature().expect("signed")).expect("json");
    std::fs::write(dir.join("plugin.sig"), signature).expect("writes sig");
    let bytes = Package::from_dir(&dir)
        .expect("reads")
        .to_archive()
        .expect("packs");
    let invalid = manager.install(&bytes, &lax).await;
    assert!(
        matches!(invalid, Err(Error::AccessDenied(_))),
        "{invalid:?}"
    );
    assert!(manager.list().await.expect("lists").is_empty());

    // Lax policy accepts unsigned and untrusted packages.
    let installed = manager
        .install(&unsigned, &lax)
        .await
        .expect("lax installs");
    assert_eq!(installed.verification, Verification::Unsigned);

    // Not a component at all: rejected before anything is written.
    let garbage = package(
        &with_version(&manifest, "0.2.0"),
        b"\0asm\x01\0\0\0".to_vec(),
        Some(&fixture.key),
    );
    assert!(matches!(
        manager.install(&garbage, &strict).await,
        Err(Error::Plugin(_))
    ));
    assert!(!fixture.settings().dir.join("hello/0.2.0").exists());
}

async fn upgrades_keep_or_review_grants() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    let hello = id("hello");
    let base = manifest("hello");
    fixture
        .install_enabled(&manager, &base, wasm("hello"), &["log", "kv"])
        .await;

    // Same capabilities: replaced in place and still running.
    let same = package(
        &with_version(&base, "0.2.0"),
        wasm("hello"),
        Some(&fixture.key),
    );
    let upgraded = manager
        .install(&same, &fixture.policy())
        .await
        .expect("upgrades");
    assert_eq!(upgraded.version, semver::Version::new(0, 2, 0));
    assert_eq!(upgraded.status, PluginStatus::Enabled);
    assert!(upgraded.active);
    assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
    // Versions are kept side by side for rollback.
    assert!(
        fixture
            .settings()
            .dir
            .join("hello/0.1.0/plugin.wasm")
            .is_file()
    );
    assert!(
        fixture
            .settings()
            .dir
            .join("hello/0.2.0/plugin.wasm")
            .is_file()
    );

    // Downgrades and re-installs of the same version are refused.
    for version in ["0.2.0", "0.1.5"] {
        let old = package(
            &with_version(&base, version),
            wasm("hello"),
            Some(&fixture.key),
        );
        assert!(matches!(
            manager.install(&old, &fixture.policy()).await,
            Err(Error::Conflict(_))
        ));
    }

    // New capabilities: staged for review beside the running version, which keeps
    // running with its grant; the candidate is granted nothing.
    let greedy = with_capabilities(
        &with_version(&base, "0.3.0"),
        &["log", "kv", "http:fetch:api.example.com"],
    );
    let reviewed = manager
        .install(
            &package(&greedy, wasm("hello"), Some(&fixture.key)),
            &fixture.policy(),
        )
        .await
        .expect("upgrades");
    assert_eq!(reviewed.status, PluginStatus::NeedsReview);
    assert!(reviewed.staged && !reviewed.active);
    assert!(reviewed.granted.is_empty());
    assert!(
        reviewed
            .review_reasons
            .iter()
            .any(|reason| reason.contains("http:fetch:api.example.com")),
        "{:?}",
        reviewed.review_reasons
    );
    assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
    assert!(fixture.permissions.contains("plugin.hello.view"));
    let listed = manager.list().await.expect("lists");
    assert_eq!(listed[0].version, semver::Version::new(0, 2, 0));
    assert_eq!(listed[0].granted, caps(&["log", "kv"]));
    assert!(listed[0].active);
    let candidate = listed[0].candidate.clone().expect("staged beside it");
    assert_eq!(candidate.version, semver::Version::new(0, 3, 0));

    // Approving it with the full grant swaps it in.
    manager
        .approve(
            &hello,
            &candidate.version,
            caps(&["log", "kv", "http:fetch:api.example.com"]),
            &candidate.consent_sha256,
        )
        .await
        .expect("approves");
    assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
    let listed = manager.list().await.expect("lists");
    assert_eq!(listed[0].version, semver::Version::new(0, 3, 0));
    assert!(listed[0].active && listed[0].candidate.is_none());

    // Same capabilities but a new hook: also staged for review. (An entity hook would
    // need a capability it does not request, so it would not even install; see
    // tests/hooks.rs.)
    let sneaky = format!(
        "{}\n[[hooks]]\nname = \"hello.audit\"\n",
        with_version(&greedy, "0.4.0")
    );
    let reviewed = manager
        .install(
            &package(&sneaky, wasm("hello"), Some(&fixture.key)),
            &fixture.policy(),
        )
        .await
        .expect("upgrades");
    assert_eq!(reviewed.status, PluginStatus::NeedsReview);
    assert!(reviewed.staged);
    assert!(fixture.hooks.providers("hello.audit").is_empty());
    assert_eq!(fixture.hooks.providers("page.props"), ["plugin:hello"]);
    // An upgrade subscribing to a hook its capabilities do not cover is refused outright.
    let refused = manager
        .install(
            &package(
                &format!(
                    "{}\n[[hooks]]\nname = \"entity.content.load\"\n",
                    with_version(&greedy, "0.5.0")
                ),
                wasm("hello"),
                Some(&fixture.key),
            ),
            &fixture.policy(),
        )
        .await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
}

async fn tampered_installed_files_do_not_load() {
    let mut fixture = Fixture::new();
    let manager = fixture.manager().await;
    fixture
        .install_enabled(&manager, &manifest("hello"), wasm("hello"), &["log", "kv"])
        .await;
    drop(manager);

    let component = fixture.settings().dir.join("hello/0.1.0/plugin.wasm");
    let mut bytes = std::fs::read(&component).expect("read");
    bytes.extend_from_slice(b"tampered");
    std::fs::write(&component, bytes).expect("write");

    fixture.restart();
    let manager = fixture.manager().await;
    assert!(!manager.list().await.expect("lists")[0].active);
    assert!(fixture.hooks.providers("page.props").is_empty());
    assert!(matches!(
        manager.enable(&id("hello"), caps(&["log", "kv"])).await,
        Err(Error::Plugin(_))
    ));
}

async fn routes_needing_unknown_core_permissions_do_not_start() {
    let fixture = Fixture::new();
    let manager = fixture.manager().await;
    let manifest = manifest("hello").replace(
        "permission = \"plugin.hello.view\"",
        "permission = \"content.nonexistent\"",
    );
    let bytes = package(&manifest, wasm("hello"), Some(&fixture.key));
    manager
        .install(&bytes, &fixture.policy())
        .await
        .expect("installs");
    let result = manager.enable(&id("hello"), caps(&["log", "kv"])).await;
    assert!(matches!(result, Err(Error::Validation(_))), "{result:?}");
    assert!(fixture.hooks.providers("page.props").is_empty());
    assert!(!fixture.permissions.contains("plugin.hello.greet"));
}
}
