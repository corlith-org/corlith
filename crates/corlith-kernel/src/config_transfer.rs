//! Configuration export and import: as one archive (`.tar.gz` of `<name>.yml` files, the
//! layout `ConfigStore::export_to_dir` writes) from the admin, or as a directory from the
//! command line — **one planner and one set of checks for both**.
//!
//! # Namespaces and who owns them
//!
//! Configuration is partitioned into namespaces ([`NAMESPACES`]), each owned by a
//! permission:
//!
//! | Namespace | Owner | Checked against |
//! |---|---|---|
//! | `system.site` | `config.administer` | the site settings schema |
//! | `subtype.*` | `structure.administer` | the subtype schema (fields, references) |
//! | `plugin.<id>.<key>` | `plugin.administer` | that installed plugin's manifest |
//! | `text.format.*` | `text.administer` | a text format that compiles; widening one needs full authority (`crate::text::check_import`) |
//! | `paths.settings`, `paths.pattern.*` | `paths.administer` | path settings (`robots.txt` checked); patterns with known tokens only, an alias pattern not starting with a reserved prefix |
//! | `menu.*` | `menus.administer` | a menu passing every check of the menu editor (bounded, link targets checked), stored as the editor would (`ConfigSchema::normalised`); no more menus than the editor makes |
//! | `language.settings` | `languages.administer` | the languages (BCP 47 codes, prefixes that take no route, a site language that is enabled); a language content is written in cannot be removed (`crate::language::check_import`) |
//! | `presentation.*`, `entry_form.*` | `structure.administer` | known presenters and inputs with valid settings, named like their document; against the subtype (imported or stored): its fields, types that fit, no required field hidden from a form (`crate::display::check_import`) |
//! | `theme.placements` | `placements.administer` | placements of a fixed shape (kinds, zones, conditions, bounds); what a piece names is checked when saved through the admin and tolerated when missing (the piece is left out) |
//! | `design.site` | `design.site.administer` | the site's styles: typed values only (`crate::design::site::DocumentSchema`), fonts the theme the site will have brings (`crate::design::site::check_import`) |
//! | `theme.site`, `theme.settings.*` | `themes.administer` | the site's theme by id; settings with the settings' shape, against the theme's declaration when it is running (`crate::themes::DocumentSchema`) |
//! | `stage_set.*` | `stages.administer` | a stage set of a fixed shape (stages, a starting stage that is not live, moves between existing stages, bounded); against the content types it covers (imported or stored; each covered by one set) and the items in the database: no stage in use removed or made live or not live, no content type with pending versions taken out (`crate::stages::config::check_import`) |
//! | `listing.*` | `listings.administer` | a listing of a fixed shape (bounded criteria, typed values, allow-listed visitor filters); against the subtypes it covers (imported or stored) and the presentation it names; a page path no alias, redirect, reserved prefix or other listing holds (`crate::listings::check_import`) |
//! | `search.settings` | `search.administer` | the search settings (searched types of `content` and `term`, bounded); against the subtypes they name (imported or stored): fields that exist and hold text (`crate::search::check_import`) |
//! | `media.renditions` | `media.administer` | the image renditions (bounded, each valid; unused where `[media] renditions` decides); none removed that a presentation or an entry form will name (`crate::renditions::check_import`) |
//! | `config_translation.<language key>.<original>` | `language.<language key>.translate_configuration` | an overlay of `{ texts }` (`corlith_entity::config_translation`): a language the site will have (not the site language), an original that will exist, only the keys its schema marks, plain text fit for each, formats the importer may use (`crate::language::configuration::check_import`); an export holds only what its original still marks |
//! | `system.module.*` | site-local: never exported, imported or deleted by an import | — |
//!
//! Documents of no registered namespace are neither exported nor imported, and an import
//! leaves them as they are.
//!
//! * **Export** ([`export_documents`]) contains only the namespaces the actor administers.
//!   Documents marked secret (`ConfigStore::mark_secret`) carry [`REDACTED`] instead of
//!   their value for everyone but the command-line operator.
//! * **Import** ([`crate::governance::import_config`]) is a change of authority-bearing
//!   configuration and runs through the authority gate: under its lock, in one
//!   transaction, audited. It is authoritative for the namespaces the actor administers
//!   (within them the store is made to match the documents: created, updated, deleted);
//!   other namespaces are left alone. A document in a namespace the actor does not
//!   administer refuses the whole import (403); a document of no registered namespace or
//!   a site-local one is refused as invalid; every document is validated against its
//!   namespace's schema before anything changes. [`REDACTED`] for a secret keeps the
//!   stored value. The command-line operator has full authority, but goes through the same
//!   planner and checks.
//!
//! # Reading an uploaded archive
//!
//! [`read_archive`] uses the one hardened archive reader (`corlith_plugin::archive`): in
//! memory, with hard caps (compressed size, decompressed total, per-file size, entry
//! count), its shared path policy (no links, directories, special entries, `..`, absolute
//! paths, drive letters, hidden names or case-insensitive duplicates), and on top of that
//! only regular files directly at the top level whose name is `<config name>.yml`, the
//! config name checked by the store's own `validate_config_name`. Nothing from the archive
//! is used as a path except those validated names, and files are only written into a
//! fresh private temporary directory.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use corlith_core::{Error, Message, Result, msg};
use corlith_entity::{REDACTED, validate_config_name};
use corlith_plugin::ArchiveLimits;
use corlith_plugin::archive::{ArchivePolicy, read_tar_gz};
use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::context::AppContext;
use crate::governance::{Actor, Authority, said};
use crate::keys::Viewer;

