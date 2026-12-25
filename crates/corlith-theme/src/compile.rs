//! Compiling a theme: every file of the package checked, stylesheets filtered, everything
//! given a fingerprinted address.
//!
//! A theme carries only stylesheets (the ones its manifest lists), raster images, SVG
//! images (through the strict SVG check), fonts (WOFF2, WOFF, TrueType, OpenType) and plain
//! text (licences). Each file's type is decided by its extension and must agree with its
//! contents ([`ContentCheck`]: the same sniffing media uploads go through). What is served
//! is what this module produced, from the files' bytes at compile time, under
//! `/theme-assets/<id>/<fingerprint>/<path>` where the fingerprint is a digest of the served
//! bytes: an address names one content for ever, so it can be cached as immutable.

use std::collections::BTreeMap;

use corlith_core::{Text, msg};
use sha2::{Digest, Sha256};

use crate::css;
use crate::settings::{ThemeSettings, token_stylesheet};
use crate::spec::{ThemeSpec, is_plain_path};

/// Where theme files are served.
pub const ASSETS_MOUNT: &str = "/theme-assets/";
/// Largest file of a theme.
pub const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
/// Most files in one theme.
pub const MAX_FILES: usize = 256;
/// Largest theme (all files).
pub const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;

/// `css` in the cascade layer Corlith's own rules are in (`frontend/src/styles/app.css`): the two
/// win and lose among themselves as if neither were in one, the protections (the first layer) win
/// over both, and the sheet of a design, which is in none, wins over them without strong
/// selectors. A theme cannot write `@layer` itself ([`css::filter`]).
fn layered(css: &str) -> Vec<u8> {
    format!("@layer corlith-protect,corlith-look;@layer corlith-look{{{css}}}").into_bytes()
}

/// What the bytes of a file are, as the media pipeline judges them.
pub trait ContentCheck {
    /// The type `bytes` are (a MIME type such as `image/png`), `None` when unknown or
    /// dangerous.
    fn sniff(&self, bytes: &[u8]) -> Option<String>;
    /// Why an SVG document is refused; `None` when it passes the strict check.
    fn svg_problem(&self, bytes: &[u8]) -> Option<String>;
}

/// The type served for a file extension, and the sniffed type it must agree with.
fn file_type(path: &str) -> Option<(&'static str, Kind)> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "css" => ("text/css; charset=utf-8", Kind::Stylesheet),
        "png" => ("image/png", Kind::Image("image/png")),
        "jpg" | "jpeg" => ("image/jpeg", Kind::Image("image/jpeg")),
        "gif" => ("image/gif", Kind::Image("image/gif")),
        "webp" => ("image/webp", Kind::Image("image/webp")),
        "avif" => return None,
        "svg" => ("image/svg+xml", Kind::Svg),
        "woff2" => ("font/woff2", Kind::Font(b"wOF2")),
        "woff" => ("font/woff", Kind::Font(b"wOFF")),
        "ttf" => ("font/ttf", Kind::Font(b"\x00\x01\x00\x00")),
        "otf" => ("font/otf", Kind::Font(b"OTTO")),
        "txt" => ("text/plain; charset=utf-8", Kind::Text),
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Stylesheet,
    Image(&'static str),
    Svg,
    Font(&'static [u8; 4]),
    Text,
}

/// One file as served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeFile {
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
    /// The first 16 hex digits of the SHA-256 of `bytes`.
    pub fingerprint: String,
}

impl ThemeFile {
    fn new(content_type: &'static str, bytes: Vec<u8>) -> Self {
        let fingerprint = hex::encode(&Sha256::digest(&bytes)[..8]);
        Self {
            content_type,
            bytes,
            fingerprint,
        }
    }

    /// Whether a stylesheet may point at this file (`url()`): images and fonts.
    fn referable(&self) -> bool {
        self.content_type.starts_with("image/") || self.content_type.starts_with("font/")
    }
}

/// A theme ready to serve: its declaration and its checked files.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledTheme {
    pub id: String,
    pub version: String,
    pub spec: ThemeSpec,
    /// By path under `assets/`.
    files: BTreeMap<String, ThemeFile>,
}

/// The address of `path` of theme `id` with `fingerprint`.
pub fn asset_url(id: &str, fingerprint: &str, path: &str) -> String {
    format!("{ASSETS_MOUNT}{id}/{fingerprint}/{path}")
}

