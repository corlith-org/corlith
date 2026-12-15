//! Shared helpers for the plugin integration tests: building the example guests once,
//! packaging them, and assembling a `PluginManager` over in-memory services.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use corlith_core::settings::PluginSettings;
use corlith_core::{HookBus, MachineName, Permission, PermissionRegistry};
use corlith_plugin::testing::MemoryHost;
use corlith_plugin::{
    Capability, InstallPolicy, JsonFileStateStore, Limits, Package, PluginManager, PluginServices,
    Runtime, generate_keypair,
};
use ed25519_dalek::SigningKey;

pub use corlith_plugin::testing::examples_dir;

/// Build every example guest once (shared helper) and return the release output dir.
pub fn guest_dir() -> &'static Path {
    corlith_plugin::testing::example_guests().unwrap_or_else(|error| panic!("{error}"))
}

/// The compiled component of example guest `name`.
pub fn wasm(name: &str) -> Vec<u8> {
    corlith_plugin::testing::example_guest(name).unwrap_or_else(|error| panic!("{error}"))
}

/// The example's own `plugin.toml`.
pub fn manifest(name: &str) -> String {
    let path = examples_dir().join(name).join("plugin.toml");
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Replace the `capabilities = [...]` line of a manifest.
pub fn with_capabilities(manifest: &str, capabilities: &[&str]) -> String {
    let list = capabilities
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let replaced: Vec<String> = manifest
        .lines()
        .map(|line| {
            if line.starts_with("capabilities") {
                format!("capabilities = [{list}]")
            } else {
                line.to_owned()
            }
        })
        .collect();
    replaced.join("\n")
}

/// Replace the `version = "..."` line of a manifest.
pub fn with_version(manifest: &str, version: &str) -> String {
    manifest
        .lines()
        .map(|line| {
            if line.starts_with("version") {
                format!("version = \"{version}\"")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A minimal current-interface manifest for running the `hello` component under another
/// id (hello's hook only touches its own key/value namespace), with dependencies.
pub fn minimal(id: &str, version: &str, dependencies: &[(&str, &str)]) -> String {
    let mut manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi_version = \"0.2\"\n\
         capabilities = [\"log\", \"kv\"]\n"
    );
    if !dependencies.is_empty() {
        let list = dependencies
            .iter()
            .map(|(name, requirement)| format!("{name} = \"{requirement}\""))
            .collect::<Vec<_>>()
            .join(", ");
        manifest.push_str(&format!("dependencies = {{ {list} }}\n"));
    }
    manifest.push_str("\n[[hooks]]\nname = \"page.props\"\n");
    manifest
}

/// Run each `async fn` test on a current-thread runtime and on a 4-worker multi-thread
/// runtime: `name::current_thread` and `name::multi_thread`.
#[macro_export]
macro_rules! on_both_runtimes {
    ($($(#[$meta:meta])* async fn $name:ident() $body:block)*) => {
        $(
            mod $name {
                #[allow(unused_imports)]
                use super::*;

                $(#[$meta])*
                async fn body() $body

                #[tokio::test]
                async fn current_thread() {
                    body().await
                }

                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                async fn multi_thread() {
                    body().await
                }
            }
        )*
    };
}

/// Package bytes, signed with `key` when given.
pub fn package(manifest: &str, wasm: Vec<u8>, key: Option<&SigningKey>) -> Vec<u8> {
    let mut package = Package::new(manifest.as_bytes().to_vec(), wasm).expect("valid package");
    if let Some(key) = key {
        package.sign(key);
    }
    package.to_archive().expect("packs")
}

pub fn caps(list: &[&str]) -> BTreeSet<Capability> {
    list.iter()
        .map(|c| c.parse().expect("capability"))
        .collect()
}

pub fn id(name: &str) -> MachineName {
    MachineName::new(name).expect("machine name")
}

/// Limits used by the sandbox tests: tight enough that hostile guests fail fast.
pub fn test_limits() -> Limits {
    Limits {
        fuel: 2_000_000_000,
        max_memory_bytes: 32 * 1024 * 1024,
        timeout: Duration::from_millis(1_500),
        ..Limits::default()
    }
}

/// A plugin directory, state file and set of in-memory services.
pub struct Fixture {
    pub root: tempfile::TempDir,
    pub key: SigningKey,
    pub public_key: String,
    /// A second publisher the site's settings also trust (for tests of what one trusted
    /// publisher can do to another's plugin).
    pub other: SigningKey,
    pub other_public: String,
    pub host: Arc<MemoryHost>,
    pub hooks: Arc<HookBus>,
    pub permissions: Arc<PermissionRegistry>,
}

impl Fixture {
    pub fn new() -> Self {
        let (key, public_key) = generate_keypair();
        let (other, other_public) = generate_keypair();
        let fixture = Self {
            root: tempfile::tempdir().expect("tempdir"),
            key,
            public_key,
            other,
            other_public,
            host: Arc::new(MemoryHost::new()),
            hooks: Arc::new(HookBus::new()),
            permissions: Arc::new(PermissionRegistry::new()),
        };
        fixture.register_core_permissions();
        fixture
    }

    /// Fresh bus and registry, as after a process restart (host data survives, like a
    /// database would).
    pub fn restart(&mut self) {
        self.hooks = Arc::new(HookBus::new());
        self.permissions = Arc::new(PermissionRegistry::new());
        self.register_core_permissions();
    }

    fn register_core_permissions(&self) {
        self.permissions
            .register(Permission::new("content", "content.view", "View content"))
            .expect("core permission");
    }

    pub fn settings(&self) -> PluginSettings {
        PluginSettings {
            dir: self.root.path().join("plugins"),
            trusted_keys: vec![self.public_key.clone(), self.other_public.clone()],
            ..PluginSettings::default()
        }
    }

    pub fn policy(&self) -> InstallPolicy {
        InstallPolicy::from_settings(&self.settings())
    }

    pub async fn manager(&self) -> PluginManager {
        self.manager_with(test_limits()).await
    }

    pub async fn manager_with(&self, limits: Limits) -> PluginManager {
        self.manager_on(Runtime::shared().expect("runtime"), limits)
            .await
    }

    /// A manager on a specific runtime (e.g. one with a persistent compile cache).
    pub async fn manager_on(
        &self,
        runtime: std::sync::Arc<Runtime>,
        limits: Limits,
    ) -> PluginManager {
        let services = PluginServices {
            runtime,
            host: self.host.clone(),
            hooks: self.hooks.clone(),
            permissions: self.permissions.clone(),
            state: Arc::new(JsonFileStateStore::new(
                self.root.path().join("plugins.json"),
            )),
        };
        PluginManager::open_with_limits(&self.settings(), limits, services)
            .await
            .expect("manager opens")
    }

    /// Install and enable an example guest with all requested capabilities granted.
    pub async fn install_enabled(
        &self,
        manager: &PluginManager,
        manifest: &str,
        wasm: Vec<u8>,
        granted: &[&str],
    ) {
        let bytes = package(manifest, wasm, Some(&self.key));
        let installed = manager
            .install(&bytes, &self.policy())
            .await
            .expect("installs");
        manager
            .enable(&installed.id, caps(granted))
            .await
            .expect("enables");
    }
}