/// File name offered for the download.
pub const ARCHIVE_FILE_NAME: &str = "configuration.tar.gz";
/// Largest accepted archive (compressed).
pub const MAX_ARCHIVE_BYTES: usize = 4 * 1024 * 1024;
/// Largest accepted total of the decompressed files.
pub const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
/// Largest accepted single document file.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Most entries an archive may hold.
pub const MAX_ENTRIES: usize = 4096;
/// Longest accepted file name in an archive.
pub const MAX_NAME_BYTES: usize = 255;
/// Field key of archive problems.
pub const FIELD: &str = "archive";
const EXTENSION: &str = ".yml";
/// Prefixes of site-local documents (see the module documentation).
pub const SITE_LOCAL_PREFIXES: &[&str] = &["system.module."];

/// Who owns a namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// Administered by holders of this permission.
    Permission(&'static str),
    /// Describes this installation: never exported, imported or deleted by an import.
    SiteLocal,
    /// Overlays of configuration translation: each language's are administered by the holders
    /// of that language's `language.<key>.translate_configuration`.
    PerLanguage,
}

/// A configuration namespace: the documents named `prefix` (when `exact`) or starting
/// with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Namespace {
    pub prefix: &'static str,
    pub exact: bool,
    pub owner: Owner,
}

/// The registered namespaces (see the module documentation).
pub const NAMESPACES: &[Namespace] = &[
    Namespace {
        prefix: "system.module.",
        exact: false,
        owner: Owner::SiteLocal,
    },
    Namespace {
        prefix: crate::context::SITE_CONFIG,
        exact: true,
        owner: Owner::Permission("config.administer"),
    },
    Namespace {
        prefix: "subtype.",
        exact: false,
        owner: Owner::Permission("structure.administer"),
    },
    Namespace {
        prefix: "plugin.",
        exact: false,
        owner: Owner::Permission("plugin.administer"),
    },
    Namespace {
        prefix: crate::text::FORMAT_PREFIX,
        exact: false,
        owner: Owner::Permission(crate::text::TEXT_ADMINISTER),
    },
    Namespace {
        prefix: "paths.",
        exact: false,
        owner: Owner::Permission(crate::paths::PATHS_ADMINISTER),
    },
    Namespace {
        prefix: corlith_paths::menu::MENU_PREFIX,
        exact: false,
        owner: Owner::Permission(crate::paths::MENUS_ADMINISTER),
    },
    // Presentations and entry forms describe how subtypes are shown and edited: structure.
    Namespace {
        prefix: corlith_display::PRESENTATION_PREFIX,
        exact: false,
        owner: Owner::Permission("structure.administer"),
    },
    Namespace {
        prefix: corlith_display::ENTRY_FORM_PREFIX,
        exact: false,
        owner: Owner::Permission("structure.administer"),
    },
    // The pieces in the zones (before `theme.`: the first match decides).
    Namespace {
        prefix: corlith_theme::placements::PLACEMENTS_DOCUMENT,
        exact: true,
        owner: Owner::Permission(crate::themes::placements::PLACEMENTS_ADMINISTER),
    },
    // The site's theme and theme settings.
    Namespace {
        prefix: crate::themes::DOCUMENT_PREFIX,
        exact: false,
        owner: Owner::Permission(crate::themes::THEMES_ADMINISTER),
    },
    // The site's styles for designs.
    Namespace {
        prefix: crate::design::site::SITE_DOCUMENT,
        exact: true,
        owner: Owner::Permission(crate::design::site::DESIGN_SITE_ADMINISTER),
    },
    // Publishing settings (the site's time zone for schedules).
    Namespace {
        prefix: crate::editorial::SETTINGS_DOCUMENT,
        exact: true,
        owner: Owner::Permission(crate::editorial::PUBLISHING_ADMINISTER),
    },
    // How long a link that shares a preview may last.
    Namespace {
        prefix: crate::editorial::share::SHARE_DOCUMENT,
        exact: true,
        owner: Owner::Permission(crate::editorial::PUBLISHING_ADMINISTER),
    },
    // The site's languages.
    Namespace {
        prefix: crate::language::SETTINGS_DOCUMENT,
        exact: true,
        owner: Owner::Permission(crate::language::LANGUAGES_ADMINISTER),
    },
    // Review stages of content types.
    Namespace {
        prefix: crate::stages::DOCUMENT_PREFIX,
        exact: false,
        owner: Owner::Permission(crate::stages::STAGES_ADMINISTER),
    },
    // Listings: saved queries with their pages, feeds and web API reads.
    Namespace {
        prefix: corlith_listing::DOCUMENT_PREFIX,
        exact: false,
        owner: Owner::Permission(crate::listings::LISTINGS_ADMINISTER),
    },
    // What search covers.
    Namespace {
        prefix: corlith_search::settings::DOCUMENT,
        exact: true,
        owner: Owner::Permission(crate::search::SEARCH_ADMINISTER),
    },
    // What of the account cards is public.
    Namespace {
        prefix: crate::cards::SETTINGS_DOCUMENT,
        exact: true,
        owner: Owner::Permission(crate::cards::CARDS_ADMINISTER),
    },
    // The outside services whose films play on the site's pages.
    Namespace {
        prefix: crate::films::DOCUMENT,
        exact: true,
        owner: Owner::Permission(crate::media::MEDIA_ADMINISTER),
    },
    // The image renditions of the media library.
    Namespace {
        prefix: crate::renditions::DOCUMENT,
        exact: true,
        owner: Owner::Permission(crate::media::MEDIA_ADMINISTER),
    },
    // Configuration translation: the overlays of each language.
    Namespace {
        prefix: corlith_entity::OVERLAY_PREFIX,
        exact: false,
        owner: Owner::PerLanguage,
    },
];

