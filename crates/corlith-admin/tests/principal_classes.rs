//! Principal classes end to end (review T4, the bound the plugin crate documents in
//! `corlith_plugin::admission`): every hook payload a plugin gets is attributed to the
//! class of the request's principal, so a slow restriction plugin under sustained
//! anonymous load can exhaust only the anonymous share of its budget — an
//! administrator's and an authenticated editor's requests still succeed. Through HTTP,
//! with injected time (no wall-clock sleeps).

mod common;

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use common::*;
use corlith_core::{Identifier, Result};
use corlith_db::Db;
use corlith_plugin::capability::HostName;
use corlith_plugin::testing::example_guest;
use corlith_plugin::{
    Capability, Host, Limits, LogLevel, ManualClock, OutboundRequest, OutboundResponse, Package,
};
use serde_json::Value;

/// The kernel's host, but every `log` takes `cost` of injected time, charged like the guest's
/// own: the spying plugin logs each hook it gets, so each of its calls "takes" that long.
struct ClockedHost {
    inner: Arc<dyn Host>,
    clock: Arc<ManualClock>,
    cost: Duration,
}

#[async_trait]
impl Host for ClockedHost {
    async fn log(&self, plugin: &Identifier, level: LogLevel, message: &str) {
        self.clock.advance(self.cost);
        self.inner.log(plugin, level, message).await;
    }
    async fn kv_get(&self, plugin: &Identifier, key: &str) -> Result<Option<String>> {
        self.inner.kv_get(plugin, key).await
    }
    async fn kv_set(&self, plugin: &Identifier, key: &str, value: &str) -> Result<()> {
        self.inner.kv_set(plugin, key, value).await
    }
    async fn kv_delete(&self, plugin: &Identifier, key: &str) -> Result<()> {
        self.inner.kv_delete(plugin, key).await
    }
    async fn kv_list(
        &self,
        plugin: &Identifier,
        prefix: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        self.inner.kv_list(plugin, prefix, limit).await
    }
    async fn entity_get(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<Option<Value>> {
        self.inner.entity_get(plugin, entity_type, id).await
    }
    async fn entity_query(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        query: Value,
    ) -> Result<Value> {
        self.inner.entity_query(plugin, entity_type, query).await
    }
    async fn entity_save(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        entity: Value,
    ) -> Result<Value> {
        self.inner.entity_save(plugin, entity_type, entity).await
    }
    async fn entity_delete(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> Result<()> {
        self.inner.entity_delete(plugin, entity_type, id).await
    }
    async fn config_get(&self, plugin: &Identifier, key: &str) -> Result<Option<Value>> {
        self.inner.config_get(plugin, key).await
    }
    async fn resolve(&self, host: &HostName) -> Result<Vec<IpAddr>> {
        self.inner.resolve(host).await
    }
    async fn http_fetch(
        &self,
        plugin: &Identifier,
        request: OutboundRequest,
    ) -> Result<OutboundResponse> {
        self.inner.http_fetch(plugin, request).await
    }
}

const GRANT: [&str; 4] = ["log", "kv", "entity:read:content", "entity:write:content"];

/// A restriction plugin (the `hostile` guest's spy) on every load and save of content.
fn guard_package() -> Vec<u8> {
    let manifest = format!(
        "id = \"guard\"\nname = \"Guard\"\nversion = \"1.0.0\"\napi_version = \"0.3\"\n\
         capabilities = [{}]\n\n[[hooks]]\nname = \"entity.content.load\"\n\n\
         [[hooks]]\nname = \"entity.content.before_save\"\n",
        GRANT.map(|c| format!("\"{c}\"")).join(", ")
    );
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    Package::new(manifest.into_bytes(), component)
        .expect("package")
        .to_archive()
        .expect("archive")
}

#[corlith_db::test]
async fn t4_anonymous_load_never_denies_administrators_or_editors_through_http(db: Db) {
    let clock = Arc::new(ManualClock::new());
    let limits = Limits {
        // 2 s of plugin time per 10 s: anonymous 800 ms, each other partition 400 ms.
        call_budget: Duration::from_secs(2),
        call_budget_interval: Duration::from_secs(10),
        ..Limits::from_settings(&corlith_core::settings::PluginSettings::default())
    };
    let wrapped = Arc::clone(&clock);
    let admission = Arc::clone(&clock);
    let app = app_with(db, move |builder| {
        builder
            .settings(|settings| settings.plugins.allow_unsigned = true)
            .plugin_admission(limits, admission)
            .plugin_host(move |inner| {
                Arc::new(ClockedHost {
                    inner,
                    clock: wrapped,
                    cost: Duration::from_millis(10),
                })
            })
    })
    .await;
    let ctx = app.context();
    admin(ctx).await;
    role(
        ctx,
        "editor",
        &[
            "admin.access",
            "content.article.edit_any",
            "content.view_published",
        ],
    )
    .await;
    user(ctx, "editor", &["editor"]).await;
    let story = article(ctx, "Story", true, None).await;
    let guard = Identifier::new("guard").expect("id");
    corlith_kernel::governance::plugins::install(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        &guard_package(),
    )
    .await
    .expect("installed");
    let review = ctx.plugins.review(&guard).await.expect("review");
    let granted: std::collections::BTreeSet<Capability> = GRANT
        .iter()
        .map(|c| c.parse().expect("capability"))
        .collect();
    corlith_kernel::governance::plugins::enable(
        ctx,
        &corlith_kernel::governance::Actor::testing_operator(),
        None,
        &guard,
        granted,
        &review.consent_sha256,
        &[],
    )
    .await
    .expect("enabled");

    let path = format!("/content/{}", story.id);
    let mut anonymous = visitor(&app).await;
    let mut root = login(&app, "root").await;
    let mut editor = login(&app, "editor").await;
    let start = clock.elapsed();
    let mut anonymous_refused = 0;
    let mut anonymous_served = 0;
    for second in 0..10u32 {
        // Sustained anonymous load: 40 views a second.
        for view in 0..40u32 {
            clock.set(
                start + Duration::from_secs(second.into()) + Duration::from_secs(1) * view / 40,
            );
            let response = anonymous.inertia_get(&path).await;
            if response.status == 200 {
                anonymous_served += 1;
            } else {
                anonymous_refused += 1;
            }
        }
        clock.set(start + Duration::from_secs(second.into()) + Duration::from_millis(999));
        let response = root.inertia_get(&path).await;
        assert_eq!(
            response.status,
            200,
            "second {second}: an administrator was refused under anonymous load: {}",
            response.text()
        );
        let response = editor.inertia_get(&path).await;
        assert_eq!(
            response.status,
            200,
            "second {second}: an editor was refused under anonymous load: {}",
            response.text()
        );
        if second % 3 == 0 {
            // The editor saves (load, validate and before_save hooks on their behalf).
            let current = ctx.entities.get(story.id).await.expect("exists");
            let response = send(
                &mut editor,
                axum::http::Method::PUT,
                &format!("/admin/content/content/{}", story.id),
                serde_json::json!({
                    "title": format!("Story, edit {second}"),
                    "published": true,
                    "fields": { "body": "Edited" },
                    "revision_id": current.revision_id,
                }),
                &format!("/admin/content/content/{}/edit", story.id),
            )
            .await;
            assert_redirect(&response, 303, "/admin/content/content");
        }
    }
    // The lever is bounded, not absent: the anonymous share was exhausted, and its
    // uncached checks failed closed.
    assert!(
        anonymous_refused > 0,
        "the anonymous partition was never exhausted"
    );
    assert!(
        anonymous_served > 0,
        "anonymous visitors were never served: the load did not reach the plugin"
    );
    let stats = ctx
        .plugins
        .manager()
        .admission_stats(&guard)
        .expect("stats");
    assert!(stats.refused_budget > 0, "{stats:?}");
}
