//! A theme's stylesheets as a site serves them (filtered, scoped, with its token sheet), for the
//! browser proofs, which compare pages with and without cascade layers:
//!
//! ```text
//! cargo run -p corlith-design --example served_theme -- themes/harbour > crates/corlith-design/samples/themes/harbour.json
//! ```
//!
//! For themes of stylesheets and text alone, as the ones the proofs use are.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

use corlith_theme::{CompiledTheme, ContentCheck, ThemeSettings, ThemeSpec};
use serde_json::{Value, json};

struct TextOnly;

impl ContentCheck for TextOnly {
    fn sniff(&self, _: &[u8]) -> Option<String> {
        Some("text/plain".to_owned())
    }

    fn svg_problem(&self, _: &[u8]) -> Option<String> {
        Some("not checked here".to_owned())
    }
}

/// What is in the layer a sheet is served in. The proofs compare ways to layer the same rules, and
/// put this one round them again (`oneLayer` of `frontend/e2e/design-proofs/layers.ts`).
fn unlayered(css: &str) -> Result<&str, Box<dyn Error>> {
    css.strip_prefix("@layer corlith-protect,corlith-look;@layer corlith-look{")
        .and_then(|css| css.trim_end().strip_suffix('}'))
        .ok_or_else(|| "a sheet that is not in the layer of looks".into())
}

/// `{ id, classes, tokens, stylesheet }` of the theme in `dir` with its own settings.
pub fn served(dir: &Path) -> Result<Value, Box<dyn Error>> {
    let manifest: toml::Table = std::fs::read_to_string(dir.join("plugin.toml"))?.parse()?;
    let id = manifest["id"].as_str().ok_or("the manifest has no id")?;
    let spec: ThemeSpec = manifest["theme"].clone().try_into()?;
    let mut assets = BTreeMap::new();
    for entry in std::fs::read_dir(dir.join("assets"))? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|_| "a file name")?;
        assets.insert(name, std::fs::read(entry.path())?);
    }
    let theme = CompiledTheme::compile(id, "0.0.0", &spec, &assets, &TextOnly)
        .map_err(|problems| format!("{problems:?}"))?;
    let settings = ThemeSettings::default();
    let mut stylesheet = String::new();
    for url in theme.stylesheet_urls() {
        let mut parts = url.rsplitn(3, '/');
        let (path, fingerprint) = (parts.next(), parts.next());
        let file = path
            .zip(fingerprint)
            .and_then(|(path, fingerprint)| theme.file(fingerprint, path))
            .ok_or("a stylesheet outside the theme's top folder")?;
        stylesheet.push_str(unlayered(std::str::from_utf8(&file.bytes)?)?);
    }
    Ok(json!({
        "id": id,
        "classes": settings.classes(&spec),
        "tokens": unlayered(std::str::from_utf8(&theme.tokens(&settings).bytes)?)?,
        "stylesheet": stylesheet,
    }))
}

#[allow(dead_code)] // The test that keeps the sample current includes this file for `served`.
fn main() -> Result<(), Box<dyn Error>> {
    let dir = std::env::args().nth(1).ok_or("name a theme's folder")?;
    println!("{:#}", served(Path::new(&dir))?);
    Ok(())
}