/// The namespace document `name` belongs to, if any.
pub fn namespace(name: &str) -> Option<&'static Namespace> {
    NAMESPACES.iter().find(|namespace| {
        if namespace.exact {
            name == namespace.prefix
        } else {
            name.starts_with(namespace.prefix)
        }
    })
}

pub fn is_site_local(name: &str) -> bool {
    namespace(name).is_some_and(|namespace| namespace.owner == Owner::SiteLocal)
}

/// Whether `authority` administers document `name`: its namespace is registered, not
/// site-local, and its owning permission is held.
pub(crate) fn administers(authority: &Authority, name: &str) -> bool {
    match namespace(name).map(|namespace| namespace.owner) {
        Some(Owner::Permission(permission)) => authority.holds(permission),
        Some(Owner::PerLanguage) => crate::language::configuration::document_permission(name)
            .is_some_and(|permission| authority.holds(&permission)),
        Some(Owner::SiteLocal) | None => false,
    }
}

/// "`name`: no registered schema" (a document this site does not import).
fn not_imported(name: &str) -> Message {
    msg!("kernel-config-not-imported", name = name)
}

/// Importing document `name` needs `permission`.
fn import_needs(name: &str, permission: &str) -> Message {
    msg!(
        "kernel-config-import-needs",
        name = name,
        permission = permission
    )
}

/// What is wrong with document `name`.
fn document_problem(name: &str, problem: &str) -> Message {
    msg!(
        "kernel-config-document-problem",
        name = name,
        problem = problem
    )
}

fn invalid(message: impl Into<corlith_core::Text>) -> Error {
    Error::invalid(FIELD, message)
}

/// A validated uploaded archive: config name → YAML file bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigArchive {
    files: BTreeMap<String, Vec<u8>>,
    digest: String,
}

impl ConfigArchive {
    /// Hex SHA-256 of the uploaded bytes: what a confirmation must name.
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// The config names in the archive, sorted.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }
}

/// Hex SHA-256 of `bytes`.
pub fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The limits of an uploaded archive, for the shared archive reader.
pub fn archive_limits() -> ArchiveLimits {
    ArchiveLimits {
        max_compressed_bytes: MAX_ARCHIVE_BYTES,
        max_entries: MAX_ENTRIES,
        max_file_bytes: MAX_FILE_BYTES,
        max_total_bytes: MAX_TOTAL_BYTES,
        max_path_bytes: MAX_NAME_BYTES,
        max_depth: 1,
    }
}

/// Check and read an uploaded archive (see the module documentation).
pub fn read_archive(bytes: &[u8]) -> Result<ConfigArchive> {
    if bytes.is_empty() {
        return Err(invalid(msg!("kernel-config-choose-archive")));
    }
    let policy = ArchivePolicy::new(FIELD, archive_limits()).files_only();
    let contents = read_tar_gz(bytes, &policy, |path, _kind| {
        let name = path
            .strip_suffix(EXTENSION)
            .filter(|name| validate_config_name(name).is_ok())
            .ok_or("not a configuration file name (`<name>.yml` at the top level)")?;
        if is_site_local(name) {
            return Err(
                "describes the installation it came from and cannot be imported".to_owned(),
            );
        }
        Ok(())
    })?;
    let files = contents
        .files
        .into_iter()
        .filter_map(|(path, data)| Some((path.strip_suffix(EXTENSION)?.to_owned(), data)))
        .collect();
    Ok(ConfigArchive {
        files,
        digest: digest(bytes),
    })
}

/// Every document the actor may export: those of the namespaces it administers, secrets
/// redacted for everyone but the command-line operator, content named by its key where it has one
/// and the actor may view it (`crate::config_keys`).
pub async fn export_documents(ctx: &AppContext, actor: &Actor) -> Result<BTreeMap<String, Value>> {
    let authority = crate::governance::authority_now(ctx, actor).await?;
    let mut documents = export_documents_within(ctx, &authority, actor.is_operator()).await?;
    let principal = crate::paths::viewer_of(ctx, actor).await?;
    crate::config_keys::by_key(ctx, Viewer::from(&principal), &mut documents).await?;
    Ok(documents)
}

