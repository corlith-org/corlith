//! `corlith scaffold theme|content-type|plugin <name>`: a first version to change, made from what
//! this repository tests anyway. No model is asked and no site is needed.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use corlith_ai::{PluginDraft, WriteOptions, write_draft};
use corlith_core::{Error, Identifier, Result};
use corlith_entity::{FieldDefinition, Subtype};
use corlith_plugin::Manifest;

use crate::{Io, theme};

/// The default theme.
const THEME: &str = include_str!("../../../themes/harbour/plugin.toml");
const THEME_CSS: &str = include_str!("../../../themes/harbour/assets/theme.css");
const THEME_LICENCE: &str = include_str!("../../../themes/harbour/assets/LICENSE.txt");
/// The reference plugin.
const PLUGIN: &str = include_str!("../../../examples/plugins/hello/plugin.toml");
const PLUGIN_LIB: &str = include_str!("../../../examples/plugins/hello/src/lib.rs");

/// `corlith scaffold`.
#[derive(Debug, clap::Subcommand)]
pub enum ScaffoldCommand {
    /// A theme, as a directory with its manifest and stylesheet: a copy of the default one.
    Theme(Asked),
    /// A content type with a summary and a text, as a configuration document to import.
    ContentType {
        /// Its key: lower case letters, digits and `_`, such as `event`.
        name: String,
        /// The directory of configuration files to write it into.
        #[arg(long, value_name = "DIR", default_value = "config")]
        out: PathBuf,
        /// Its name as people read it; none: made from the key.
        #[arg(long, value_name = "TEXT")]
        label: Option<String>,
    },
    /// A plugin with a page, a form and a hook, as `corlith ai build` builds it.
    Plugin(Asked),
}

/// What to call a package, and where it goes.
#[derive(Debug, clap::Args)]
pub struct Asked {
    /// Its id: lower case letters, digits and `_`, such as `my_theme`.
    name: String,
    /// The directory to make; none: one with the id's name, here.
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// Its name as people read it; none: made from the id.
    #[arg(long, value_name = "TEXT")]
    label: Option<String>,
}

/// Run `corlith scaffold …`.
pub fn run(command: &ScaffoldCommand, io: &mut Io<'_>) -> Result<()> {
    match command {
        ScaffoldCommand::Theme(asked) => {
            let (id, dir, label) = asked.read()?;
            new_theme(&id, &dir, &label)?;
            io.line(format!("Wrote the theme to {}", dir.display()))?;
            theme::check(&dir, io)?;
            io.line(format!(
                "Change it, then: corlith plugin pack {0} --out {id}.tar.gz --key <secret key \
                 file>, corlith plugin install ./{id}.tar.gz. Writing themes: \
                 docs/themes/authoring.md.",
                dir.display()
            ))
        }
        ScaffoldCommand::ContentType { name, out, label } => {
            let id = identifier(name)?;
            let label = label_of(&id, label.as_deref())?;
            let file = out.join(format!("subtype.content.{id}.yml"));
            let text = content_type(&id, &label)?;
            fs::create_dir_all(out).map_err(|error| failed(out, &error))?;
            write_new(&file, &text)?;
            io.line(format!("Wrote the content type to {}", file.display()))?;
            io.line(format!(
                "Change its fields, then: corlith config import {} --only subtype.content.{id}",
                out.display()
            ))
        }
        ScaffoldCommand::Plugin(asked) => {
            let (id, dir, label) = asked.read()?;
            write_draft(&plugin(&id, &label)?, &dir, WriteOptions::default())?;
            io.line(format!("Wrote the plugin to {}", dir.display()))?;
            io.line(format!(
                "Change it, then build it in the build container: corlith ai build {} --out \
                 {id}.wasm. Writing plugins, and building one without the container: \
                 docs/plugins/authoring.md.",
                dir.display()
            ))
        }
    }
}

