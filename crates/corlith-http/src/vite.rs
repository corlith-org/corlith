//! Vite integration: manifest parsing, asset tags for an entry point and the asset version.
//!
//! In build mode tags come from `<build_dir>/.vite/manifest.json`; in dev mode
//! ([`AssetSettings::dev_server_url`] set) they point at the Vite dev server, including the
//! React refresh preamble (an inline module script carrying the request's CSP nonce).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use corlith_core::settings::AssetSettings;
use corlith_core::{Error, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::html;

/// Location of the manifest inside the build directory.
pub const MANIFEST_PATH: &str = ".vite/manifest.json";

/// One chunk of the Vite manifest.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chunk {
    pub file: String,
    /// What the chunk is called: the file name of the module it is of, without its ending.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub src: Option<String>,
    #[serde(default)]
    pub is_entry: bool,
    #[serde(default)]
    pub css: Vec<String>,
    #[serde(default)]
    pub imports: Vec<String>,
    #[serde(default)]
    pub dynamic_imports: Vec<String>,
    #[serde(default)]
    pub assets: Vec<String>,
}

/// A parsed `.vite/manifest.json`, keyed by source path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    chunks: BTreeMap<String, Chunk>,
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let chunks = serde_json::from_slice(bytes)
            .map_err(|error| Error::config(format!("invalid Vite manifest: {error}")))?;
        Ok(Self { chunks })
    }

    pub fn chunk(&self, key: &str) -> Option<&Chunk> {
        self.chunks.get(key)
    }

    /// The key of the chunk the module `path` (`src/components/View.tsx`) is in. A module that is
    /// loaded on demand has its path as the key, until another chunk also imports it directly:
    /// then its chunk is a shared one, listed as `_View-<hash>.js` with only its `name` to go by.
    /// Such a name counts when exactly one shared chunk has it.
    pub fn key_of<'a>(&'a self, path: &'a str) -> Option<&'a str> {
        if self.chunks.contains_key(path) {
            return Some(path);
        }
        let file = path.rsplit('/').next().unwrap_or(path);
        let name = file.rsplit_once('.').map_or(file, |(name, _)| name);
        let mut shared = self
            .chunks
            .iter()
            .filter(|(_, chunk)| chunk.src.is_none() && chunk.name.as_deref() == Some(name))
            .map(|(key, _)| key.as_str());
        shared.next().filter(|_| shared.next().is_none())
    }

    /// Keys of every entry chunk.
    pub fn entries(&self) -> impl Iterator<Item = &str> {
        self.chunks
            .iter()
            .filter(|(_, chunk)| chunk.is_entry)
            .map(|(key, _)| key.as_str())
    }
}

#[derive(Debug, Clone)]
enum Mode {
    Build {
        manifest: Manifest,
        public_path: String,
    },
    Dev {
        server: String,
    },
}

/// Asset tag generator for one frontend build (or dev server).
#[derive(Debug, Clone)]
pub struct Vite {
    mode: Mode,
    version: String,
    /// The modules without styles the log has named: once each, not at every visit.
    unstyled: Arc<Mutex<BTreeSet<String>>>,
}

impl Vite {
    /// Dev server when configured, otherwise the manifest in `build_dir`. `public_path` is
    /// the URL prefix the build directory is served under (e.g. `/build`).
    pub fn from_settings(settings: &AssetSettings, public_path: &str) -> Result<Self> {
        if let Some(server) = &settings.dev_server_url {
            return Ok(Self::dev(server));
        }
        let path = settings.build_dir.join(MANIFEST_PATH);
        let bytes = std::fs::read(&path).map_err(|error| {
            Error::config(format!(
                "cannot read Vite manifest {} ({error}); build the frontend first",
                path.display()
            ))
        })?;
        Self::from_manifest(&bytes, public_path)
    }

    /// Build mode from manifest bytes. The asset version is a hash of those bytes, so it
    /// changes exactly when the build does.
    pub fn from_manifest(bytes: &[u8], public_path: &str) -> Result<Self> {
        let manifest = Manifest::parse(bytes)?;
        let digest = hex::encode(Sha256::digest(bytes));
        Ok(Self {
            mode: Mode::Build {
                manifest,
                public_path: public_path.trim_end_matches('/').to_owned(),
            },
            version: digest[..32].to_owned(),
            unstyled: Arc::default(),
        })
    }