/// [`export_documents`] for `authority` — an actor's, or narrower (a tool's caller narrowed to
/// its token's scope: ARCHITECTURE "Tools") —, secrets revealed only with `reveal` (the
/// command-line operator), and every value as stored: content is named by its id.
pub async fn export_documents_within(
    ctx: &AppContext,
    authority: &Authority,
    reveal: bool,
) -> Result<BTreeMap<String, Value>> {
    crate::plugins::mark_secret_settings(ctx).await?;
    let stored = ctx.config.list("").await?;
    // Overlays are held to their originals as stored (every original, also one the actor
    // does not export), so what an export holds imports again.
    let mut overlays: BTreeMap<String, Value> = stored
        .iter()
        .filter(|(name, _)| {
            !name.starts_with(corlith_entity::OVERLAY_PREFIX) || administers(authority, name)
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let languages = ctx.languages.settings().await?;
    crate::language::configuration::prune_export(&ctx.config, &languages, &mut overlays);
    Ok(stored
        .into_iter()
        .filter(|(name, _)| administers(authority, name))
        .filter_map(|(name, value)| {
            let value = if name.starts_with(corlith_entity::OVERLAY_PREFIX) {
                overlays.get(&name)?.clone()
            } else if ctx.config.is_secret(&name) && !reveal {
                Value::String(REDACTED.to_owned())
            } else {
                value
            };
            Some((name, value))
        })
        .collect())
}

/// The documents the actor may export, as YAML files (name → bytes).
async fn export_files(ctx: &AppContext, actor: &Actor) -> Result<BTreeMap<String, Vec<u8>>> {
    export_documents(ctx, actor)
        .await?
        .into_iter()
        .map(|(name, value)| {
            let yaml = serde_yaml_ng::to_string(&value).map_err(Error::internal)?;
            Ok((format!("{name}{EXTENSION}"), yaml.into_bytes()))
        })
        .collect()
}

/// The documents the actor may export, as an archive.
pub async fn export_archive(ctx: &AppContext, actor: &Actor) -> Result<Vec<u8>> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    for (file, data) in export_files(ctx, actor).await? {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(0);
        builder
            .append_data(&mut header, &file, data.as_slice())
            .map_err(Error::internal)?;
    }
    let mut encoder = builder.into_inner().map_err(Error::internal)?;
    encoder.flush().map_err(Error::internal)?;
    encoder.finish().map_err(Error::internal)
}

/// Write the documents the actor may export to `dir` as `<name>.yml`, creating `dir` if
/// needed and removing other `.yml` files, so the directory mirrors the export. Returns the
/// number of files written.
pub async fn export_to_dir(ctx: &AppContext, actor: &Actor, dir: &Path) -> Result<usize> {
    write_dir(dir, &export_documents(ctx, actor).await?)
}

/// Write `documents` (name → value) to `dir` as `<name>.yml`, creating `dir` if needed and
/// removing other `.yml` files, so the directory mirrors them. Returns the number of files
/// written. Every name must be a config name.
pub fn write_dir(dir: &Path, documents: &BTreeMap<String, Value>) -> Result<usize> {
    let files: BTreeMap<String, Vec<u8>> = documents
        .iter()
        .map(|(name, value)| {
            validate_config_name(name)?;
            let yaml = serde_yaml_ng::to_string(value).map_err(Error::internal)?;
            Ok((format!("{name}{EXTENSION}"), yaml.into_bytes()))
        })
        .collect::<Result<_>>()?;
    std::fs::create_dir_all(dir).map_err(Error::storage)?;
    for entry in std::fs::read_dir(dir).map_err(Error::storage)? {
        let path = entry.map_err(Error::storage)?.path();
        let stale = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(EXTENSION) && !files.contains_key(name));
        if stale {
            std::fs::remove_file(&path).map_err(Error::storage)?;
        }
    }
    for (file, data) in &files {
        // `file` is a validated config name plus the extension: a plain file name.
        std::fs::write(dir.join(file), data).map_err(Error::storage)?;
    }
    Ok(files.len())
}

/// Configuration documents to import, parsed (name → value).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Documents(pub(crate) BTreeMap<String, Value>);

impl Documents {
    /// Parse every file of an uploaded archive. YAML errors are reported on [`FIELD`].
    pub fn from_archive(archive: &ConfigArchive) -> Result<Self> {
        let mut documents = BTreeMap::new();
        let mut problems = Vec::new();
        for (name, data) in &archive.files {
            match serde_yaml_ng::from_slice::<Value>(data) {
                Ok(value) => {
                    documents.insert(name.clone(), value);
                }
                Err(error) => problems.push(said(msg!(
                    "kernel-config-invalid-yaml",
                    name = name,
                    error = error.to_string()
                ))),
            }
        }
        if problems.is_empty() {
            Ok(Self(documents))
        } else {
            Err(invalid(problems.join("; ")))
        }
    }

    /// Read every `<name>.yml` file of `dir` (other files are ignored; a `.yml` file whose
    /// stem is not a config name is an error).
    pub fn from_dir(dir: &Path) -> Result<Self> {
        let mut documents = BTreeMap::new();
        let mut problems = Vec::new();
        let entries = std::fs::read_dir(dir)
            .map_err(|error| Error::storage(format!("{}: {error}", dir.display())))?;
        for entry in entries {
            let path = entry.map_err(Error::storage)?.path();
            let Some(name) = path
                .file_name()
                .and_then(|file| file.to_str())
                .and_then(|file| file.strip_suffix(EXTENSION))
            else {
                continue;
            };
            validate_config_name(name)?;
            let text = std::fs::read_to_string(&path)
                .map_err(|error| Error::storage(format!("{}: {error}", path.display())))?;
            match serde_yaml_ng::from_str::<Value>(&text) {
                Ok(value) => {
                    documents.insert(name.to_owned(), value);
                }
                Err(error) => problems.push(said(msg!(
                    "kernel-config-invalid-yaml",
                    name = name,
                    error = error.to_string()
                ))),
            }
        }
        if problems.is_empty() {
            Ok(Self(documents))
        } else {
            Err(invalid(problems.join("; ")))
        }
    }

    /// Documents given as values (a tool's input): every name must be a config name.
    pub fn from_values(documents: BTreeMap<String, Value>) -> Result<Self> {
        for name in documents.keys() {
            validate_config_name(name)?;
        }
        Ok(Self(documents))
    }

    /// The documents, by name.
    pub fn into_values(self) -> BTreeMap<String, Value> {
        self.0
    }

    /// The config names, sorted.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
}

/// Refuse the names of documents no import takes: malformed ones, and those of no registered
/// namespace or of a site-local one. It asks neither the site nor who imports, so a deploy can
/// refuse them before it changes anything.
pub fn check_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<()> {
    let documents = names
        .into_iter()
        .map(|name| (name.to_owned(), Value::Null))
        .collect();
    check_namespaces(&Authority::Full, &Documents::from_values(documents)?)
}