impl Asked {
    fn read(&self) -> Result<(Identifier, PathBuf, String)> {
        let id = identifier(&self.name)?;
        let dir = self
            .out
            .clone()
            .unwrap_or_else(|| PathBuf::from(id.as_str()));
        let label = label_of(&id, self.label.as_deref())?;
        Ok((id, dir, label))
    }
}

fn identifier(name: &str) -> Result<Identifier> {
    Identifier::new(name).map_err(|_| {
        Error::invalid(
            "name",
            "use lower case letters, digits and `_`, with a letter first",
        )
    })
}

/// `given`, or `my_theme` as "My theme".
fn label_of(id: &Identifier, given: Option<&str>) -> Result<String> {
    let Some(label) = given else {
        let words = id.as_str().replace('_', " ");
        let mut chars = words.chars();
        return Ok(chars.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(chars).collect()
        }));
    };
    if label.trim().is_empty() || label.chars().any(char::is_control) {
        return Err(Error::invalid(
            "label",
            "is empty or has control characters",
        ));
    }
    Ok(label.trim().to_owned())
}

fn failed(path: &Path, error: &std::io::Error) -> Error {
    if error.kind() == std::io::ErrorKind::AlreadyExists {
        return Error::conflict(format!(
            "{} exists, and is not written over",
            path.display()
        ));
    }
    Error::storage(format!("{}: {error}", path.display()))
}

/// Write a file that must not be there, not even as a link to nowhere.
fn write_new(path: &Path, text: &str) -> Result<()> {
    fs::File::create_new(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(|error| failed(path, &error))
}

/// `template` with each text in `changes` replaced; each must be in it.
fn changed(template: &str, changes: &[(&str, &str)]) -> Result<String> {
    let mut text = template.replace("\r\n", "\n");
    for (old, new) in changes {
        if !text.contains(old) {
            return Err(Error::internal(format!("the template has no {old:?}")));
        }
        text = text.replace(old, new);
    }
    Ok(text)
}

/// `text` as a string of TOML and of Rust: without control characters JSON's form is both.
fn quoted(text: &str) -> Result<String> {
    serde_json::to_string(text).map_err(Error::internal)
}

fn new_theme(id: &Identifier, dir: &Path, label: &str) -> Result<()> {
    let head = THEME.find("kind = ").unwrap_or_default();
    let manifest = changed(
        &THEME[head..],
        &[
            ("id = \"harbour\"", &format!("id = \"{id}\"")),
            ("name = \"Harbour\"", &format!("name = {}", quoted(label)?)),
            ("Corlith's default theme: a calm", "A calm"),
            ("author = \"The Corlith project\"", "author = \"Your name\""),
        ],
    )?;
    let manifest = format!(
        "# A theme is data only: no code, no capabilities. Check it without a site with\n\
         # `corlith theme check <this directory>`.\n{manifest}"
    );
    let css = changed(
        THEME_CSS,
        &[(
            "/* Harbour: Corlith's default theme.",
            "/* Begun as a copy of Corlith's default theme, Harbour.",
        )],
    )?;
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent).map_err(|error| failed(parent, &error))?;
    }
    fs::create_dir(dir).map_err(|error| failed(dir, &error))?;
    let write = || {
        write_new(&dir.join("plugin.toml"), &manifest)?;
        let assets = dir.join("assets");
        fs::create_dir(&assets).map_err(|error| failed(&assets, &error))?;
        write_new(&assets.join("theme.css"), &css)?;
        write_new(&assets.join("LICENSE.txt"), THEME_LICENCE)
    };
    write().inspect_err(|_| {
        // Made here a moment ago.
        let _ = fs::remove_dir_all(dir);
    })
}