    /// Dev mode against a Vite dev server. The version is empty: the dev server reloads
    /// the page itself.
    pub fn dev(server: &str) -> Self {
        Self {
            mode: Mode::Dev {
                server: server.trim_end_matches('/').to_owned(),
            },
            version: String::new(),
            unstyled: Arc::default(),
        }
    }

    /// The asset version sent as the page object's `version`.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The dev server URL in dev mode.
    pub fn dev_server(&self) -> Option<&str> {
        match &self.mode {
            Mode::Dev { server } => Some(server),
            Mode::Build { .. } => None,
        }
    }

    /// The stylesheets of the module `key`, which pages load only when they need it
    /// (`src/components/….tsx`): linked by a page known to need it, it is styled without
    /// scripts too. None in dev mode, where modules bring their styles themselves. A module the
    /// build does not have, or has without styles, is named in the log: its pages are unstyled
    /// until their scripts run. `tests/built_frontend.rs` holds every name to the real build.
    pub fn styles(&self, key: &str) -> Vec<String> {
        let Mode::Build {
            manifest,
            public_path,
        } = &self.mode
        else {
            return Vec::new();
        };
        let mut css = Vec::new();
        if let Some(found) = manifest.key_of(key)
            && let Some(chunk) = manifest.chunk(found)
        {
            let mut visited = HashSet::from([found.to_owned()]);
            collect(manifest, chunk, &mut visited, &mut css, &mut Vec::new());
        }
        if css.is_empty()
            && self
                .unstyled
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key.to_owned())
        {
            tracing::warn!(
                module = key,
                "the frontend build has no styles for a module: pages that show it are unstyled until their scripts run"
            );
        }
        css.iter()
            .map(|file| format!("{public_path}/{file}"))
            .collect()
    }

    /// HTML tags loading `entry` (a manifest key / source path such as `src/main.tsx`).
    ///
    /// Build mode: entry CSS, CSS of every statically imported chunk (recursively,
    /// de-duplicated), the entry module script, then `modulepreload` links for the
    /// imported chunks. Dev mode: React refresh preamble (with `nonce`), `@vite/client`
    /// and the entry from the dev server.
    pub fn tags(&self, entry: &str, nonce: Option<&str>) -> Result<String> {
        match &self.mode {
            Mode::Dev { server } => dev_tags(server, entry, nonce),
            Mode::Build {
                manifest,
                public_path,
            } => build_tags(manifest, public_path, entry),
        }
    }
}