/// Refuse documents of no registered namespace or of a site-local one (invalid), and of a
/// namespace the actor does not administer (access denied, naming the permission).
pub(crate) fn check_namespaces(authority: &Authority, documents: &Documents) -> Result<()> {
    let mut invalid_names = Vec::new();
    for name in documents.0.keys() {
        match namespace(name).map(|namespace| namespace.owner) {
            None => invalid_names.push(said(not_imported(name))),
            Some(Owner::SiteLocal) => {
                invalid_names.push(said(msg!("kernel-config-site-local", name = name.as_str())))
            }
            Some(Owner::Permission(permission)) if !authority.holds(permission) => {
                return Err(Error::access_denied(said(import_needs(name, permission))));
            }
            Some(Owner::Permission(_)) => {}
            Some(Owner::PerLanguage) => {
                match crate::language::configuration::document_permission(name) {
                    Some(permission) if !authority.holds(&permission) => {
                        return Err(Error::access_denied(said(import_needs(name, &permission))));
                    }
                    Some(_) => {}
                    None => invalid_names.push(said(not_imported(name))),
                }
            }
        }
    }
    if invalid_names.is_empty() {
        Ok(())
    } else {
        Err(invalid(invalid_names.join("; ")))
    }
}

/// The secret documents of `documents` sent with a value of their own (not [`REDACTED`]): what
/// a dry run reports as changed without comparing it with the stored secret (thirty-eighth
/// review AE5).
pub(crate) fn secrets_given(ctx: &AppContext, documents: &Documents) -> Vec<String> {
    documents
        .0
        .iter()
        .filter(|(name, value)| ctx.config.is_secret(name) && value.as_str() != Some(REDACTED))
        .map(|(name, _)| name.clone())
        .collect()
}

/// Replace [`REDACTED`] values of secret documents with the stored secret; a redacted
/// secret that is not stored here cannot be imported.
pub(crate) fn restore_secrets(
    ctx: &AppContext,
    documents: &mut Documents,
    stored: &BTreeMap<String, Value>,
) -> Result<()> {
    let mut missing = Vec::new();
    for (name, value) in &mut documents.0 {
        if ctx.config.is_secret(name) && value.as_str() == Some(REDACTED) {
            match stored.get(name) {
                Some(current) => *value = current.clone(),
                None => missing.push(said(msg!(
                    "kernel-config-secret-redacted",
                    name = name.as_str()
                ))),
            }
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(invalid(missing.join("; ")))
    }
}

/// One change of one stored document (`corlith config set` and `config delete`), made by an
/// import of [`ImportScope::Edit`](crate::governance::ImportScope::Edit): on the document as it is
/// stored when the import holds the gate's lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub name: String,
    pub change: EditChange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditChange {
    /// Store this as the whole document.
    Set(Value),
    /// Set the value at this path.
    SetAt(String, Value),
    /// Delete the document.
    Delete,
    /// Remove the value at this path.
    DeleteAt(String),
    /// Put back what a record says the document held before it (`None`: nothing), only while it
    /// holds what the record left ([`crate::governance::undo`]).
    Restore {
        expected: Option<Value>,
        value: Option<Value>,
        /// The translations that went with the document, by the name of their own: put back with
        /// it, each only as far as the actor may write it
        /// ([`crate::language::configuration::restorable`]).
        translations: BTreeMap<String, Value>,
        /// The action and the summary it is recorded under.
        record: (crate::governance::AuditAction, Value),
    },
}

impl Edit {
    pub(crate) fn deletes(&self) -> bool {
        matches!(
            self.change,
            EditChange::Delete | EditChange::Restore { value: None, .. }
        )
    }

    /// Whether the document's translations go with it, as they do when it is deleted by hand: a
    /// restore that undoes its making, or its return.
    pub(crate) fn takes_translations(&self) -> bool {
        matches!(self.change, EditChange::Restore { value: None, .. })
    }

    /// The translations to put back with the document.
    pub(crate) fn translations(&self) -> Option<&BTreeMap<String, Value>> {
        match &self.change {
            EditChange::Restore {
                value: Some(_),
                translations,
                ..
            } => Some(translations),
            _ => None,
        }
    }

    /// The document's name alone, for [`check_namespaces`].
    pub(crate) fn names(&self) -> Documents {
        Documents(BTreeMap::from([(self.name.clone(), Value::Null)]))
    }

    /// The document to import: the one of `stored` with the change made; none to delete it. A
    /// secret document is not edited: its value is given on the page it belongs to, never in a
    /// command.
    pub(crate) fn of(
        &self,
        ctx: &AppContext,
        stored: &BTreeMap<String, Value>,
    ) -> Result<Documents> {
        validate_config_name(&self.name)?;
        if !self.deletes() && ctx.config.is_secret(&self.name) {
            return Err(Error::invalid(
                "name",
                format!(
                    "`{}` is a secret: set it on its page in the administration",
                    self.name
                ),
            ));
        }
        let current = || {
            stored
                .get(&self.name)
                .cloned()
                .ok_or_else(|| Error::not_found(format!("configuration `{}`", self.name)))
        };
        let document = match &self.change {
            EditChange::Set(value) => value.clone(),
            EditChange::SetAt(path, value) => {
                // Documents not stored yet are used with their defaults: one value may be the
                // first thing stored of one, and its schema says whether that is enough.
                let mut document = stored
                    .get(&self.name)
                    .cloned()
                    .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
                set_at(&mut document, path, value.clone())?;
                document
            }
            EditChange::Delete => {
                current()?;
                return Ok(Documents::default());
            }
            EditChange::DeleteAt(path) => {
                let mut document = current()?;
                delete_at(&mut document, path)?;
                document
            }
            EditChange::Restore {
                expected, value, ..
            } => {
                if stored.get(&self.name) != expected.as_ref() {
                    return Err(crate::governance::undo::changed_since());
                }
                match value {
                    Some(value) => value.clone(),
                    None => return Ok(Documents::default()),
                }
            }
        };
        Ok(Documents(BTreeMap::from([(self.name.clone(), document)])))
    }
}

fn no_value_at(path: &str) -> Error {
    Error::not_found(format!("a value at `{path}`"))
}

/// The value at `path`: member names and positions in lists, joined by dots (`regions.0.label`).
pub fn value_at<'a>(document: &'a Value, path: &str) -> Result<&'a Value> {
    path.split('.')
        .try_fold(document, |value, step| match value {
            Value::Object(members) => members.get(step),
            Value::Array(items) => step.parse::<usize>().ok().and_then(|at| items.get(at)),
            _ => None,
        })
        .ok_or_else(|| no_value_at(path))
}

