//! Serving a package's `assets/` safely ([`crate::PluginManager::asset`]).
//!
//! * **What:** only files of the *active* version, looked up by exact path in the index
//!   built when the plugin started (the request path is never joined onto a filesystem
//!   path, so traversal is impossible by construction). Each file is read with a size cap
//!   and its SHA-256 must still match the digest taken at start, which itself is pinned by
//!   the package digest recorded at install.
//! * **As what:** the content type comes from the file extension through an allow-list of
//!   passive types (raster images, fonts, plain text, CSV, JSON). HTML, SVG, JavaScript,
//!   CSS, XML, PDF and anything unknown are never served, so no plugin can run script or
//!   style in the admin origin. Every response also carries `nosniff`, a `sandbox` content
//!   security policy and `Cross-Origin-Resource-Policy: same-origin`.
//! * **Where:** [`asset_url`] puts the version in the path
//!   (`/plugin-assets/<id>/<version>/<path>`), so responses are cacheable forever
//!   (`immutable`); a request for any other version than the active one is not found.

use corlith_core::MachineName;

/// Largest asset served (larger files stay in the package but are never served).
pub const MAX_ASSET_BYTES: u64 = 8 * 1024 * 1024;

/// Where the kernel mounts plugin assets.
pub const ASSETS_MOUNT: &str = "/plugin-assets/";

/// Extensions served, with their content type. Nothing that browsers execute or render as
/// a document.
pub const ASSET_TYPES: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("avif", "image/avif"),
    ("ico", "image/x-icon"),
    ("woff", "font/woff"),
    ("woff2", "font/woff2"),
    ("txt", "text/plain; charset=utf-8"),
    ("csv", "text/csv; charset=utf-8"),
    ("json", "application/json"),
];

/// The content type an asset path is served with, if it is served at all.
pub fn content_type(path: &str) -> Option<&'static str> {
    let (_, extension) = path.rsplit_once('.')?;
    let extension = extension.to_ascii_lowercase();
    ASSET_TYPES
        .iter()
        .find(|(known, _)| *known == extension)
        .map(|(_, content_type)| *content_type)
}

/// The URL of `path` (relative to `assets/`) of version `version` of plugin `id`.
pub fn asset_url(id: &MachineName, version: &semver::Version, path: &str) -> String {
    format!("{ASSETS_MOUNT}{id}/{version}/{path}")
}

/// One asset, ready to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginAsset {
    pub content_type: &'static str,
    pub body: Vec<u8>,
    /// Every response header to send (content type, caching, hardening).
    pub headers: Vec<(String, String)>,
}

impl PluginAsset {
    pub(crate) fn new(content_type: &'static str, body: Vec<u8>, etag: String) -> Self {
        let headers = [
            ("content-type", content_type.to_owned()),
            (
                "cache-control",
                "public, max-age=31536000, immutable".to_owned(),
            ),
            ("etag", etag),
            ("x-content-type-options", "nosniff".to_owned()),
            (
                "content-security-policy",
                "default-src 'none'; sandbox".to_owned(),
            ),
            ("cross-origin-resource-policy", "same-origin".to_owned()),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
        Self {
            content_type,
            body,
            headers,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_passive_types_are_served() {
        assert_eq!(content_type("img/logo.PNG"), Some("image/png"));
        assert_eq!(content_type("data.json"), Some("application/json"));
        for refused in [
            "index.html",
            "a.htm",
            "logo.svg",
            "app.js",
            "app.mjs",
            "site.css",
            "feed.xml",
            "doc.pdf",
            "page.xhtml",
            "noextension",
            "archive.tar.gz",
            "x.wasm",
        ] {
            assert_eq!(content_type(refused), None, "{refused}");
        }
        let id = MachineName::new("hello").expect("id");
        assert_eq!(
            asset_url(&id, &semver::Version::new(1, 2, 3), "img/a.png"),
            "/plugin-assets/hello/1.2.3/img/a.png"
        );
        let asset = PluginAsset::new("image/png", vec![1], "\"e\"".into());
        assert!(
            asset
                .headers
                .iter()
                .any(|(n, v)| n == "content-security-policy" && v.contains("sandbox"))
        );
    }
}