fn build_tags(manifest: &Manifest, public_path: &str, entry: &str) -> Result<String> {
    let chunk = manifest
        .chunk(entry)
        .ok_or_else(|| Error::config(format!("Vite entry `{entry}` is not in the manifest")))?;
    let mut css = Vec::new();
    let mut preloads = Vec::new();
    let mut visited = HashSet::from([entry.to_owned()]);
    collect(manifest, chunk, &mut visited, &mut css, &mut preloads);

    let url = |file: &str| html::escape(&format!("{public_path}/{file}"));
    let mut out = String::new();
    for file in &css {
        let _ = writeln!(out, r#"<link rel="stylesheet" href="{}">"#, url(file));
    }
    let _ = writeln!(
        out,
        r#"<script type="module" src="{}"></script>"#,
        url(&chunk.file)
    );
    for file in &preloads {
        let _ = writeln!(out, r#"<link rel="modulepreload" href="{}">"#, url(file));
    }
    Ok(out)
}

/// Depth-first walk over static imports collecting CSS (own first) and imported chunk
/// files. `visited` makes it cycle-safe and de-duplicates shared chunks.
fn collect(
    manifest: &Manifest,
    chunk: &Chunk,
    visited: &mut HashSet<String>,
    css: &mut Vec<String>,
    preloads: &mut Vec<String>,
) {
    for file in &chunk.css {
        if !css.contains(file) {
            css.push(file.clone());
        }
    }
    for import in &chunk.imports {
        if !visited.insert(import.clone()) {
            continue;
        }
        if let Some(imported) = manifest.chunk(import) {
            if !preloads.contains(&imported.file) {
                preloads.push(imported.file.clone());
            }
            collect(manifest, imported, visited, css, preloads);
        }
    }
}

fn dev_tags(server: &str, entry: &str, nonce: Option<&str>) -> Result<String> {
    let refresh = html::script_json(&format!("{server}/@react-refresh"))
        .map_err(|error| Error::internal(format!("encoding dev server URL: {error}")))?;
    let nonce_attr = nonce
        .map(|nonce| format!(r#" nonce="{}""#, html::escape(nonce)))
        .unwrap_or_default();
    Ok(format!(
        concat!(
            r#"<script type="module"{nonce}>import RefreshRuntime from {refresh};"#,
            "RefreshRuntime.injectIntoGlobalHook(window);",
            "window.$RefreshReg$ = () => {{}};",
            "window.$RefreshSig$ = () => (type) => type;",
            "window.__vite_plugin_react_preamble_installed__ = true;</script>\n",
            r#"<script type="module" src="{client}"></script>"#,
            "\n",
            r#"<script type="module" src="{entry}"></script>"#,
            "\n",
        ),
        nonce = nonce_attr,
        refresh = refresh,
        client = html::escape(&format!("{server}/@vite/client")),
        entry = html::escape(&format!("{server}/{}", entry.trim_start_matches('/'))),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"{
        "src/main.tsx": {
            "file": "assets/main-AAAA.js", "src": "src/main.tsx", "isEntry": true,
            "css": ["assets/main-AAAA.css"],
            "imports": ["_shared-BBBB.js", "_vendor-CCCC.js"],
            "dynamicImports": ["src/pages/Lazy.tsx"]
        },
        "_shared-BBBB.js": {
            "file": "assets/shared-BBBB.js",
            "css": ["assets/shared-BBBB.css", "assets/main-AAAA.css"],
            "imports": ["_vendor-CCCC.js", "src/main.tsx"]
        },
        "_vendor-CCCC.js": {
            "file": "assets/vendor-CCCC.js", "css": ["assets/vendor-CCCC.css"],
            "imports": ["_shared-BBBB.js", "_missing.js"]
        },
        "src/pages/Lazy.tsx": {
            "file": "assets/Lazy-DDDD.js", "src": "src/pages/Lazy.tsx", "isEntry": false,
            "css": ["assets/lazy.css"]
        },
        "logo.svg": { "file": "assets/logo-EEEE.svg", "assets": ["x"] }
    }"#;

    fn vite() -> Vite {
        Vite::from_manifest(MANIFEST.as_bytes(), "/build/").expect("parses")
    }

    #[test]
    fn parses_manifest_fields() {
        let manifest = Manifest::parse(MANIFEST.as_bytes()).expect("parses");
        let main = manifest.chunk("src/main.tsx").expect("entry");
        assert!(main.is_entry);
        assert_eq!(main.src.as_deref(), Some("src/main.tsx"));
        assert_eq!(main.dynamic_imports, ["src/pages/Lazy.tsx"]);
        assert_eq!(manifest.chunk("logo.svg").expect("asset").assets, ["x"]);
        assert_eq!(manifest.entries().collect::<Vec<_>>(), ["src/main.tsx"]);
        assert!(matches!(Manifest::parse(b"[1]"), Err(Error::Config(_))));
    }

    #[test]
    fn build_tags_are_ordered_deduplicated_and_cycle_safe() {
        let tags = vite().tags("src/main.tsx", Some("ignored")).expect("tags");
        let expected = [
            r#"<link rel="stylesheet" href="/build/assets/main-AAAA.css">"#,
            r#"<link rel="stylesheet" href="/build/assets/shared-BBBB.css">"#,
            r#"<link rel="stylesheet" href="/build/assets/vendor-CCCC.css">"#,
            r#"<script type="module" src="/build/assets/main-AAAA.js"></script>"#,
            r#"<link rel="modulepreload" href="/build/assets/shared-BBBB.js">"#,
            r#"<link rel="modulepreload" href="/build/assets/vendor-CCCC.js">"#,
        ];
        assert_eq!(tags.lines().collect::<Vec<_>>(), expected);
        assert!(!tags.contains("Lazy"), "dynamic imports are not preloaded");
        assert!(!tags.contains("nonce"));
    }

    #[test]
    fn a_module_loaded_on_demand_has_styles_of_its_own() {
        let manifest = br#"{
            "src/main.tsx": { "file": "assets/main.js", "css": ["assets/main.css"], "isEntry": true },
            "src/View.tsx": { "file": "assets/View.js", "css": ["assets/View.css"], "isDynamicEntry": true, "imports": ["src/main.tsx"] }
        }"#;
        let vite = Vite::from_manifest(manifest, "/build").expect("a manifest");
        assert_eq!(
            vite.styles("src/View.tsx"),
            ["/build/assets/View.css", "/build/assets/main.css"]
        );
        assert!(vite.styles("src/Other.tsx").is_empty());
    }

    #[test]
    fn a_module_in_a_shared_chunk_is_found_by_its_name() {
        let manifest = br#"{
            "_View-AAAA.js": { "file": "assets/View-AAAA.js", "name": "View", "css": ["assets/View.css"] },
            "_Twice-BBBB.js": { "file": "assets/Twice-BBBB.js", "name": "Twice", "css": ["assets/b.css"] },
            "_Twice-CCCC.js": { "file": "assets/Twice-CCCC.js", "name": "Twice", "css": ["assets/c.css"] },
            "src/pages/Index.tsx": { "file": "assets/Index.js", "name": "Index", "src": "src/pages/Index.tsx", "css": ["assets/Index.css"] }
        }"#;
        let vite = Vite::from_manifest(manifest, "/build").expect("a manifest");
        assert_eq!(
            vite.styles("src/components/View.tsx"),
            ["/build/assets/View.css"]
        );
        // Two of the name: neither is taken. And a module of its own is not another's.
        assert!(vite.styles("src/Twice.tsx").is_empty());
        assert!(vite.styles("src/other/Index.tsx").is_empty());
    }

    #[test]
    fn a_module_without_styles_is_named_in_the_log_once() {
        let vite = vite();
        assert!(vite.styles("src/Gone.tsx").is_empty());
        assert!(vite.clone().styles("src/Gone.tsx").is_empty());
        assert!(!vite.styles("src/pages/Lazy.tsx").is_empty());
        let named = vite.unstyled.lock().expect("not poisoned");
        assert_eq!(named.iter().collect::<Vec<_>>(), ["src/Gone.tsx"]);
    }

    #[test]
    fn version_is_a_stable_hash_of_the_manifest() {
        assert_eq!(vite().version(), vite().version());
        assert_eq!(vite().version().len(), 32);
        let other = Vite::from_manifest(b"{}", "/build").expect("parses");
        assert_ne!(other.version(), vite().version());
        assert_eq!(vite().dev_server(), None);
    }

    #[test]
    fn unknown_entry_is_a_config_error() {
        assert!(matches!(
            vite().tags("nope.tsx", None),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn attribute_values_are_escaped() {
        let manifest = r#"{"e": {"file": "a\"><script>x.js", "isEntry": true}}"#;
        let tags = Vite::from_manifest(manifest.as_bytes(), "/b")
            .expect("parses")
            .tags("e", None)
            .expect("tags");
        assert!(tags.contains("a&quot;&gt;&lt;script&gt;x.js"));
        assert!(!tags.contains("\"><script>"));
    }

    #[test]
    fn dev_mode_points_at_the_dev_server() {
        let vite = Vite::dev("http://localhost:5173/");
        assert_eq!(vite.version(), "");
        assert_eq!(vite.dev_server(), Some("http://localhost:5173"));
        let tags = vite.tags("src/main.tsx", Some("n0nce")).expect("tags");
        assert!(tags.contains(r#"<script type="module" nonce="n0nce">import RefreshRuntime from "http://localhost:5173/@react-refresh";"#));
        assert!(tags.contains(r#"src="http://localhost:5173/@vite/client""#));
        assert!(tags.contains(r#"src="http://localhost:5173/src/main.tsx""#));
        let without = vite.tags("/src/main.tsx", None).expect("tags");
        assert!(without.contains(r#"<script type="module">import"#));
        assert!(without.contains(r#"src="http://localhost:5173/src/main.tsx""#));
    }

    #[test]
    fn from_settings_reads_the_build_dir_or_uses_dev_server() {
        let fixtures =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/build");
        let built = Vite::from_settings(
            &AssetSettings {
                build_dir: fixtures.clone(),
                dev_server_url: None,
            },
            "/build",
        )
        .expect("reads manifest");
        assert_eq!(built.version().len(), 32);
        let dev = Vite::from_settings(
            &AssetSettings {
                build_dir: fixtures.join("missing"),
                dev_server_url: Some("http://localhost:5173".into()),
            },
            "/build",
        )
        .expect("dev");
        assert!(dev.dev_server().is_some());
        let missing = Vite::from_settings(
            &AssetSettings {
                build_dir: fixtures.join("missing"),
                dev_server_url: None,
            },
            "/build",
        );
        assert!(
            matches!(missing, Err(Error::Config(message)) if message.contains("build the frontend"))
        );
    }
}