/// What holds the value at `path`, and the path's last step.
fn holder<'a, 'p>(document: &'a mut Value, path: &'p str) -> Result<(&'a mut Value, &'p str)> {
    let (steps, last) = match path.rsplit_once('.') {
        Some((steps, last)) => (steps.split('.').collect(), last),
        None => (Vec::new(), path),
    };
    if path.split('.').any(str::is_empty) {
        return Err(Error::invalid(
            "key",
            "give the names of members joined by dots, such as `a.b`",
        ));
    }
    let holder = steps
        .into_iter()
        .try_fold(document, |value, step| match value {
            Value::Object(members) => members.get_mut(step),
            Value::Array(items) => step.parse::<usize>().ok().and_then(|at| items.get_mut(at)),
            _ => None,
        })
        .ok_or_else(|| no_value_at(path))?;
    Ok((holder, last))
}

/// Put `value` at `path`: a member that is not there yet is added, everything above it must be.
fn set_at(document: &mut Value, path: &str, value: Value) -> Result<()> {
    let (holder, last) = holder(document, path)?;
    match holder {
        Value::Object(members) => {
            members.insert(last.to_owned(), value);
            Ok(())
        }
        Value::Array(items) => {
            let item = last
                .parse::<usize>()
                .ok()
                .and_then(|at| items.get_mut(at))
                .ok_or_else(|| no_value_at(path))?;
            *item = value;
            Ok(())
        }
        _ => Err(no_value_at(path)),
    }
}

fn delete_at(document: &mut Value, path: &str) -> Result<()> {
    let (holder, last) = holder(document, path)?;
    let removed = match holder {
        Value::Object(members) => members.remove(last).is_some(),
        Value::Array(items) => match last.parse::<usize>() {
            Ok(at) if at < items.len() => {
                items.remove(at);
                true
            }
            _ => false,
        },
        _ => false,
    };
    if removed {
        Ok(())
    } else {
        Err(no_value_at(path))
    }
}

/// How one document of a directory and the site's own differ.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Difference {
    /// The files have it, the site does not: an import creates it.
    OnlyInFiles,
    /// The site has it, the files do not: an import deletes it.
    OnlyOnSite,
    /// Both have it, with other values: an import changes the site's.
    Changed,
    /// Both have it, and it is a secret: never compared, since the answer would tell of it.
    Secret,
    /// The files have it, and the caller does not administer it or no site imports it: an import
    /// is refused.
    NotImportable,
}

/// One value of a document that differs: where, the site's and the files' (absent: none there).
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub struct ChangedValue {
    /// The path to it (empty: the whole document).
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Value>,
}

/// A document that differs.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub struct DocumentDifference {
    pub name: String,
    pub difference: Difference,
    /// The values that differ, for a changed document.
    pub values: Vec<ChangedValue>,
}

/// What differs between `files` and the site's configuration as `authority` administers it:
/// never a secret's value, whoever asks. For a `viewer`, whose files an export wrote, content is
/// compared by its key where both sides may name it so; without one, every value as stored.
pub(crate) async fn compare(
    ctx: &AppContext,
    authority: &Authority,
    files: &Documents,
    viewer: Option<Viewer<'_>>,
) -> Result<Vec<DocumentDifference>> {
    let mut site = export_documents_within(ctx, authority, false).await?;
    let mut files = files.clone();
    if let Some(viewer) = viewer {
        crate::config_keys::by_key(ctx, viewer, &mut site).await?;
        crate::config_keys::by_key(ctx, viewer, &mut files.0).await?;
    }
    let names: BTreeSet<&String> = site.keys().chain(files.0.keys()).collect();
    let mut found = Vec::new();
    for name in names {
        let mut values = Vec::new();
        let difference = match (site.get(name), files.0.get(name)) {
            (_, Some(_)) if !administers(authority, name) => Difference::NotImportable,
            (Some(_), None) => Difference::OnlyOnSite,
            (None, Some(_)) => Difference::OnlyInFiles,
            (Some(_), Some(_)) if ctx.config.is_secret(name) => Difference::Secret,
            (Some(site), Some(files)) => {
                // The site's as a file of it would say it.
                let yaml = serde_yaml_ng::to_string(site).map_err(Error::internal)?;
                let site: Value = serde_yaml_ng::from_str(&yaml).map_err(Error::internal)?;
                differing("", Some(&site), Some(files), &mut values);
                if values.is_empty() {
                    continue;
                }
                Difference::Changed
            }
            (None, None) => continue,
        };
        found.push(DocumentDifference {
            name: name.clone(),
            difference,
            values,
        });
    }
    Ok(found)
}

fn differing(
    key: &str,
    site: Option<&Value>,
    files: Option<&Value>,
    found: &mut Vec<ChangedValue>,
) {
    if site == files {
        return;
    }
    if let (Some(Value::Object(site)), Some(Value::Object(files))) = (site, files) {
        let members: BTreeSet<&String> = site.keys().chain(files.keys()).collect();
        for member in members {
            let key = if key.is_empty() {
                member.clone()
            } else {
                format!("{key}.{member}")
            };
            differing(&key, site.get(member), files.get(member), found);
        }
        return;
    }
    found.push(ChangedValue {
        key: key.to_owned(),
        site: site.cloned(),
        files: files.cloned(),
    });
}