/// Resolve a stylesheet's `url()` (relative to the stylesheet at `from`) to a path of the
/// package.
fn resolve_path(from: &str, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("an empty address".to_owned());
    }
    if raw.contains([':', '?', '#', '\\', '%', ' ', '\t', '\n']) || raw.starts_with('/') {
        return Err("only files of the theme, named by a relative path".to_owned());
    }
    let mut segments: Vec<&str> = from.split('/').collect();
    segments.pop();
    for segment in raw.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.pop().is_none() {
                    return Err("the path leaves the theme".to_owned());
                }
            }
            segment => segments.push(segment),
        }
    }
    let path = segments.join("/");
    if !is_plain_path(&path) {
        return Err("not a plain path".to_owned());
    }
    Ok(path)
}

impl CompiledTheme {
    /// Check and compile theme `id` `version` from its declaration and its files (paths
    /// under `assets/`). Every problem is reported, by file.
    pub fn compile(
        id: &str,
        version: &str,
        spec: &ThemeSpec,
        assets: &BTreeMap<String, Vec<u8>>,
        check: &dyn ContentCheck,
    ) -> Result<Self, Vec<Text>> {
        let mut problems = Vec::new();
        if assets.len() > MAX_FILES {
            problems.push(msg!("theme-files-count", max = MAX_FILES).into());
        }
        let total: usize = assets.values().map(Vec::len).sum();
        if total > MAX_TOTAL_BYTES {
            problems.push(msg!("theme-total-size", max = MAX_TOTAL_BYTES / 1024 / 1024).into());
        }
        let mut files: BTreeMap<String, ThemeFile> = BTreeMap::new();
        let mut sheets: Vec<(&String, &Vec<u8>)> = Vec::new();
        for (path, bytes) in assets {
            if !is_plain_path(path) {
                problems.push(msg!("theme-file-name", path = path.as_str()).into());
                continue;
            }
            if bytes.len() > MAX_FILE_BYTES {
                problems.push(
                    msg!(
                        "theme-file-too-large",
                        path = path.as_str(),
                        max = MAX_FILE_BYTES / 1024 / 1024
                    )
                    .into(),
                );
                continue;
            }
            let Some((content_type, kind)) = file_type(path) else {
                problems.push(msg!("theme-file-kind", path = path.as_str()).into());
                continue;
            };
            match kind {
                Kind::Stylesheet => {
                    if spec.stylesheets.contains(path) {
                        sheets.push((path, bytes));
                    } else {
                        problems
                            .push(msg!("theme-stylesheet-unlisted", path = path.as_str()).into());
                    }
                    continue;
                }
                Kind::Image(expected) => {
                    if check.sniff(bytes).as_deref() != Some(expected) {
                        problems.push(
                            msg!(
                                "theme-image-mismatch",
                                path = path.as_str(),
                                expected = expected
                            )
                            .into(),
                        );
                        continue;
                    }
                }
                Kind::Svg => {
                    if check.sniff(bytes).as_deref() != Some("image/svg+xml") {
                        problems.push(msg!("theme-not-svg", path = path.as_str()).into());
                        continue;
                    }
                    if let Some(problem) = check.svg_problem(bytes) {
                        problems.push(
                            msg!(
                                "theme-file-problem",
                                path = path.as_str(),
                                problem = problem.to_string()
                            )
                            .into(),
                        );
                        continue;
                    }
                }
                Kind::Font(magic) => {
                    if bytes.get(..4) != Some(magic.as_slice())
                        && !(magic == b"\x00\x01\x00\x00" && bytes.get(..4) == Some(b"true"))
                    {
                        problems.push(msg!("theme-font-mismatch", path = path.as_str()).into());
                        continue;
                    }
                }
                Kind::Text => {
                    if check.sniff(bytes).as_deref() != Some("text/plain") {
                        problems.push(msg!("theme-not-plain-text", path = path.as_str()).into());
                        continue;
                    }
                }
            }
            files.insert(path.clone(), ThemeFile::new(content_type, bytes.clone()));
        }
        for sheet in &spec.stylesheets {
            if !assets.contains_key(sheet) {
                problems.push(msg!("theme-stylesheet-missing", sheet = sheet.as_str()).into());
            }
        }
        for font in &spec.fonts {
            match files.get(&font.file) {
                Some(file) if file.content_type.starts_with("font/") => {}
                Some(_) => {
                    problems.push(msg!("theme-not-a-font", path = font.file.as_str()).into())
                }
                None => {
                    problems.push(msg!("theme-font-missing", path = font.file.as_str()).into());
                }
            }
        }
        // Stylesheets last: their `url()`s point at the files above.
        let referable: BTreeMap<String, String> = files
            .iter()
            .filter(|(_, file)| file.referable())
            .map(|(path, file)| (path.clone(), asset_url(id, &file.fingerprint, path)))
            .collect();
        for (path, bytes) in sheets {
            let resolve = |raw: &str| -> Result<String, String> {
                let target = resolve_path(path, raw)?;
                referable
                    .get(&target)
                    .cloned()
                    .ok_or_else(|| format!("`{target}` is not an image or font of the theme"))
            };
            match css::filter(bytes, &resolve) {
                Ok(out) => {
                    files.insert(
                        path.clone(),
                        ThemeFile::new("text/css; charset=utf-8", layered(&out)),
                    );
                }
                Err(found) => {
                    for problem in found {
                        problems.push(
                            msg!(
                                "theme-file-problem",
                                path = path.as_str(),
                                problem = problem.to_string()
                            )
                            .into(),
                        );
                    }
                }
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Self {
            id: id.to_owned(),
            version: version.to_owned(),
            spec: spec.clone(),
            files,
        })
    }

    /// The file served at `fingerprint`/`path`, if this theme has it.
    pub fn file(&self, fingerprint: &str, path: &str) -> Option<&ThemeFile> {
        self.files
            .get(path)
            .filter(|file| file.fingerprint == fingerprint)
    }

    /// The addresses of the theme's stylesheets, in order.
    pub fn stylesheet_urls(&self) -> Vec<String> {
        self.spec
            .stylesheets
            .iter()
            .filter_map(|sheet| {
                self.files
                    .get(sheet)
                    .map(|file| asset_url(&self.id, &file.fingerprint, sheet))
            })
            .collect()
    }

    /// The token stylesheet for `settings` (see [`token_stylesheet`]).
    pub fn tokens(&self, settings: &ThemeSettings) -> ThemeFile {
        let font_urls: BTreeMap<String, String> = self
            .spec
            .fonts
            .iter()
            .filter_map(|font| {
                self.files.get(&font.file).map(|file| {
                    (
                        font.file.clone(),
                        asset_url(&self.id, &file.fingerprint, &font.file),
                    )
                })
            })
            .collect();
        let css = token_stylesheet(
            &self.spec,
            &settings.effective_tokens(&self.spec),
            settings.effective_dark(&self.spec).as_ref(),
            &font_urls,
        );
        ThemeFile::new("text/css; charset=utf-8", layered(&css))
    }

    /// The token stylesheet of the credential pages for `settings` (see
    /// [`crate::settings::account_token_stylesheet`]).
    pub fn account_tokens(&self, settings: &ThemeSettings) -> ThemeFile {
        let css = crate::settings::account_token_stylesheet(
            &settings.effective_tokens(&self.spec),
            settings.effective_dark(&self.spec).as_ref(),
        );
        ThemeFile::new("text/css; charset=utf-8", layered(&css))
    }

    /// Paths and sizes of every file (for the admin's review of a theme).
    pub fn inventory(&self) -> Vec<(String, &'static str, usize)> {
        self.files
            .iter()
            .map(|(path, file)| (path.clone(), file.content_type, file.bytes.len()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every sheet a theme gives is in the look's layer, which comes after the protections'.
    #[test]
    fn sheets_are_in_the_layer_after_the_protections() {
        let css = String::from_utf8(layered(".corlith-themed a{color:red}")).expect("utf-8");
        assert_eq!(
            css,
            "@layer corlith-protect,corlith-look;@layer corlith-look{.corlith-themed a{color:red}}"
        );
    }

    /// A stand-in for the media pipeline's sniffing.
    struct Sniff;

    impl ContentCheck for Sniff {
        fn sniff(&self, bytes: &[u8]) -> Option<String> {
            Some(
                if bytes.starts_with(b"\x89PNG") {
                    "image/png"
                } else if bytes.starts_with(b"<svg") {
                    "image/svg+xml"
                } else if bytes.starts_with(b"<html") || bytes.starts_with(b"#!") {
                    return None;
                } else {
                    "text/plain"
                }
                .to_owned(),
            )
        }

        fn svg_problem(&self, bytes: &[u8]) -> Option<String> {
            String::from_utf8_lossy(bytes)
                .contains("<script")
                .then(|| "contains a script".to_owned())
        }
    }

    fn spec(text: &str) -> ThemeSpec {
        toml::from_str(text).expect("parses")
    }

    fn files(entries: &[(&str, &[u8])]) -> BTreeMap<String, Vec<u8>> {
        entries
            .iter()
            .map(|(path, bytes)| ((*path).to_owned(), bytes.to_vec()))
            .collect()
    }

    #[test]
    fn a_theme_compiles_with_fingerprinted_addresses() {
        let spec = spec(
            "stylesheets = [\"css/theme.css\"]\n[[fonts]]\nfamily = \"H\"\nfile = \"fonts/h.woff2\"",
        );
        let theme = CompiledTheme::compile(
            "harbour",
            "1.0.0",
            &spec,
            &files(&[
                ("css/theme.css", b".hero{background:url(../img/bg.png)}"),
                ("img/bg.png", b"\x89PNG...."),
                ("fonts/h.woff2", b"wOF2...."),
                ("LICENSE.txt", b"MIT"),
            ]),
            &Sniff,
        )
        .expect("compiles");
        let urls = theme.stylesheet_urls();
        assert_eq!(urls.len(), 1);
        let (fingerprint, path) = urls[0]
            .strip_prefix("/theme-assets/harbour/")
            .and_then(|rest| rest.split_once('/'))
            .expect("shape");
        let css = theme.file(fingerprint, path).expect("served");
        let text = String::from_utf8(css.bytes.clone()).expect("utf-8");
        let text = text
            .strip_prefix("@layer corlith-protect,corlith-look;@layer corlith-look{")
            .and_then(|text| text.strip_suffix('}'))
            .expect("in the look's layer");
        assert!(
            text.starts_with(".corlith-themed .hero{background:url(\"/theme-assets/harbour/"),
            "{text}"
        );
        assert!(text.ends_with("/img/bg.png\")}"));
        assert!(theme.file("0000000000000000", path).is_none());
        let tokens =
            String::from_utf8(theme.tokens(&ThemeSettings::default()).bytes).expect("utf-8");
        assert!(tokens.contains("@font-face{font-family:\"H\";src:url(\"/theme-assets/harbour/"));
    }

    #[test]
    fn hostile_packages_are_refused_with_every_reason() {
        let spec = spec(
            "stylesheets = [\"theme.css\", \"missing.css\"]\n[[fonts]]\nfamily = \"F\"\nfile = \"f.woff2\"",
        );
        let problems = CompiledTheme::compile(
            "t",
            "1.0.0",
            &spec,
            &files(&[
                (
                    "theme.css",
                    b"a{background:url(https://evil.example/x.png)}",
                ),
                ("extra.css", b"a{color:red}"),
                ("app.js", b"alert(1)"),
                ("page.html", b"<html>"),
                ("logo.svg", b"<svg><script>alert(1)</script></svg>"),
                ("fake.png", b"<html><script>"),
                ("f.woff2", b"<svg onload=alert(1)>"),
                ("x.txt", b"#!/bin/sh"),
            ]),
            &Sniff,
        )
        .expect_err("refused");
        let all = problems.join("\n");
        for expected in [
            "`theme.css` line 1: url(`https://evil.example/x.png`)",
            "`extra.css` is a stylesheet the manifest does not list",
            "`app.js`: a theme carries only",
            "`page.html`: a theme carries only",
            "`logo.svg` contains a script",
            "`fake.png` is not the image its name says",
            "`f.woff2` is not the font its name says",
            "`x.txt` is not plain text",
            "the stylesheet `missing.css` is not in the package",
            "the font file `f.woff2` is not in the package",
        ] {
            assert!(all.contains(expected), "missing {expected:?} in\n{all}");
        }
    }

    #[test]
    fn stylesheet_urls_cannot_leave_the_package_or_name_non_media() {
        for (raw, ok) in [
            ("img/a.png", true),
            ("./img/a.png", true),
            ("sub/../img/a.png", true),
            ("../a.png", false),
            ("/img/a.png", false),
            ("img/a.png?x", false),
            ("img/a.png#x", false),
            ("img%2fa.png", false),
            ("img\\a.png", false),
            ("http://x/a.png", false),
        ] {
            assert_eq!(resolve_path("theme.css", raw).is_ok(), ok, "{raw}");
        }
        let spec = spec("stylesheets = [\"a.css\"]");
        let problems = CompiledTheme::compile(
            "t",
            "1.0.0",
            &spec,
            &files(&[
                ("a.css", b"a{background:url(notes.txt)}"),
                ("notes.txt", b"hi"),
            ]),
            &Sniff,
        )
        .expect_err("refused");
        assert!(problems[0].contains("is not an image or font of the theme"));
    }

    #[test]
    fn unsafe_names_and_sizes_are_refused() {
        let spec = spec("");
        let big = vec![b'a'; MAX_FILE_BYTES + 1];
        let problems = CompiledTheme::compile(
            "t",
            "1.0.0",
            &spec,
            &files(&[("a b.png", b"\x89PNG"), ("big.txt", &big)]),
            &Sniff,
        )
        .expect_err("refused");
        assert_eq!(problems.len(), 2);
    }
}