/// The configuration document of a content type.
fn content_type(id: &Identifier, label: &str) -> Result<String> {
    let field = |name: &str, label: &str, ty: &str, description: &str| -> Result<_> {
        let field = FieldDefinition::new(Identifier::new(name)?, label, Identifier::new(ty)?);
        Ok(field.description(description))
    };
    let subtype = Subtype::new(Identifier::new(corlith_kernel::CONTENT)?, id.clone(), label)
        .with_field(field(
            "summary",
            "Summary",
            "long_text",
            "A sentence or two for lists.",
        )?)
        .with_field(field("body", "Text", "formatted_text", "")?);
    let document = serde_yaml_ng::to_string(&subtype).map_err(Error::internal)?;
    Ok(format!(
        "# A content type. Every item has a title besides these fields. The types of fields and\n\
         # their settings: docs/guide/site-builders.md, \"Content types and fields\".\n{document}"
    ))
}

/// The reference plugin under another name.
fn plugin(id: &Identifier, label: &str) -> Result<PluginDraft> {
    let quoted_label = quoted(label)?;
    let camel: String = id
        .as_str()
        .split('_')
        .flat_map(|word| {
            let mut chars = word.chars();
            let first = chars.next().map(|first| first.to_ascii_uppercase());
            first.into_iter().chain(chars)
        })
        .collect();
    let head = PLUGIN.find("id = ").unwrap_or_default();
    let manifest = changed(
        &PLUGIN[head..],
        &[
            ("name = \"Hello\"", &format!("name = {quoted_label}")),
            (
                "author = \"Corlith contributors\"",
                "author = \"Your name\"",
            ),
            ("hello", id.as_str()),
        ],
    )?;
    let manifest = format!(
        "# Everything a plugin does is declared here, and reviewed by the site's administrator\n\
         # before any of its code runs.\n{manifest}"
    );
    let lib = changed(
        PLUGIN_LIB,
        &[
            (
                "The reference Corlith plugin.",
                "Begun with `corlith scaffold plugin`.",
            ),
            ("struct Hello;", &format!("struct {camel}Plugin;")),
            ("for Hello ", &format!("for {camel}Plugin ")),
            (
                "register_plugin!(Hello)",
                &format!("register_plugin!({camel}Plugin)"),
            ),
            (
                "UiDocument::new(\"Hello\")",
                &format!("UiDocument::new({quoted_label})"),
            ),
            ("hello", id.as_str()),
        ],
    )?;
    Manifest::parse(manifest.as_bytes())?;
    Ok(PluginDraft {
        files: BTreeMap::from([
            ("plugin.toml".to_owned(), manifest),
            ("src/lib.rs".to_owned(), lib),
        ]),
        summary: String::new(),
        requested_capabilities: Vec::new(),
        dependencies: Vec::new(),
        capability_changes: None,
        rounds: 0,
        usage: corlith_ai::Usage::default(),
        warnings: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use corlith_ai::DraftCheck as _;
    use corlith_kernel::assistant::PluginManifestCheck;

    use super::*;

    /// Also under names that mean something in the template or in Rust.
    #[tokio::test]
    async fn a_plugin_passes_the_checks_of_a_draft() {
        for name in ["reading_list", "plugin", "hello", "x1"] {
            let id = identifier(name).expect("an id");
            for label in ["Reading list", "The \"best\" \\ one é"] {
                let draft = plugin(&id, label).expect("is made");
                let mut found = corlith_ai::verify_draft(&draft);
                found.extend(PluginManifestCheck.check(&draft).await.expect("checks"));
                assert!(found.is_empty(), "{name}: {found:?}");
                let manifest = Manifest::parse(draft.files["plugin.toml"].as_bytes());
                assert_eq!(manifest.expect("parses").name, label);
            }
        }
    }

    #[test]
    fn a_label_is_made_from_the_name() {
        let id = identifier("press_release").expect("an id");
        assert_eq!(label_of(&id, None).expect("a label"), "Press release");
        label_of(&id, Some("a\nb")).expect_err("a line break");
        for name in ["", "Upper", "1st", "../x", "a b", "-x"] {
            identifier(name).expect_err(name);
        }
    }
}