/// Document `name` as `authority` may read it: not found when it is not stored or not
/// administered, and [`REDACTED`] for a secret, whoever asks.
pub async fn document(ctx: &AppContext, authority: &Authority, name: &str) -> Result<Value> {
    export_documents_within(ctx, authority, false)
        .await?
        .remove(name)
        .ok_or_else(|| Error::not_found(format!("configuration `{name}`")))
}

/// Exactly what the store should contain after the import: the documents, plus every stored
/// document the actor does not administer (site-local and unregistered ones included),
/// unchanged. **An import's effects are decided on this**, never on the archive alone
/// (fourteenth review E6: a document the actor does not administer is kept, not deleted).
pub(crate) fn staged(
    authority: &Authority,
    documents: &Documents,
    stored: &BTreeMap<String, Value>,
) -> BTreeMap<String, Value> {
    stored
        .iter()
        .filter(|(name, _)| !administers(authority, name))
        .chain(documents.0.iter())
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// What the store should contain after a partial import (`config import --only`): every stored
/// document as it is, with `documents` over them. Nothing is deleted.
pub(crate) fn overlaid(
    documents: &Documents,
    stored: &BTreeMap<String, Value>,
) -> BTreeMap<String, Value> {
    stored
        .iter()
        .chain(documents.0.iter())
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// Keep of `documents` only those `names` names; each must be among them.
pub(crate) fn only(documents: &mut Documents, names: &BTreeSet<String>) -> Result<()> {
    // An import of only these documents names at least one (forty-first review AH4).
    if names.is_empty() {
        return Err(Error::invalid("only", "name at least one document"));
    }
    let missing: Vec<&str> = names
        .iter()
        .filter(|name| !documents.0.contains_key(*name))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        return Err(invalid(said(msg!(
            "kernel-config-only-missing",
            names = missing.join(", ")
        ))));
    }
    documents.0.retain(|name, _| names.contains(name));
    Ok(())
}

/// Problems with document contents are reported on the archive field.
pub(crate) fn on_archive(error: Error) -> Error {
    match error {
        Error::Validation(errors) => {
            let messages: Vec<String> = errors
                .iter()
                .flat_map(|(name, messages)| {
                    messages
                        .iter()
                        .map(move |m| said(document_problem(name, &m.current())))
                })
                .collect();
            invalid(messages.join("; "))
        }
        other => other,
    }
}

/// Plugin settings (`plugin.<id>.<key>`) must belong to an installed plugin and suit its
/// manifest's declaration ([`corlith_plugin::Manifest::check_config_value`]), exactly as
/// the settings form requires. A setting of a plugin not installed here cannot be checked,
/// so it is refused. A secret setting arrives redacted or as this site sealed it (an
/// operator's own backup): never in the clear, and never sealed for anything else.
pub(crate) async fn check_plugin_settings(
    ctx: &AppContext,
    db: &corlith_db::Db,
    documents: &Documents,
    installed: &[corlith_plugin::InstalledPlugin],
) -> Result<()> {
    let settings: Vec<(&str, &Value)> = documents
        .0
        .iter()
        .filter(|(name, _)| name.starts_with("plugin."))
        // A redacted secret is replaced by the stored value, which was checked when saved.
        .filter(|(name, value)| !(ctx.config.is_secret(name) && value.as_str() == Some(REDACTED)))
        .map(|(name, value)| (name.as_str(), value))
        .collect();
    if settings.is_empty() {
        return Ok(());
    }
    let mut problems = Vec::new();
    for (name, value) in settings {
        let Some((id, key)) = name
            .strip_prefix("plugin.")
            .and_then(|rest| rest.split_once('.'))
        else {
            problems.push(said(msg!(
                "kernel-config-not-a-plugin-setting",
                name = name,
                form = "plugin.<id>.<key>"
            )));
            continue;
        };
        let Some(plugin) = installed.iter().find(|plugin| plugin.id.as_str() == id) else {
            problems.push(said(msg!(
                "kernel-config-plugin-not-installed",
                name = name,
                id = id
            )));
            continue;
        };
        let opened;
        let value = if crate::plugin_secrets::is_secret(&plugin.manifest, key) {
            let kv = ctx.kv.on(db.clone());
            let Some(secret) = crate::plugin_secrets::open(&kv, name, value).await? else {
                problems.push(said(msg!(
                    "kernel-config-plugin-secret",
                    name = name,
                    redacted = REDACTED
                )));
                continue;
            };
            opened = secret;
            &opened
        } else {
            value
        };
        if let Err(error) = plugin.manifest.check_config_value(key, value) {
            let message = match error {
                Error::Validation(errors) => errors
                    .iter()
                    .flat_map(|(_, messages)| messages.iter().map(corlith_core::Text::current))
                    .collect::<Vec<_>>()
                    .join("; "),
                other => other.to_string(),
            };
            problems.push(said(document_problem(name, &message)));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(invalid(problems.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(entries: &[(&str, tar::EntryType, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for (path, kind, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(*kind);
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            // `set_path` refuses `..`; write the raw name like a hostile archive would.
            let name = &mut header.as_gnu_mut().expect("gnu").name;
            name[..path.len()].copy_from_slice(path.as_bytes());
            header.set_cksum();
            builder.append(&header, *data).expect("append");
        }
        builder.into_inner().expect("tar").finish().expect("gzip")
    }

    fn refused(bytes: &[u8]) -> String {
        match read_archive(bytes).expect_err("refused") {
            Error::Validation(errors) => errors.get(FIELD).join(" "),
            other => panic!("validation expected, got {other}"),
        }
    }

    #[test]
    fn values_are_read_and_changed_by_their_path() {
        let mut document = serde_json::json!({ "a": { "b": [1, { "c": 2 }] }, "d": null });
        assert_eq!(value_at(&document, "a.b.1.c").expect("there"), 2);
        assert_eq!(value_at(&document, "d").expect("there"), &Value::Null);
        for missing in ["x", "a.b.2", "a.b.c", "d.e", ""] {
            assert!(value_at(&document, missing).is_err(), "{missing}");
        }
        set_at(&mut document, "a.b.1.c", 3.into()).expect("set");
        set_at(&mut document, "a.new", true.into()).expect("a member is added");
        assert!(set_at(&mut document, "x.new", 1.into()).is_err());
        assert!(set_at(&mut document, "a.b.9", 1.into()).is_err());
        assert!(set_at(&mut document, "a..b", 1.into()).is_err());
        delete_at(&mut document, "a.b.0").expect("removed");
        delete_at(&mut document, "d").expect("removed");
        assert!(delete_at(&mut document, "d").is_err());
        assert_eq!(
            document,
            serde_json::json!({ "a": { "b": [{ "c": 3 }], "new": true } })
        );
    }

    #[test]
    fn what_differs_is_named_down_to_the_value() {
        let site = serde_json::json!({ "same": 1, "a": { "b": 1, "gone": 2 }, "list": [1] });
        let files = serde_json::json!({ "same": 1, "a": { "b": 2 }, "list": [1, 2] });
        let mut found = Vec::new();
        differing("", Some(&site), Some(&files), &mut found);
        let keys: Vec<&str> = found.iter().map(|value| value.key.as_str()).collect();
        assert_eq!(keys, ["a.b", "a.gone", "list"]);
        assert_eq!((&found[1].site, &found[1].files), (&Some(2.into()), &None));
    }

    #[test]
    fn reads_top_level_config_files() {
        let bytes = archive(&[
            ("system.site.yml", tar::EntryType::Regular, b"name: X\n"),
            ("subtype.content.page.yml", tar::EntryType::Regular, b"{}\n"),
        ]);
        let read = read_archive(&bytes).expect("valid");
        assert_eq!(
            read.names().collect::<Vec<_>>(),
            ["subtype.content.page", "system.site"]
        );
        assert_eq!(read.digest(), digest(&bytes));
        assert_eq!(read.digest().len(), 64);
    }

    #[test]
    fn refuses_unsafe_or_unexpected_entries() {
        for (path, kind, why) in [
            ("../etc.yml", tar::EntryType::Regular, "unsafe entry path"),
            ("/abs.yml", tar::EntryType::Regular, "unsafe entry path"),
            ("dir/a.yml", tar::EntryType::Regular, "nested too deeply"),
            ("C:a.yml", tar::EntryType::Regular, "unsafe entry path"),
            ("a\\b.yml", tar::EntryType::Regular, "unsafe entry path"),
            (".hidden.yml", tar::EntryType::Regular, "unsafe entry path"),
            (
                "notes.txt",
                tar::EntryType::Regular,
                "not a configuration file name",
            ),
            ("link.yml", tar::EntryType::Symlink, "only regular files"),
            ("hard.yml", tar::EntryType::Link, "only regular files"),
            ("dir", tar::EntryType::Directory, "only regular files"),
            (
                "system.module.admin.yml",
                tar::EntryType::Regular,
                "cannot be imported",
            ),
        ] {
            let message = refused(&archive(&[(path, kind, b"x: 1\n")]));
            assert!(message.contains(why), "{path}: {message}");
        }
        let twice = archive(&[
            ("a.yml", tar::EntryType::Regular, b"1"),
            ("a.yml", tar::EntryType::Regular, b"2"),
        ]);
        assert!(refused(&twice).contains("duplicate entry"));
        let folded = archive(&[
            ("a.yml", tar::EntryType::Regular, b"1"),
            ("A.yml", tar::EntryType::Regular, b"2"),
        ]);
        assert!(!refused(&folded).is_empty());
        assert!(refused(b"").contains("choose"));
        assert!(refused(b"not gzip at all").contains("unreadable archive"));
        assert!(refused(&vec![0u8; MAX_ARCHIVE_BYTES + 1]).contains("exceeds"));
        let big = vec![b'a'; usize::try_from(MAX_FILE_BYTES).expect("fits") + 1];
        assert!(refused(&archive(&[("a.yml", tar::EntryType::Regular, &big)])).contains("exceeds"));
    }

    #[test]
    fn caps_entry_count_and_total_size() {
        let names: Vec<String> = (0..=MAX_ENTRIES).map(|i| format!("n{i}.yml")).collect();
        let many: Vec<(&str, tar::EntryType, &[u8])> = names
            .iter()
            .map(|name| (name.as_str(), tar::EntryType::Regular, &b""[..]))
            .collect();
        assert!(refused(&archive(&many)).contains("more than"));

        let chunk = vec![b'a'; usize::try_from(MAX_FILE_BYTES).expect("fits")];
        let count = usize::try_from(MAX_TOTAL_BYTES / MAX_FILE_BYTES).expect("fits") + 1;
        let names: Vec<String> = (0..count).map(|i| format!("n{i}.yml")).collect();
        let big: Vec<(&str, tar::EntryType, &[u8])> = names
            .iter()
            .map(|name| (name.as_str(), tar::EntryType::Regular, chunk.as_slice()))
            .collect();
        assert!(refused(&archive(&big)).contains("contents exceed"));
        assert!(is_site_local("system.module.x") && !is_site_local("system.site"));
    }
}
