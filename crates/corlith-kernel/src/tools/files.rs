//! The content file tools (ARCHITECTURE "Tools", "Content files"): `content.export`,
//! `content.import` and `content.prune`, the command line's operator's only. The command line
//! reads and writes the directory (`corlith_cli::files`); these tools see a map of relative path
//! → text, check every path again (`crate::content_files::Place`) and treat every file as data.
//!
//! * **One save path.** An import creates and changes items through the same writes as
//!   `content.create`, `content.update` and `content.publish` (`Writes::create_item`,
//!   `change_item`, `publish_item`): the entry form's offer, field access, formats, references,
//!   hooks, the key's own permission and transaction, revisions naming the tool and the front, and
//!   the publication's audit record; the run itself is recorded as `content.import` when it starts
//!   and when it ends, the second naming every revision it wrote. A prune deletes through
//!   `content.delete`'s (`Writes::remove_item`), each deletion recorded at the sink.
//! * **Every file checked before anything is written.** The plan parses and decides every file —
//!   the item it names, each value through the save's own checks, each reference (one naming an
//!   item the same import creates against that item's type) — and an import with a problem
//!   anywhere changes nothing; its errors name each file. A reference to an item still to be made
//!   is held to the field's types, its count and the caps with a stand-in for the item
//!   (forty-seventh review AN3), and resolved once that item is made, in an order the plan fixes (files that name each other in a circle are
//!   refused). The saves are then made one by one, each in its own transaction: a save refused
//!   part way (a change made meanwhile) leaves the earlier ones made, and the run's records say
//!   which.
//! * **What an item has besides its values.** A file carries the item's translations, the address
//!   somebody typed and the review stage of the version written. Each is given through what gives it
//!   by hand: a translation through its editor's save and its language's rights, an address through
//!   the gate with `paths.administer` — the very one the file says, never another item's —, a stage by
//!   moves the importer may make itself (`crate::stages::items::route`), each decided again as it is
//!   made. One the importer may not give refuses the file.
//! * **A file says everything an import acts on** (forty-fifth review AL1). Export writes every
//!   value it can name; one it cannot (a reference to an item without a key, a file, an image, a
//!   composition) is listed under `kept`, which import leaves as it is. Import changes only the
//!   fields a file gives: a field it does not give is left as it is, and a field is emptied only
//!   when the file gives it as empty (`null`, `""`, `[]`) — the dry run names each such field as
//!   emptied, and with every formatted text it writes the text's format, or the change of it
//!   (forty-seventh review AN2). A value the item holds that its file neither gives nor marks
//!   `kept` is named as left as it is (AN5): the files alone do not say what the site holds.
//! * **One version.** An item is exported, compared and changed as its latest version (for a
//!   staged type, the version in review when there is one): an import of an export leaves a draft
//!   in review as it is (AL5).
//! * **Idempotent.** A file that says what the item holds changes nothing and writes no revision.
//! * **No takedown.** An import never unpublishes, never changes a key and never deletes: a file
//!   that would take an item down is refused (`corlith content unpublish`); what has no file is
//!   removed only by `content.prune`, destructive and confirmed, held to the digest of the set its
//!   dry run listed (AL2) — what goes with each item, the items that lose a reference to one and
//!   the links as they are stored — and each deletion held to its part of that set under its own
//!   locks (AN4).
//! * **Held to its dry run.** A dry run of an import prints a digest of what it would do, the
//!   files' text and the versions it would change; `expect` holds the run to it (AN13).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, KeyName, Result, ValidationErrors};
use corlith_entity::{Entity, Subtype};
use corlith_paths::NO_LANGUAGE;
use corlith_paths::menu::{LinkTarget, Menu, MenuLink};
use corlith_paths::store::slots_meet;
use corlith_tools::{CliShape, Definition, Effect, Files, Front, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use super::{Invoker, ItemChangeRequest, NewItemRequest, Reads, Tools, Writes};
use crate::content_files::{
    self, BODY, ItemFile, Kind, LinkFile, MANIFEST, Manifest, MenuFile, Place, TranslationFile,
    refused,
};
use crate::context::AppContext;
use crate::governance::actions;
use crate::items::Gone;
use crate::paths::GivenAddresses;
use crate::stages::items::{MoveRequest, Version};

/// Why the file tools are the command line's only.
const ON_THE_SERVER: &str = "it reads or writes a directory on the server, which only the site's operator names on the command line";

pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry
        .with(ContentExport)?
        .with_preview(ContentImport)?
        .with_preview(ContentPrune)
}

/// Refused unless the invoker is the command line's operator: the files are a directory on the
/// machine the site runs on, and the tools read every item whatever a role may view.
fn operator_only(site: &Reads<'_>) -> Result<()> {
    if site.by_operator() {
        Ok(())
    } else {
        Err(Error::access_denied(ON_THE_SERVER))
    }
}

/// An item a file names: (entity type, type, key).
type Named = (String, String, String);

/// Every current key, by item: (entity type, type, key).
type KeyIndex = BTreeMap<Uuid, Named>;

/// `text` with every `\r\n` as `\n`: a body as a file holds it (what a browser's text area
/// submits is stored with `\r\n`; forty-fifth review AL13).
fn plain_lines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

// ---------------------------------------------------------------------------------------
// content.export
// ---------------------------------------------------------------------------------------

const EXPORT_TOOL: Definition = Definition {
    name: "content.export",
    summary: "Write every content item and term that has a stable key, and every menu's links, to a directory of content files: one file per item, named by its type and key, in a stable order (no ids, no accounts, no secrets). It is the operator's full copy: unpublished items and values access hides are written too. The operator's only; recorded in the audit log.",
    permissions: &[content_files::CONTENT_FILES],
    authority: false,
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::CONTENT_EXPORT.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        files: Files::TreeOut("files"),
        ..CliShape::words(&["content", "export"])
    },
    not_on: &[(Front::Api, ON_THE_SERVER), (Front::Agent, ON_THE_SERVER)],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Exported {
    /// The files, by path relative to the directory.
    files: BTreeMap<String, String>,
    /// How many items were written.
    items: usize,
    /// How many terms were written.
    terms: usize,
    /// How many menus were written.
    menus: usize,
    /// What was not written, and why (an item without a key, a value of no field, a link).
    skipped: Vec<String>,
    /// The values a file marks `kept` (export cannot write them; import leaves them as they are).
    kept: Vec<String>,
}

/// `value` (of field `field` of `subtype`) as a file writes it: a reference as `key:<type>/<key>`;
/// `None` when any element names an item without a key.
fn exported_value(
    field: &corlith_entity::FieldDefinition,
    value: &Value,
    keys: &KeyIndex,
) -> Option<Value> {
    if content_files::reference_target(field).is_none() {
        return Some(content_files::sorted(value.clone()));
    }
    let one = |value: &Value| -> Option<Value> {
        let id = Uuid::try_parse(value.as_str()?).ok()?;
        let (_, type_name, key) = keys.get(&id)?;
        Some(Value::String(format!(
            "{}{type_name}/{key}",
            crate::keys::KEY_PREFIX
        )))
    };
    match value {
        Value::Array(values) => values
            .iter()
            .map(one)
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        single => one(single),
    }
}

/// `item` (its latest version) of `subtype`, keyed `key`, published `published`, as its file;
/// what it cannot write is marked `kept` and listed in `kept`, what is no field's in `skipped`.
fn item_file(
    subtype: &Subtype,
    (item, published): (&Entity, bool),
    key: &str,
    keys: &KeyIndex,
    (skipped, kept): (&mut Vec<String>, &mut Vec<String>),
) -> Result<ItemFile> {
    let body = content_files::body_field(subtype);
    let mut file = ItemFile {
        type_name: subtype.name.to_string(),
        key: key.to_owned(),
        title: item.title.clone(),
        published,
        created: Some(
            item.created_at
                .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
        ),
        address: None,
        stage: None,
        body_format: None,
        values: BTreeMap::new(),
        kept: BTreeSet::new(),
        translations: BTreeMap::new(),
        body: None,
    };
    for (name, value) in &item.fields {
        if content_files::is_empty(value) {
            continue;
        }
        let Some(field) = subtype.field(name) else {
            skipped.push(format!(
                "{}/{key}: `{name}` is not a field of the type; its value is not written",
                subtype.name
            ));
            continue;
        };
        if name == BODY && body.is_some() {
            match (body, value) {
                (Some(false), Value::String(text)) => {
                    file.body = Some(plain_lines(text));
                    continue;
                }
                (Some(true), value) => {
                    let text =
                        corlith_entity::FormattedText::from_value(value).ok_or_else(|| {
                            Error::internal("a formatted body that is not formatted text")
                        })?;
                    file.body = Some(plain_lines(&text.value));
                    file.body_format = Some(text.format.to_string());
                    continue;
                }
                _ => {}
            }
        }
        if !content_files::carried(field) {
            file.kept.insert(name.clone());
            kept.push(format!(
                "{}/{key}: `{name}` is a field of type `{}`, which content files do not carry; marked kept",
                subtype.name, field.field_type
            ));
            continue;
        }
        match exported_value(field, value, keys) {
            Some(value) => {
                file.values.insert(name.clone(), value);
            }
            None => {
                file.kept.insert(name.clone());
                kept.push(format!(
                    "{}/{key}: `{name}` names an item without a key; marked kept",
                    subtype.name
                ));
            }
        }
    }
    Ok(file)
}

/// `links` (of a menu) as a file writes them: an item or a term by `<type>/<key>`; a link to
/// one without a key is not written, nor the links below it (an import keeps the links a file
/// does not name, and a prune never removes them).
fn link_files(
    menu: &str,
    links: &[MenuLink],
    keys: &KeyIndex,
    skipped: &mut Vec<String>,
) -> Vec<LinkFile> {
    let mut out = Vec::new();
    let named = |id: &Uuid| {
        keys.get(id)
            .map(|(_, type_name, key)| format!("{type_name}/{key}"))
    };
    for link in links {
        let mut file = LinkFile {
            id: link.id.clone(),
            title: link.title.clone(),
            item: None,
            term: None,
            path: None,
            url: None,
            position: link.position,
            enabled: link.enabled,
            children: Vec::new(),
        };
        let written = match &link.target {
            LinkTarget::Item { id } => named(id).map(|named| file.item = Some(named)),
            LinkTarget::Term { id } => named(id).map(|named| file.term = Some(named)),
            // A key no item has now would be refused by the import of the files.
            LinkTarget::KeyedItem(name) => has_key(keys, Kind::Content, name)
                .then(|| file.item = Some(format!("{}/{}", name.subtype, name.key))),
            LinkTarget::KeyedTerm(name) => has_key(keys, Kind::Term, name)
                .then(|| file.term = Some(format!("{}/{}", name.subtype, name.key))),
            LinkTarget::Path { path } => {
                file.path = Some(path.clone());
                Some(())
            }
            LinkTarget::Url { url } => {
                file.url = Some(url.clone());
                Some(())
            }
        };
        if written.is_none() {
            skipped.push(format!(
                "menu {menu}: link `{}` names an item without a key, or a key no item has; it is not written, nor the links below it (an import keeps it)",
                link.id
            ));
            continue;
        }
        file.children = link_files(menu, &link.children, keys, skipped);
        out.push(file);
    }
    out
}

/// The files of an export as they are written, within what an import reads: counted as each is
/// added, so a site too large is refused before all of it is built (forty-seventh review AN12).
struct Gathered {
    files: BTreeMap<String, String>,
    bytes: usize,
    limit: usize,
}

impl Gathered {
    fn within(limit: usize) -> Self {
        Self {
            files: BTreeMap::new(),
            bytes: 0,
            limit,
        }
    }

    fn add(&mut self, path: String, text: String) -> Result<()> {
        self.bytes = self.bytes.saturating_add(text.len());
        if self.bytes > self.limit {
            return Err(refused(
                ".",
                format!(
                    "the content files together are larger than the {} bytes an import reads: remove the keys of items to leave them out",
                    self.limit
                ),
            ));
        }
        self.files.insert(path, text);
        Ok(())
    }
}

struct ContentExport;

impl ContentExport {
    /// Every keyed item of `subtype` as its file, added to `files`; how many.
    async fn type_files(
        site: &Reads<'_>,
        (kind, subtype): (Kind, &Subtype),
        keys: &KeyIndex,
        files: &mut Gathered,
        notes: (&mut Vec<String>, &mut Vec<String>),
        problems: &mut ValidationErrors,
    ) -> Result<u64> {
        let (skipped, kept) = notes;
        let mut keyed = 0;
        for (id, (entity_type, type_name, key)) in keys {
            if entity_type != kind.entity_type() || type_name != subtype.name.as_str() {
                continue;
            }
            let (stored, latest) = site.latest_item(*id).await?;
            let mut file = item_file(
                subtype,
                (&latest, stored.status),
                key,
                keys,
                (&mut *skipped, &mut *kept),
            )?;
            file.address = site
                .typed_address((entity_type.as_str(), *id, NO_LANGUAGE))
                .await?;
            file.stage = site.latest_stage(&stored).await?;
            Self::translation_files(
                site,
                (subtype, &stored),
                keys,
                &mut file,
                (&mut *skipped, &mut *kept),
            )
            .await?;
            let place = Place::Item {
                kind,
                type_name: subtype.name.clone(),
                key: Identifier::new(key.as_str())?,
            };
            let path = place.path();
            // A file import would refuse is refused here, not written (forty-fifth review AL13).
            match file.written(&path) {
                Ok(text) => files.add(path, text)?,
                Err(error) => file_problem(problems, &path, error),
            }
            keyed += 1;
        }
        Ok(keyed)
    }

    /// The translations of `stored` (of `subtype`) added to its `file`: each into a language the
    /// site has.
    async fn translation_files(
        site: &Reads<'_>,
        (subtype, stored): (&Subtype, &Entity),
        keys: &KeyIndex,
        file: &mut ItemFile,
        (skipped, kept): (&mut Vec<String>, &mut Vec<String>),
    ) -> Result<()> {
        let settings = site.language_settings().await?;
        let written_in = crate::language::translation::original_language(stored, &settings);
        if written_in != settings.default {
            skipped.push(format!(
                "{}/{}: that it is written in `{written_in}` (an import makes it in the site's language)",
                subtype.name, file.key
            ));
        }
        for (language, translation) in site.translations(stored).await? {
            if settings.language(&language).is_none() {
                skipped.push(format!(
                    "{}/{}: its translation into `{language}`, which is no language of the site",
                    subtype.name, file.key
                ));
                continue;
            }
            let (translation, latest) = site.latest_item(translation.id).await?;
            let mut own = item_file(
                subtype,
                (&latest, translation.status),
                &format!("{} ({language})", file.key),
                keys,
                (&mut *skipped, &mut *kept),
            )?;
            own.address = site
                .typed_address((stored.entity_type.as_str(), stored.id, &language))
                .await?;
            own.stage = site.latest_stage(&translation).await?;
            file.translations.insert(language, own.into());
        }
        Ok(())
    }
}

#[async_trait]
impl Tool<AppContext, Invoker> for ContentExport {
    type Input = super::defs::Nothing;
    type Output = Exported;
    type Plan = Exported;

    fn definition(&self) -> &'static Definition {
        &EXPORT_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: super::defs::Nothing) -> Result<Exported> {
        operator_only(site)?;
        let keys: KeyIndex = site
            .every_key()
            .await?
            .into_iter()
            .map(|(id, entity_type, type_name, key)| (id, (entity_type, type_name, key)))
            .collect();
        if keys.len() >= content_files::MAX_FILES {
            return Err(refused(
                ".",
                "more keyed items than a directory of content files may hold",
            ));
        }
        let mut manifest = Manifest::new();
        let mut files = Gathered::within(content_files::MAX_TOTAL_BYTES);
        let (mut skipped, mut kept) = (Vec::new(), Vec::new());
        let mut problems = ValidationErrors::new();
        let (mut items, mut terms) = (0, 0);
        for kind in Kind::ALL {
            for subtype in site.item_types(kind.entity_type()).await? {
                let subtype = site
                    .item_type(kind.entity_type(), subtype.name.as_str())
                    .await?;
                manifest.types_mut(kind).insert(subtype.name.to_string());
                let keyed = Box::pin(Self::type_files(
                    site,
                    (kind, &subtype),
                    &keys,
                    &mut files,
                    (&mut skipped, &mut kept),
                    &mut problems,
                ))
                .await?;
                let total = site.item_count(&subtype).await?;
                let unkeyed = total.saturating_sub(keyed);
                if unkeyed > 0 {
                    skipped.push(format!(
                        "{}: {unkeyed} item(s) without a key are not written (give each a key to export it)",
                        subtype.name
                    ));
                }
                match kind {
                    Kind::Content => items += usize::try_from(keyed).unwrap_or(usize::MAX),
                    Kind::Term => terms += usize::try_from(keyed).unwrap_or(usize::MAX),
                }
            }
        }
        let menus = site.menus().await?;
        for menu in &menus {
            manifest.menu.insert(menu.name.to_string());
            let file = MenuFile {
                menu: menu.name.to_string(),
                links: link_files(menu.name.as_str(), &menu.links, &keys, &mut skipped),
            };
            let name = Identifier::new(menu.name.as_str())?;
            let path = Place::Menu { name }.path();
            match file.written(&path) {
                Ok(text) => files.add(path, text)?,
                Err(error) => file_problem(&mut problems, &path, error),
            }
        }
        problems.into_result()?;
        files.add(MANIFEST.to_owned(), manifest.render()?)?;
        let files = files.files;
        // The whole within what an import reads, as each file is.
        placed(&files)?;
        Ok(Exported {
            files,
            items,
            terms,
            menus: menus.len(),
            skipped,
            kept,
        })
    }

    /// The export is recorded: a bulk read past every view check (forty-fifth review AL4).
    async fn commit(&self, site: &Writes<'_>, exported: Exported) -> Result<Exported> {
        Box::pin(site.record_export(serde_json::json!({
            "items": exported.items,
            "terms": exported.terms,
            "menus": exported.menus,
            "files": exported.files.len(),
        })))
        .await?;
        Ok(exported)
    }

    fn text(&self, output: &Exported) -> Vec<String> {
        let mut lines = vec![format!(
            "Exported {} item(s), {} term(s) and {} menu(s), unpublished ones included",
            output.items, output.terms, output.menus
        )];
        lines.extend(
            output
                .skipped
                .iter()
                .map(|why| format!("Not written: {why}")),
        );
        lines.extend(
            output
                .kept
                .iter()
                .map(|why| format!("Kept as it is on import: {why}")),
        );
        lines
    }
}

// ---------------------------------------------------------------------------------------
// Reading a directory's files
// ---------------------------------------------------------------------------------------

/// `error` as problems of the file at `path`, added to `problems` (every problem of a directory
/// is reported against its file).
fn file_problem(problems: &mut ValidationErrors, path: &str, error: Error) {
    let prefix = format!("files.{path}");
    match error {
        Error::Validation(errors) => {
            for (field, messages) in errors.iter() {
                let key = if field.starts_with("files.") {
                    field.to_owned()
                } else {
                    format!("{prefix}: {field}")
                };
                for message in messages {
                    problems.add(key.clone(), message.clone());
                }
            }
        }
        Error::NotFound(what) => {
            problems.add(
                prefix,
                corlith_core::Text::plain(format!("not found: {what}")),
            );
        }
        other if other.is_public() => {
            problems.add(prefix, corlith_core::Text::plain(other.public_message()));
        }
        other => {
            problems.add(prefix, corlith_core::Text::plain(other.to_string()));
        }
    }
}

/// A file of a directory, placed: its path, where it is in the layout, and its text.
type PlacedFile<'a> = (String, Place, &'a str);

/// What a directory holds, placed: its manifest, its files, and the paths passed over.
type Placed<'a> = (Manifest, Vec<PlacedFile<'a>>, Vec<String>);

/// Whether `path` lies outside the layout's directories (passed over, not refused): a plain
/// relative path — no empty, `.` or `..` segment, no `\\` or `:` — whose first segment is not
/// one of [`content_files::LAYOUT_DIRS`]. Anything else not of the layout is refused.
fn outside_the_layout(path: &str) -> bool {
    let plain = !path.contains(['\\', ':'])
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..");
    plain
        && match path.split_once('/') {
            None => path != MANIFEST,
            Some((top, _)) => !content_files::LAYOUT_DIRS.contains(&top),
        }
}

/// The files, bounded and placed: each path one of the layout's, the manifest read; every
/// problem reported at once, against its file.
fn placed(files: &BTreeMap<String, String>) -> Result<Placed<'_>> {
    if files.len() > content_files::MAX_FILES {
        return Err(refused(
            ".",
            "more files than a directory of content files may hold",
        ));
    }
    let total: usize = files.values().map(String::len).sum();
    if total > content_files::MAX_TOTAL_BYTES {
        return Err(refused(".", "the files together are larger than allowed"));
    }
    let mut problems = ValidationErrors::new();
    let mut manifest = None;
    let mut out = Vec::new();
    let mut passed_over = Vec::new();
    for (path, text) in files {
        if outside_the_layout(path) {
            passed_over.push(path.clone());
            continue;
        }
        if text.len() > content_files::MAX_FILE_BYTES {
            file_problem(
                &mut problems,
                path,
                refused(path, "larger than a content file may be"),
            );
            continue;
        }
        match Place::of(path) {
            Ok(Place::Manifest) => match Manifest::parse(text) {
                Ok(read) => manifest = Some(read),
                Err(error) => file_problem(&mut problems, path, error),
            },
            Ok(place) => out.push((path.clone(), place, text.as_str())),
            Err(error) => file_problem(&mut problems, path, error),
        }
    }
    if manifest.is_none() && problems.get(&format!("files.{MANIFEST}")).is_empty() {
        problems.add(
            format!("files.{MANIFEST}"),
            corlith_core::Text::plain(
                "no manifest: a directory of content files has the one `corlith content export` writes",
            ),
        );
    }
    problems.into_result()?;
    let manifest = manifest.ok_or_else(|| Error::internal("a manifest checked"))?;
    Ok((manifest, out, passed_over))
}

// ---------------------------------------------------------------------------------------
// content.import
// ---------------------------------------------------------------------------------------

const IMPORT_TOOL: Definition = Definition {
    name: "content.import",
    summary: "Create or update the items (with their translations, typed addresses and review stages), terms and menu links a directory of content files names by key, through the content form's checks: every file is checked before anything is written, then each item is saved in turn (a save refused part way leaves the earlier ones made); a second run changes nothing; a field is changed only as a file gives it (emptied only when given empty; a value the file does not give stays, and is named); nothing is deleted or taken down and no key is changed. Run it with --dry-run first; --expect with the digest it prints holds the run to it. The operator's only; recorded when it starts and when it ends, naming every revision written.",
    permissions: &[content_files::CONTENT_FILES, crate::keys::SET_KEYS],
    authority: false,
    effect: Effect::Write,
    idempotent: true,
    audit: Some(actions::CONTENT_IMPORT.name()),
    revisions: true,
    stability: Stability::Experimental,
    cli: CliShape {
        files: Files::TreeIn("files"),
        ..CliShape::words(&["content", "import"])
    },
    not_on: &[(Front::Api, ON_THE_SERVER), (Front::Agent, ON_THE_SERVER)],
};

/// What an import does to one item.
#[derive(Debug, Clone)]
enum Action {
    Create,
    Update {
        id: Uuid,
        expected: Uuid,
        publish: bool,
    },
    Unchanged {
        id: Uuid,
        expected: Uuid,
    },
}

/// One item file, planned.
#[derive(Debug, Clone)]
struct PlannedItem {
    path: String,
    entity_type: &'static str,
    type_name: String,
    key: String,
    title: String,
    published: bool,
    /// Values resolved now (references to items that exist, by their id).
    fields: Map<String, Value>,
    /// Values naming an item the import creates: resolved once it has been made.
    deferred: Map<String, Value>,
    /// The items of the import it needs made first.
    needs: BTreeSet<Named>,
    action: Action,
    changes: Vec<String>,
    /// The fields whose value the item holds and the file neither gives nor marks `kept`.
    left: Vec<String>,
    /// The digest of the file's text.
    source: String,
    /// When an item the import creates was made, if its file says.
    created_at: Option<chrono::DateTime<chrono::Utc>>,
    /// The moves to make after the save, in order.
    moves: Vec<String>,
    /// The address to give it.
    address: Option<String>,
    translations: Vec<PlannedTranslation>,
}

impl PlannedItem {
    /// The addresses its file gives it and its translations, each with its slot.
    fn addresses(&self) -> impl Iterator<Item = (&str, &str)> {
        let translated = self
            .translations
            .iter()
            .map(|one| (one.language.as_str(), one.address.as_deref()));
        std::iter::once((NO_LANGUAGE, self.address.as_deref()))
            .chain(translated)
            .filter_map(|(slot, address)| Some((slot, address?)))
    }
}

/// One translation of an item file, planned as the item is.
#[derive(Debug, Clone)]
struct PlannedTranslation {
    language: String,
    title: String,
    published: bool,
    fields: Map<String, Value>,
    deferred: Map<String, Value>,
    action: Action,
    moves: Vec<String>,
    address: Option<String>,
}

/// One menu file, planned: its links in the file's order, depth first, each with its parent.
#[derive(Debug, Clone)]
struct PlannedMenu {
    path: String,
    menu: String,
    links: Vec<(Option<String>, LinkFile)>,
    changes: Vec<String>,
    /// The digests of the menu as stored and of the file's text.
    stored: String,
    source: String,
}

pub(super) struct ImportPlan {
    items: Vec<PlannedItem>,
    menus: Vec<PlannedMenu>,
    passed_over: Vec<String>,
    expect: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub(super) struct FileOutcome {
    /// The file.
    path: String,
    /// `created`, `updated` or `unchanged`.
    outcome: String,
    /// What changes: `title`, `published`, `key`, `fields.<name>` (with ` (emptied)` when the
    /// file empties it, and for formatted text its format: `(format basic)`, or
    /// `(format plain → basic)` when it changes), `address` and `stage` with what they were and
    /// become, the same of a translation after `translations.<language>.`, `links.<key>`.
    changes: Vec<String>,
    /// What the item has and its file neither gives nor marks `kept`, left as it is: fields
    /// (`fields.<name>`), `address`, translations (`translations.<language>`); and what the file
    /// says that an import does not do to this item (`created`, `stage`, `published`).
    left: Vec<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub(super) struct Imported {
    /// Nothing was changed: this is what would be.
    dry_run: bool,
    files: Vec<FileOutcome>,
    created: usize,
    updated: usize,
    unchanged: usize,
    /// Files outside the layout's directories, not read as content (a README).
    passed_over: Vec<String>,
    /// The digest of what the import does (what `--expect` takes): each file's text, what it
    /// changes and the version it changes.
    digest: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportInput {
    /// The content files, by path relative to the directory (the command line reads them from
    /// `DIR`, refusing links and anything outside it).
    files: BTreeMap<String, String>,
    /// The digest the dry run printed: the run is refused, with nothing written, unless it would
    /// do exactly what the dry run listed — the same files, over the same versions.
    #[serde(default)]
    expect: Option<String>,
}

/// The SHA-256 of `text`, in hexadecimal.
fn digest_of(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// A type and a key named `key:<type>/<key>`, if `value` is such a text.
fn key_named(value: &Value) -> Option<(String, String)> {
    let named = value.as_str()?.strip_prefix(crate::keys::KEY_PREFIX)?;
    content_files::split_named(named)
        .map(|(type_name, key)| (type_name.to_string(), key.to_string()))
}

/// What an import resolves references against: the items its files create, and their types.
struct Creating<'a>(&'a BTreeSet<Named>);

/// A reference value with each `key:<type>/<key>` resolved.
enum Resolved {
    /// Every item it names exists.
    Now(Value),
    /// It names an item the import creates; here each such item under a stand-in id, for the
    /// checks of the plan (never saved).
    Coming(Value),
}

/// `value` of reference field `field` to `target` (an entity type), each `key:<type>/<key>`
/// resolved, or standing in for an item the import creates (added to `needs`); each checked now
/// against the types the field takes (forty-fifth review AL3). A text that is not a key is
/// refused: a file names an item by its key, never by an id.
async fn resolved_reference(
    site: &Reads<'_>,
    field: &corlith_entity::FieldDefinition,
    target: &str,
    value: &Value,
    (creating, needs): (&Creating<'_>, &mut BTreeSet<Named>),
) -> Result<Resolved> {
    let name = field.name.as_str();
    let values: Vec<&Value> = match value {
        Value::Array(values) => values.iter().collect(),
        single => vec![single],
    };
    let takes = content_files::reference_subtypes(field);
    let mut out = Vec::with_capacity(values.len());
    let mut deferred = false;
    for value in values {
        let (type_name, key) = key_named(value).ok_or_else(|| {
            Error::invalid(
                format!("fields.{name}"),
                corlith_core::Text::plain("a reference is `key:<type>/<key>`"),
            )
        })?;
        if !takes.is_empty() && !takes.iter().any(|taken| taken == &type_name) {
            return Err(Error::invalid(
                format!("fields.{name}"),
                corlith_core::Text::plain(format!(
                    "`key:{type_name}/{key}` is of type `{type_name}`; this field takes only {}",
                    takes.join(", ")
                )),
            ));
        }
        match site.item_by_key(target, &type_name, &key).await? {
            Some(id) => out.push(Value::String(id.to_string())),
            None => {
                let named = (target.to_owned(), type_name.clone(), key.clone());
                if !creating.0.contains(&named) {
                    return Err(Error::invalid(
                        format!("fields.{name}"),
                        corlith_core::Text::plain(format!(
                            "`key:{type_name}/{key}` names no item, here or in the files"
                        )),
                    ));
                }
                needs.insert(named);
                deferred = true;
                out.push(Value::String(Uuid::now_v7().to_string()));
            }
        }
    }
    let resolved = match value {
        Value::Array(_) => Value::Array(out),
        _ => out.into_iter().next().unwrap_or(Value::Null),
    };
    Ok(if deferred {
        Resolved::Coming(resolved)
    } else {
        Resolved::Now(resolved)
    })
}

/// What a file gives, as a save takes it.
#[derive(Debug, Default)]
struct Given {
    /// Values resolved now; `null` for each field the file empties.
    fields: Map<String, Value>,
    /// References to items the import creates, as the file gives them.
    deferred: Map<String, Value>,
    /// The same references, a stand-in id for each item still to be made: checked, never saved.
    coming: Map<String, Value>,
    needs: BTreeSet<Named>,
    /// For each formatted text the file gives, how its format is named (`format basic`,
    /// `format plain → basic`).
    formats: BTreeMap<String, String>,
    /// The fields the item holds a value of that the file neither gives nor marks `kept`.
    left: Vec<String>,
}

/// The text format of each element of `value` — a formatted text, or a list of them —, in
/// order; `None` for one that is no formatted text (the save refuses it).
fn formats_in(value: &Value) -> Vec<Option<String>> {
    let of = |value: &Value| {
        corlith_entity::FormattedText::from_value(value).map(|text| text.format.to_string())
    };
    match value {
        Value::Array(values) => values.iter().map(of).collect(),
        single => vec![of(single)],
    }
}

/// How the format of formatted text `value`, given over `stored`, is named: whichever format it
/// is written in, whether the text is new or changed (forty-seventh review AN2) — a format is
/// what the text may do once published. A list whose elements differ in format, before or after,
/// is named element by element, each against the stored one at its place: `format 1: plain →
/// full, 2: basic` (forty-ninth review AP9). `None` when `value` is no formatted text.
fn format_named(stored: Option<&Value>, value: &Value) -> Option<String> {
    let after = formats_in(value);
    let before = stored.map(formats_in).unwrap_or_default();
    let change = |before: Option<&String>, after: &str| match before {
        Some(before) if before != after => format!("{before} → {after}"),
        _ => after.to_owned(),
    };
    let first = after.iter().flatten().next()?;
    let one_format = |formats: &[Option<String>]| formats.windows(2).all(|two| two[0] == two[1]);
    if one_format(&after) && one_format(&before) {
        let before = before.first().and_then(Option::as_ref);
        return Some(format!("format {}", change(before, first)));
    }
    let named: Vec<String> = after
        .iter()
        .enumerate()
        .filter_map(|(at, format)| {
            let before = before.get(at).and_then(Option::as_ref);
            Some(format!("{}: {}", at + 1, change(before, format.as_ref()?)))
        })
        .collect();
    Some(format!("format {}", named.join(", ")))
}

/// Whether `value`, given for `field`, holds nothing once saved: an empty value, or formatted
/// text without a text.
fn gives_nothing(field: &corlith_entity::FieldDefinition, value: &Value) -> bool {
    content_files::is_empty(value)
        || (field.field_type.as_str() == corlith_entity::FORMATTED_TEXT
            && value.get("value").and_then(Value::as_str) == Some(""))
}

/// The value `base` (the version a change builds on) holds for field `name`, if not empty.
fn held<'a>(base: Option<&'a Entity>, name: &str) -> Option<&'a Value> {
    base.and_then(|base| base.fields.get(name))
        .filter(|value| !content_files::is_empty(value))
}

/// The body field as file `file` gives it (its text is the body; no text, no body given),
/// against `base`; a body the same but for its line ends is the one stored (AL13).
fn given_body(
    body: Option<bool>,
    file: &ItemFile,
    base: Option<&Entity>,
    given: &mut Given,
) -> Result<()> {
    match (body, &file.body, &file.body_format) {
        (None, Some(_), _) => Err(Error::invalid(
            "body",
            corlith_core::Text::plain("this type has no body field a file's text can hold"),
        )),
        (Some(false), _, Some(_)) | (None, None, Some(_)) => Err(Error::invalid(
            "body_format",
            corlith_core::Text::plain("only a formatted body names its format"),
        )),
        (Some(true), Some(_), None) => Err(Error::invalid(
            "body_format",
            corlith_core::Text::plain("a formatted body names its format"),
        )),
        // No text: the file gives no body, and the one stored stays (`values: { body: null }`
        // empties it).
        (Some(_), None, _) => Ok(()),
        // Only an empty line: a body given empty.
        (Some(_), Some(text), _) if text.is_empty() => {
            if held(base, BODY).is_some() {
                given.fields.insert(BODY.to_owned(), Value::Null);
            }
            Ok(())
        }
        (Some(false), Some(text), None) => {
            let value = match held(base, BODY) {
                Some(Value::String(stored)) if plain_lines(stored) == *text => {
                    Value::String(stored.clone())
                }
                _ => Value::String(text.clone()),
            };
            given.fields.insert(BODY.to_owned(), value);
            Ok(())
        }
        (Some(true), Some(text), Some(format)) => {
            let stored = held(base, BODY).and_then(corlith_entity::FormattedText::from_value);
            let value = match &stored {
                Some(stored)
                    if stored.format.as_str() == format && plain_lines(&stored.value) == *text =>
                {
                    held(base, BODY).cloned().unwrap_or(Value::Null)
                }
                _ => serde_json::json!({ "format": format, "value": text }),
            };
            given.fields.insert(BODY.to_owned(), value);
            Ok(())
        }
        (None, None, None) => Ok(()),
    }
}

/// What file `file` (of `subtype`) gives, as a save takes it, against `base` (the version a
/// change builds on; `None` for a new item): its body and values, every reference resolved now
/// or deferred until the item it names is made, `null` for each field it gives empty that `base`
/// holds. A field it does not give, or marks `kept`, is not in what it gives: the save keeps it.
async fn fields_of(
    site: &Reads<'_>,
    subtype: &Subtype,
    file: &ItemFile,
    creating: &Creating<'_>,
    base: Option<&Entity>,
) -> Result<Given> {
    let mut given = Given::default();
    let body = content_files::body_field(subtype);
    let emptied = file.body.is_none() && file.values.get(BODY).is_some_and(content_files::is_empty);
    if body.is_some() && ((file.values.contains_key(BODY) && !emptied) || file.kept.contains(BODY))
    {
        return Err(Error::invalid(
            format!("fields.{BODY}"),
            corlith_core::Text::plain(
                "the body is the text after the front matter, not a value (`body: null` with no text empties it)",
            ),
        ));
    }
    given_body(body, file, base, &mut given)?;
    for name in &file.kept {
        if subtype.field(name).is_none() {
            return Err(Error::invalid(
                format!("kept.{name}"),
                corlith_core::Text::plain("not a field of this type"),
            ));
        }
        if file.values.contains_key(name) {
            return Err(Error::invalid(
                format!("kept.{name}"),
                corlith_core::Text::plain("a field is given a value or kept, not both"),
            ));
        }
    }
    for (name, value) in &file.values {
        let field = subtype.field(name).ok_or_else(|| {
            Error::invalid(
                format!("fields.{name}"),
                corlith_core::Text::plain("not a field of this type"),
            )
        })?;
        if !content_files::carried(field) {
            return Err(Error::invalid(
                format!("fields.{name}"),
                corlith_core::Text::plain(format!(
                    "a field of type `{}`, which content files do not carry (mark it `kept`)",
                    field.field_type
                )),
            ));
        }
        if gives_nothing(field, value) {
            // Emptied only when the file says so, and only what holds a value.
            if held(base, name).is_some() {
                given.fields.insert(name.clone(), Value::Null);
            }
            continue;
        }
        match content_files::reference_target(field) {
            Some(target) => {
                match resolved_reference(site, field, &target, value, (creating, &mut given.needs))
                    .await?
                {
                    Resolved::Now(value) => {
                        given.fields.insert(name.clone(), value);
                    }
                    Resolved::Coming(standing_in) => {
                        given.deferred.insert(name.clone(), value.clone());
                        given.coming.insert(name.clone(), standing_in);
                    }
                }
            }
            None => {
                given.fields.insert(name.clone(), value.clone());
            }
        }
    }
    for (name, value) in &given.fields {
        let formatted = subtype
            .field(name)
            .is_some_and(|field| field.field_type.as_str() == corlith_entity::FORMATTED_TEXT);
        if formatted && let Some(named) = format_named(held(base, name), value) {
            given.formats.insert(name.clone(), named);
        }
    }
    given.left = left_by(subtype, file, base);
    if !given.coming.is_empty() {
        // Everything a save asks of them but that their items exist (forty-seventh review AN3).
        site.coming_fields(subtype, base, given.coming.clone())
            .await?;
    }
    Ok(given)
}

/// The fields of `subtype` that `base` holds a value of and `file` neither gives nor marks
/// `kept`, as an outcome names them (forty-seventh review AN5).
fn left_by(subtype: &Subtype, file: &ItemFile, base: Option<&Entity>) -> Vec<String> {
    subtype
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .filter(|name| held(base, name).is_some())
        .filter(|name| {
            !file.values.contains_key(*name)
                && !file.kept.contains(*name)
                && !(*name == BODY && file.body.is_some())
        })
        .map(|name| format!("fields.{name}"))
        .collect()
}

/// `changes` as the dry run and the result name them: a field the file empties as emptied, a
/// formatted text with its format (forty-fifth review AL1, AL8; forty-seventh review AN2).
fn named_changes(changes: Vec<String>, given: &Given) -> Vec<String> {
    changes
        .into_iter()
        .map(|change| {
            let Some(name) = change.strip_prefix("fields.") else {
                return change;
            };
            if given.fields.get(name).is_some_and(Value::is_null) {
                return format!("{change} (emptied)");
            }
            match given.formats.get(name) {
                Some(format) => format!("{change} ({format})"),
                None => change,
            }
        })
        .collect()
}

/// The note a stage move of an import leaves, where the move asks for one.
const MOVE_NOTE: &str = "Moved by an import of content files";

/// Whether `file` has the version published by its save: one with a stage is by its moves alone.
fn published_by_save(file: &ItemFile) -> bool {
    file.published && file.stage.is_none()
}

/// The refusal of a file that would take down what is published.
fn no_takedown() -> Error {
    Error::invalid(
        "published",
        corlith_core::Text::plain(
            "an import never takes an item down: `corlith content unpublish` does",
        ),
    )
}

/// Where a version goes besides its values: its stage and its address.
#[derive(Debug, Default)]
struct InPlace {
    moves: Vec<String>,
    address: Option<String>,
}

/// The stage and the address `file` gives a version of an item of `subtype`: `stored` is the
/// version's row (`None`: still to be made), `item` the item and `slot` where its address is.
/// `changes` holds the content the import saves, and gets what is found; so does `left`.
async fn placement(
    site: &Reads<'_>,
    (subtype, file): (&Subtype, &ItemFile),
    stored: Option<&Entity>,
    (item, slot): (Option<Uuid>, &str),
    (changes, left): (&mut Vec<String>, &mut Vec<String>),
) -> Result<InPlace> {
    let mut out = InPlace::default();
    let live = stored.is_some_and(|stored| stored.status);
    match &file.stage {
        Some(stage) => {
            let route = site
                .stage_route(
                    subtype,
                    stored,
                    !changes.is_empty(),
                    (stage, file.published),
                )
                .await?;
            left.extend(route.left.iter().map(|name| (*name).to_owned()));
            if !route.moves.is_empty() {
                changes.push(format!(
                    "stage ({} → {stage} by {})",
                    route.from,
                    route.moves.join(", ")
                ));
                if file.published && !live && !route.left.contains(&"published") {
                    changes.push("published".to_owned());
                }
            }
            out.moves = route.moves;
        }
        None if file.published && !live && site.staged(subtype).await? => {
            return Err(Error::invalid("published", crate::stages::needs_a_move()));
        }
        None => {}
    }
    let entity_type = subtype.entity_type.as_str();
    let current = match item {
        Some(id) => site.typed_address((entity_type, id, slot)).await?,
        None => None,
    };
    match (&file.address, current) {
        (None, Some(_)) => left.push("address".to_owned()),
        (Some(wanted), Some(current)) if *wanted == current => {}
        (Some(wanted), current) => {
            let path = site.address_for((entity_type, item, slot), wanted).await?;
            if current.as_ref() != Some(&path) {
                changes.push(match current {
                    Some(current) => format!("address ({current} → {path})"),
                    None => format!("address ({path})"),
                });
                out.address = Some(path);
            }
        }
        (None, None) => {}
    }
    Ok(out)
}

/// `error` of the translation into `language`, its fields named as the file has them.
fn in_translation(language: &str, error: Error) -> Error {
    match error {
        Error::Validation(errors) => {
            let mut prefixed = ValidationErrors::new();
            for (field, messages) in errors.iter() {
                for message in messages {
                    prefixed.add(format!("translations.{language}.{field}"), message.clone());
                }
            }
            Error::Validation(prefixed)
        }
        Error::AccessDenied(why) => {
            Error::access_denied(format!("the translation into `{language}`: {why}"))
        }
        other => other,
    }
}

/// What the translations of a file come to, as its item's outcome names it.
#[derive(Debug, Default)]
struct Translated {
    planned: Vec<PlannedTranslation>,
    needs: BTreeSet<Named>,
    changes: Vec<String>,
    left: Vec<String>,
}

/// The translations of `file` (of `subtype`) planned, each over the one `original` has in its
/// language (`None`: an item still to be made has none). One the item has and the file does not
/// give is left as it is, and named.
async fn plan_translations(
    site: &Reads<'_>,
    (subtype, file): (&Subtype, &ItemFile),
    creating: &Creating<'_>,
    original: Option<&Entity>,
) -> Result<Translated> {
    let held = match original {
        Some(original) => site.translations(original).await?,
        None => BTreeMap::new(),
    };
    let mut out = Translated::default();
    for (language, given) in &file.translations {
        let of = (original, held.get(language));
        Box::pin(plan_translation(
            site,
            (subtype, file),
            (language, given),
            creating,
            of,
            &mut out,
        ))
        .await
        .map_err(|error| in_translation(language, error))?;
    }
    out.left.extend(
        held.keys()
            .filter(|language| !file.translations.contains_key(*language))
            .map(|language| format!("translations.{language}")),
    );
    Ok(out)
}

/// One translation planned, added to `out`: decided as adding or changing it by hand would be.
async fn plan_translation(
    site: &Reads<'_>,
    (subtype, item): (&Subtype, &ItemFile),
    (language, given): (&str, &TranslationFile),
    creating: &Creating<'_>,
    (original, held): (Option<&Entity>, Option<&Entity>),
    out: &mut Translated,
) -> Result<()> {
    let file = given.as_item(item);
    let body = file.body.as_ref().map(|_| BODY);
    let named = file.values.keys().chain(&file.kept).map(String::as_str);
    for name in named.chain(body) {
        if subtype.field(name).is_some_and(|field| !field.per_language) {
            return Err(Error::invalid(
                format!("fields.{name}"),
                corlith_core::msg!("kernel-api-field-shared"),
            ));
        }
    }
    let publish = published_by_save(&file);
    let (action, given, mut changes, stored) = match held {
        None => {
            let unsaved = site
                .unsaved_translation(subtype, original, language)
                .await?;
            let given = fields_of(site, subtype, &file, creating, Some(&unsaved)).await?;
            let save = site
                .new_translation(
                    subtype,
                    &unsaved,
                    file.title.clone(),
                    given.fields.clone(),
                    publish,
                )
                .await?;
            let mut changes = save.changes;
            if publish {
                changes.push("published".to_owned());
            }
            (Action::Create, given, changes, None)
        }
        Some(held) => {
            if !site.knows_language(language).await? {
                return Err(Error::invalid(
                    "language",
                    corlith_core::msg!("kernel-language-not-a-site-language"),
                ));
            }
            let (stored, latest) = site.latest_item(held.id).await?;
            if stored.status && !file.published {
                return Err(no_takedown());
            }
            let given = fields_of(site, subtype, &file, creating, Some(&latest)).await?;
            let publish = publish && !stored.status;
            let save = site
                .changed_translation(
                    subtype,
                    stored.id,
                    latest.revision_id,
                    file.title.clone(),
                    given.fields.clone(),
                    publish,
                )
                .await?;
            let action = Action::Update {
                id: stored.id,
                expected: latest.revision_id,
                publish,
            };
            (action, given, save.changes, Some(stored))
        }
    };
    changes.extend(given.deferred.keys().map(|name| format!("fields.{name}")));
    let mut changes = named_changes(changes, &given);
    let mut left = given.left;
    let place = placement(
        site,
        (subtype, &file),
        stored.as_ref(),
        (original.map(|original| original.id), language),
        (&mut changes, &mut left),
    )
    .await?;
    let action = match action {
        Action::Update { id, expected, .. } if changes.is_empty() => {
            Action::Unchanged { id, expected }
        }
        action => action,
    };
    let prefixed = |name: String| format!("translations.{language}.{name}");
    if matches!(action, Action::Create) {
        out.changes.push(format!("translations.{language} (new)"));
    }
    out.changes.extend(changes.into_iter().map(prefixed));
    out.left.extend(left.into_iter().map(prefixed));
    out.needs.extend(given.needs);
    out.planned.push(PlannedTranslation {
        language: language.to_owned(),
        title: file.title,
        published: publish,
        fields: given.fields,
        deferred: given.deferred,
        action,
        moves: place.moves,
        address: place.address,
    });
    Ok(())
}

/// One item file planned: what it names, what it would change, decided as the save would.
async fn plan_item(
    site: &Reads<'_>,
    (path, kind, place_type, place_key): (&str, Kind, &Identifier, &Identifier),
    text: &str,
    manifest: &Manifest,
    creating: &Creating<'_>,
) -> Result<PlannedItem> {
    let file = ItemFile::parse(path, text)?;
    if file.type_name != place_type.as_str() || file.key != place_key.as_str() {
        return Err(refused(
            path,
            "its `type` and `key` are not the ones its path names",
        ));
    }
    if !manifest.types(kind).contains(place_type.as_str()) {
        return Err(refused(
            path,
            format!(
                "the manifest does not list `{place_type}` under `{}`",
                kind.dir()
            ),
        ));
    }
    let entity_type = kind.entity_type();
    let subtype = site.item_type(entity_type, place_type.as_str()).await?;
    let held = site.key_holder(&subtype, place_key.as_str()).await?;
    let mut created_at = None;
    let (action, mut given, changes, stored) = match held {
        crate::keys::Held::Retired => {
            return Err(Error::invalid(
                "key",
                corlith_core::msg!("kernel-keys-retired"),
            ));
        }
        crate::keys::Held::Free => {
            created_at = match &file.created {
                Some(text) => {
                    site.may_set_dates()?;
                    Some(dated(text)?)
                }
                None => None,
            };
            let given = fields_of(site, &subtype, &file, creating, None).await?;
            site.key_for(&subtype, place_key.as_str(), None).await?;
            let save = site
                .new_item(
                    &subtype,
                    file.title.clone(),
                    given.fields.clone(),
                    published_by_save(&file),
                )
                .await?;
            let mut changes = save.changes;
            changes.push("key".to_owned());
            if created_at.is_some() {
                changes.push("created".to_owned());
            }
            if published_by_save(&file) {
                changes.push("published".to_owned());
            }
            changes.extend(given.deferred.keys().map(|name| format!("fields.{name}")));
            (Action::Create, given, changes, None)
        }
        crate::keys::Held::By(id) => {
            // Compared with, and changed as, the version a change builds on (AL5).
            let (stored, latest) = site.latest_item(id).await?;
            let mut given = fields_of(site, &subtype, &file, creating, Some(&latest)).await?;
            // An item keeps the date it has; a file that says another is named.
            if let Some(text) = &file.created
                && dated(text)?.timestamp() != stored.created_at.timestamp()
            {
                given.left.push("created".to_owned());
            }
            let save = site
                .changed_item(
                    &subtype,
                    id,
                    Some(latest.revision_id),
                    Some(file.title.clone()),
                    given.fields.clone(),
                )
                .await?;
            let expected = save
                .expected
                .ok_or_else(|| Error::internal("a change without its revision"))?;
            let mut changes = save.changes.clone();
            let publish = match (stored.status, file.published) {
                (true, false) => return Err(no_takedown()),
                (false, true) if published_by_save(&file) => {
                    site.published_item(&subtype, id, true).await?;
                    changes.push("published".to_owned());
                    true
                }
                _ => false,
            };
            changes.extend(given.deferred.keys().map(|name| format!("fields.{name}")));
            let action = Action::Update {
                id,
                expected,
                publish,
            };
            (action, given, changes, Some(stored))
        }
    };
    let mut changes = named_changes(changes, &given);
    let place = placement(
        site,
        (&subtype, &file),
        stored.as_ref(),
        (stored.as_ref().map(|stored| stored.id), NO_LANGUAGE),
        (&mut changes, &mut given.left),
    )
    .await?;
    let translated = plan_translations(site, (&subtype, &file), creating, stored.as_ref()).await?;
    changes.extend(translated.changes);
    given.left.extend(translated.left);
    given.needs.extend(translated.needs);
    // Its translations come after the item itself.
    given.needs.remove(&(
        entity_type.to_owned(),
        subtype.name.to_string(),
        place_key.to_string(),
    ));
    let action = match action {
        Action::Update { id, expected, .. } if changes.is_empty() => {
            Action::Unchanged { id, expected }
        }
        action => action,
    };
    Ok(PlannedItem {
        path: path.to_owned(),
        entity_type,
        type_name: subtype.name.to_string(),
        key: place_key.to_string(),
        published: published_by_save(&file),
        title: file.title,
        fields: given.fields,
        deferred: given.deferred,
        needs: given.needs,
        action,
        changes,
        left: given.left,
        created_at,
        moves: place.moves,
        address: place.address,
        translations: translated.planned,
        source: digest_of(&plain_lines(text)),
    })
}

/// A file's `created`, read.
fn dated(text: &str) -> Result<chrono::DateTime<chrono::Utc>> {
    content_files::created_date(text, chrono::Utc::now()).ok_or_else(|| {
        Error::invalid(
            "created",
            corlith_core::Text::plain("a date and time (RFC 3339) that is not in the future"),
        )
    })
}

/// The addresses the files of a plan give.
fn addresses_given(items: &[PlannedItem]) -> GivenAddresses {
    let mut given = GivenAddresses::default();
    for item in items {
        for (slot, address) in item.addresses() {
            given.add(address, slot, &item.path);
        }
    }
    given
}

/// `error` of a save of the file at `path`, with the file named: a refused value as the plan's
/// errors name it, any other in its message. What kind of error it is stays.
fn of_file(path: &str, error: Error) -> Error {
    let named = |why: String| format!("{path}: {why}");
    match error {
        Error::Validation(_) => {
            let mut problems = ValidationErrors::new();
            file_problem(&mut problems, path, error);
            Error::Validation(problems)
        }
        Error::NotFound(what) => Error::NotFound(named(what)),
        Error::AccessDenied(why) => Error::AccessDenied(named(why)),
        Error::Conflict(why) => Error::Conflict(named(why)),
        Error::RateLimited {
            message,
            retry_after,
        } => Error::rate_limited(named(message), retry_after),
        Error::Config(why) => Error::Config(named(why)),
        Error::Plugin(why) => Error::Plugin(named(why)),
        Error::Storage(why) => Error::Storage(named(why)),
        Error::Internal(why) => Error::Internal(named(why)),
        Error::Unauthenticated => Error::Unauthenticated,
    }
}

/// Refuse a second item of the import that is given an address another one is given, as the store
/// would: an item's own address answers in every language, a translation's in its language alone.
/// An item and its own translations may share one.
fn shared_addresses(items: &[PlannedItem], problems: &mut ValidationErrors) {
    let mut given: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for item in items {
        for (slot, address) in item.addresses() {
            let others = given.entry(address).or_default();
            let clash = others
                .iter()
                .find(|(path, other)| *path != item.path && slots_meet(slot, other))
                .map(|(path, _)| *path);
            others.push((&item.path, slot));
            if let Some(first) = clash {
                let why = format!("`{address}` is the address `{first}` gives its item");
                file_problem(
                    problems,
                    &item.path,
                    Error::invalid("address", corlith_core::Text::plain(why)),
                );
            }
        }
    }
}

/// `items` in an order where each comes after the items of the import it names; refused when
/// files name each other in a circle.
fn in_order(items: Vec<PlannedItem>) -> Result<Vec<PlannedItem>> {
    let mut left = items;
    let mut done: BTreeSet<Named> = BTreeSet::new();
    let mut out = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let (ready, waiting): (Vec<PlannedItem>, Vec<PlannedItem>) = left
            .into_iter()
            .partition(|item| item.needs.iter().all(|named| done.contains(named)));
        if ready.is_empty() {
            let circle: Vec<&str> = waiting.iter().map(|item| item.path.as_str()).collect();
            return Err(refused(
                circle.first().copied().unwrap_or("."),
                format!(
                    "these files name each other in a circle: {} (import one first without the reference)",
                    circle.join(", ")
                ),
            ));
        }
        for item in &ready {
            done.insert((
                item.entity_type.to_owned(),
                item.type_name.clone(),
                item.key.clone(),
            ));
        }
        out.extend(ready);
        left = waiting;
    }
    Ok(out)
}

/// The link with key `id` among `links`, at any depth, with the key of the link it is below.
fn find_link<'a>(
    links: &'a mut [MenuLink],
    id: &str,
    parent: Option<&str>,
) -> Option<(Option<String>, &'a mut MenuLink)> {
    for link in links.iter_mut() {
        if link.id == id {
            return Some((parent.map(str::to_owned), link));
        }
        let own = link.id.clone();
        if let Some(found) = find_link(&mut link.children, id, Some(&own)) {
            return Some(found);
        }
    }
    None
}

/// `stored` with every link of `wanted` (depth first, each with its parent's key, its target
/// resolved) added or set as it says; links `wanted` does not name are kept. A link is never
/// moved to another parent (removing it and importing again does that).
fn merged(stored: &[MenuLink], wanted: &[(Option<String>, MenuLink)]) -> Result<Vec<MenuLink>> {
    let mut links = stored.to_vec();
    for (parent, link) in wanted {
        match find_link(&mut links, &link.id, None) {
            Some((at, found)) => {
                if at != *parent {
                    return Err(Error::invalid(
                        format!("links.{}", link.id),
                        corlith_core::Text::plain(
                            "an import does not move a link to another parent: remove it and import again",
                        ),
                    ));
                }
                found.title.clone_from(&link.title);
                found.target = link.target.clone();
                found.position = link.position;
                found.enabled = link.enabled;
            }
            None => match parent {
                None => links.push(link.clone()),
                Some(parent) => {
                    find_link(&mut links, parent, None)
                        .ok_or_else(|| Error::not_found(format!("link `{parent}`")))?
                        .1
                        .children
                        .push(link.clone());
                }
            },
        }
    }
    Ok(links)
}

/// `links` of a file, depth first, each with its parent's key.
fn flattened(links: &[LinkFile], parent: Option<&str>, out: &mut Vec<(Option<String>, LinkFile)>) {
    for link in links {
        out.push((
            parent.map(str::to_owned),
            LinkFile {
                children: Vec::new(),
                ..link.clone()
            },
        ));
        flattened(&link.children, Some(&link.id), out);
    }
}

/// The item or term `link` names, if it names one; refused unless it names exactly one target.
fn link_named(link: &LinkFile) -> Result<Option<Named>> {
    let field = format!("links.{}", link.id);
    let given = [&link.item, &link.term, &link.path, &link.url]
        .iter()
        .filter(|target| target.is_some())
        .count();
    if given != 1 {
        return Err(Error::invalid(
            field,
            corlith_core::Text::plain("a link names one of `item`, `term`, `path` and `url`"),
        ));
    }
    let named = |text: &String, entity_type: &str| -> Result<Named> {
        let (type_name, key) = content_files::split_named(text).ok_or_else(|| {
            Error::invalid(field.clone(), corlith_core::Text::plain("`<type>/<key>`"))
        })?;
        Ok((
            entity_type.to_owned(),
            type_name.to_string(),
            key.to_string(),
        ))
    };
    if let Some(text) = &link.item {
        return named(text, Kind::Content.entity_type()).map(Some);
    }
    if let Some(text) = &link.term {
        return named(text, Kind::Term.entity_type()).map(Some);
    }
    Ok(None)
}

/// The target of `link`, its item or term by the id `known` holds for it.
fn target_of(link: &LinkFile, known: &BTreeMap<Named, Uuid>) -> Result<LinkTarget> {
    let id = |named: Named| {
        known
            .get(&named)
            .copied()
            .ok_or_else(|| Error::not_found(format!("item `{}/{}`", named.1, named.2)))
    };
    Ok(match (link_named(link)?, &link.path, &link.url) {
        (Some(named), _, _) if named.0 == Kind::Content.entity_type() => {
            LinkTarget::Item { id: id(named)? }
        }
        (Some(named), _, _) => LinkTarget::Term { id: id(named)? },
        (None, Some(path), _) => LinkTarget::Path { path: path.clone() },
        (None, None, Some(url)) => LinkTarget::Url { url: url.clone() },
        (None, None, None) => return Err(Error::internal("a link checked")),
    })
}

/// The links of a file as the menu stores them, depth first with their parents' keys: an item by
/// its id, or by its key where the `stored` link names the same one so.
fn wanted_links(
    stored: &Menu,
    links: &[(Option<String>, LinkFile)],
    known: &BTreeMap<Named, Uuid>,
) -> Result<Vec<(Option<String>, MenuLink)>> {
    let by_key: BTreeMap<&str, (&LinkTarget, String)> = stored
        .flatten()
        .into_iter()
        .filter_map(|(_, _, link)| {
            let (_, name) = crate::paths::reference(&link.target)?;
            let written = format!("{}/{}", name.subtype, name.key);
            Some((link.id.as_str(), (&link.target, written)))
        })
        .collect();
    links
        .iter()
        .map(|(parent, link)| {
            let mut target = target_of(link, known)?;
            if let Some((kept, written)) = by_key.get(link.id.as_str()) {
                let named = match kept {
                    LinkTarget::KeyedTerm(_) => &link.term,
                    _ => &link.item,
                };
                if named.as_ref() == Some(written) {
                    target = (*kept).clone();
                }
            }
            Ok((
                parent.clone(),
                MenuLink {
                    id: link.id.clone(),
                    title: link.title.clone(),
                    target,
                    position: link.position,
                    enabled: link.enabled,
                    children: Vec::new(),
                },
            ))
        })
        .collect()
}

/// The keys of the links `wanted` adds or sets differently from `stored`, compared as the menu
/// stores them: the merged menu checked and normalised as the gate will (a title cleaned, a
/// path made canonical), so a file differing only in what the save normalises is no change
/// (forty-fifth review AL13).
fn link_changes(stored: &Menu, wanted: &[(Option<String>, MenuLink)]) -> Result<Vec<String>> {
    let normal = Menu {
        links: merged(&stored.links, wanted)?,
        ..stored.clone()
    }
    .normalised()
    .map_err(Error::Validation)?;
    let (mut before, mut after) = (stored.links.clone(), normal.links);
    let mut changes = Vec::new();
    for (_, link) in wanted {
        let old = find_link(&mut before, &link.id, None).map(|(at, found)| (at, found.clone()));
        let new = find_link(&mut after, &link.id, None).map(|(at, found)| (at, found.clone()));
        let same = match (old, new) {
            (Some((was_at, was)), Some((now_at, now))) => {
                was_at == now_at
                    && was.title == now.title
                    && was.target == now.target
                    && was.position == now.position
                    && was.enabled == now.enabled
            }
            _ => false,
        };
        if !same {
            changes.push(format!("links.{}", link.id));
        }
    }
    Ok(changes)
}

/// The menu file at `path` planned against the menu stored now: the ids of the items and terms
/// its links name (`known`: placeholders for those the import creates).
async fn plan_menu(
    site: &Reads<'_>,
    (path, text): (&str, &str),
    file: MenuFile,
    creating: &Creating<'_>,
) -> Result<PlannedMenu> {
    let stored = site.menu(&file.menu).await.map_err(|_| {
        refused(
            path,
            "no such menu on this site: import the configuration first",
        )
    })?;
    let mut links = Vec::new();
    flattened(&file.links, None, &mut links);
    let mut seen = BTreeSet::new();
    let mut known = BTreeMap::new();
    for (_, link) in &links {
        if !seen.insert(link.id.clone()) {
            return Err(Error::invalid(
                format!("links.{}", link.id),
                corlith_core::Text::plain("named twice"),
            ));
        }
        if let Some(named) = link_named(link)? {
            match site.item_by_key(&named.0, &named.1, &named.2).await? {
                Some(id) => {
                    known.insert(named, id);
                }
                None if creating.0.contains(&named) => {
                    // Made by this import before the menus: its link is new.
                    known.insert(named, Uuid::nil());
                }
                None => {
                    return Err(Error::invalid(
                        format!("links.{}", link.id),
                        corlith_core::Text::plain(format!(
                            "`{}/{}` names no item, here or in the files",
                            named.1, named.2
                        )),
                    ));
                }
            }
        }
    }
    let changes = link_changes(&stored, &wanted_links(&stored, &links, &known)?)?;
    Ok(PlannedMenu {
        path: path.to_owned(),
        menu: file.menu,
        links,
        changes,
        stored: digest_of(&serde_json::to_string(&stored).map_err(Error::internal)?),
        source: digest_of(&plain_lines(text)),
    })
}

struct ContentImport;

fn outcome_of(item: &PlannedItem) -> &'static str {
    match item.action {
        Action::Create => "created",
        Action::Update { .. } => "updated",
        Action::Unchanged { .. } => "unchanged",
    }
}

fn imported(plan: &ImportPlan, dry_run: bool) -> Imported {
    let mut files: Vec<FileOutcome> = plan
        .items
        .iter()
        .map(|item| FileOutcome {
            path: item.path.clone(),
            outcome: outcome_of(item).to_owned(),
            changes: item.changes.clone(),
            left: item.left.clone(),
        })
        .collect();
    files.extend(plan.menus.iter().map(|menu| {
        FileOutcome {
            path: menu.path.clone(),
            outcome: if menu.changes.is_empty() {
                "unchanged"
            } else {
                "updated"
            }
            .to_owned(),
            changes: menu.changes.clone(),
            left: Vec::new(),
        }
    }));
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let count = |outcome: &str| files.iter().filter(|file| file.outcome == outcome).count();
    Imported {
        dry_run,
        created: count("created"),
        updated: count("updated"),
        unchanged: count("unchanged"),
        files,
        passed_over: plan.passed_over.clone(),
        digest: plan_digest(plan),
    }
}

/// `value` of a deferred reference with each `key:<type>/<key>` resolved to the item's id now.
async fn resolved_now(site: &Writes<'_>, target: &str, value: &Value) -> Result<Value> {
    let one = |value: &Value| {
        let value = value.clone();
        async move {
            let (type_name, key) =
                key_named(&value).ok_or_else(|| Error::internal("a reference checked"))?;
            site.item_by_key(target, &type_name, &key)
                .await?
                .map(|id| Value::String(id.to_string()))
                .ok_or_else(|| Error::not_found(format!("item `{type_name}/{key}`")))
        }
    };
    match value {
        Value::Array(values) => {
            let mut out = Vec::with_capacity(values.len());
            for value in values {
                out.push(one(value).await?);
            }
            Ok(Value::Array(out))
        }
        single => one(single).await,
    }
}

/// What a run of an import has done so far.
#[derive(Debug, Default)]
struct Done {
    /// Every revision written: (item, revision).
    written: Vec<(Uuid, Uuid)>,
    created: usize,
    updated: usize,
    /// The menus changed, by name.
    menus: Vec<String>,
}

// The commit's futures are split into one async function per step, each save boxed where it is
// awaited: a save's future (the entity service's whole write) is deep, and an optimised build
// computes the layout of a future that holds several of them inline past the compiler's query
// depth (`cargo xtask ci` builds the release binary before the tests for this reason).
impl ContentImport {
    /// Save each planned item in the plan's order, each decided again as it is saved; what is
    /// done is added to `done` as it is made. The addresses made from a pattern meanwhile keep off
    /// those the files give to other items, so that each is free when its turn comes. An error names
    /// its file.
    async fn save_items(site: &Writes<'_>, plan: &ImportPlan, done: &mut Done) -> Result<()> {
        let given = Arc::new(addresses_given(&plan.items));
        for item in &plan.items {
            let saved = Box::pin(Self::save_item(site, item, done));
            crate::paths::keeping_off(&given, &item.path, saved)
                .await
                .map_err(|error| of_file(&item.path, error))?;
        }
        Ok(())
    }

    /// The values an item (or a translation) of `item`'s type saves: those planned, each deferred
    /// reference resolved now.
    async fn fields_now(
        site: &Writes<'_>,
        item: &PlannedItem,
        (fields, deferred): (&Map<String, Value>, &Map<String, Value>),
    ) -> Result<Map<String, Value>> {
        let mut fields = fields.clone();
        if deferred.is_empty() {
            return Ok(fields);
        }
        let subtype = site.item_type(item.entity_type, &item.type_name).await?;
        for (name, value) in deferred {
            let target = subtype
                .field(name)
                .and_then(content_files::reference_target)
                .ok_or_else(|| Error::internal("a reference field checked"))?;
            fields.insert(
                name.clone(),
                Box::pin(resolved_now(site, &target, value)).await?,
            );
        }
        Ok(fields)
    }

    /// Save one planned item; what is done is added to `done`.
    async fn save_item(site: &Writes<'_>, item: &PlannedItem, done: &mut Done) -> Result<()> {
        let fields = (&item.fields, &item.deferred);
        let fields = Box::pin(Self::fields_now(site, item, fields)).await?;
        let version = match &item.action {
            Action::Unchanged { .. } => return Ok(()),
            Action::Create => {
                let made = Box::pin(site.create_item_made(
                    NewItemRequest {
                        entity_type: item.entity_type.to_owned(),
                        subtype: item.type_name.clone(),
                        title: item.title.clone(),
                        fields,
                        published: item.published,
                        key: Some(item.key.clone()),
                    },
                    item.created_at,
                ))
                .await?;
                done.written.push((made.id, made.revision_id));
                done.created += 1;
                (made.id, made.revision_id)
            }
            Action::Update {
                id,
                expected,
                publish,
            } => {
                let (_, made) = Box::pin(site.change_item(ItemChangeRequest {
                    entity_type: item.entity_type.to_owned(),
                    subtype: item.type_name.clone(),
                    id: *id,
                    expected: *expected,
                    title: Some(item.title.clone()),
                    fields,
                    set_key: None,
                    replace_key: false,
                }))
                .await?;
                let mut at = *expected;
                if let Some(made) = made {
                    at = made.revision_id;
                    done.written.push((made.id, at));
                }
                done.updated += 1;
                if *publish {
                    let (_, made) = Box::pin(site.publish_item(
                        (item.entity_type, &item.type_name),
                        *id,
                        true,
                        None,
                    ))
                    .await?;
                    if let Some(made) = made {
                        at = made.revision_id;
                        done.written.push((made.id, at));
                    }
                }
                (*id, at)
            }
        };
        let address = item.address.as_deref();
        let place = (version.0, NO_LANGUAGE);
        Box::pin(Self::put_in_place(
            site,
            (item.entity_type, version),
            &item.moves,
            (place, address),
            done,
        ))
        .await?;
        for translation in &item.translations {
            Box::pin(Self::save_translation(
                site,
                (item, version.0),
                translation,
                done,
            ))
            .await
            .map_err(|error| in_translation(&translation.language, error))?;
        }
        Ok(())
    }

    /// Make `moves` on the version saved (`id` at revision `at`), then give its item its address.
    async fn put_in_place(
        site: &Writes<'_>,
        (entity_type, (id, at)): (&str, (Uuid, Uuid)),
        moves: &[String],
        ((item, slot), address): ((Uuid, &str), Option<&str>),
        done: &mut Done,
    ) -> Result<()> {
        let mut at = at;
        for name in moves {
            let request = MoveRequest::new(name, MOVE_NOTE);
            let made = Box::pin(site.move_item((id, at), Version::Latest, &request)).await?;
            at = made.revision_id;
            done.written.push((id, at));
        }
        if let Some(address) = address {
            Box::pin(site.give_address((entity_type, item, slot), address)).await?;
        }
        Ok(())
    }

    /// Save one planned translation of item `original`.
    async fn save_translation(
        site: &Writes<'_>,
        (item, original): (&PlannedItem, Uuid),
        translation: &PlannedTranslation,
        done: &mut Done,
    ) -> Result<()> {
        let fields = (&translation.fields, &translation.deferred);
        let language = translation.language.as_str();
        let version = match &translation.action {
            Action::Unchanged { .. } => return Ok(()),
            Action::Create => {
                let fields = Box::pin(Self::fields_now(site, item, fields)).await?;
                let subtype = site.item_type(item.entity_type, &item.type_name).await?;
                let edit = crate::EntityEdit {
                    title: translation.title.clone(),
                    published: translation.published,
                    fields,
                };
                let made =
                    Box::pin(site.add_translation(&subtype, (original, language), edit)).await?;
                done.written.push((made.id, made.revision_id));
                (made.id, made.revision_id)
            }
            Action::Update {
                id,
                expected,
                publish,
            } => {
                let fields = Box::pin(Self::fields_now(site, item, fields)).await?;
                let subtype = site.item_type(item.entity_type, &item.type_name).await?;
                let made = Box::pin(site.change_translation(
                    &subtype,
                    (*id, *expected, original),
                    translation.title.clone(),
                    fields,
                    *publish,
                ))
                .await?;
                let at = made.map_or(*expected, |made| made.revision_id);
                if at != *expected {
                    done.written.push((*id, at));
                }
                (*id, at)
            }
        };
        let address = translation.address.as_deref();
        Box::pin(Self::put_in_place(
            site,
            (item.entity_type, version),
            &translation.moves,
            ((original, language), address),
            done,
        ))
        .await
    }

    /// Change each planned menu as its file says, the links' items named by the ids they have
    /// now; each change through the gate (`menu.update`).
    async fn save_menus(site: &Writes<'_>, plan: &ImportPlan, done: &mut Done) -> Result<()> {
        for menu in &plan.menus {
            if menu.changes.is_empty() {
                continue;
            }
            Box::pin(Self::save_menu(site, menu))
                .await
                .map_err(|error| of_file(&menu.path, error))?;
            done.menus.push(menu.menu.clone());
        }
        Ok(())
    }

    /// Change one planned menu as its file says.
    async fn save_menu(site: &Writes<'_>, menu: &PlannedMenu) -> Result<()> {
        let mut known = BTreeMap::new();
        for (_, link) in &menu.links {
            if let Some(named) = link_named(link)? {
                let id = site
                    .item_by_key(&named.0, &named.1, &named.2)
                    .await?
                    .ok_or_else(|| Error::not_found(format!("item `{}/{}`", named.1, named.2)))?;
                known.insert(named, id);
            }
        }
        Box::pin(site.change_menu(&menu.menu, &move |stored: &Menu| {
            merged(&stored.links, &wanted_links(stored, &menu.links, &known)?)
        }))
        .await?;
        Ok(())
    }

    /// Every item, then every menu: the first failure stops the run.
    async fn save_all(site: &Writes<'_>, plan: &ImportPlan, done: &mut Done) -> Result<()> {
        Box::pin(Self::save_items(site, plan, done)).await?;
        Box::pin(Self::save_menus(site, plan, done)).await
    }
}

/// A digest of what a plan would do, file by file — each file's text, what it does, the version it
/// changes, what it leaves: the dry run prints it, `expect` holds the run to it, and the
/// `started` record names it (forty-seventh review AN13). A dry run of the same files on the same
/// site gives the same one until something either names changes.
fn plan_digest(plan: &ImportPlan) -> String {
    let mut lines: Vec<String> = plan
        .items
        .iter()
        .map(|item| {
            let over = std::iter::once(&item.action)
                .chain(item.translations.iter().map(|one| &one.action))
                .map(|action| match action {
                    Action::Create => "-".to_owned(),
                    Action::Update { id, expected, .. } | Action::Unchanged { id, expected } => {
                        format!("{id}@{expected}")
                    }
                })
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{}|{}|{over}|{}|{}|{}",
                item.path,
                outcome_of(item),
                item.changes.join(","),
                item.left.join(","),
                item.source
            )
        })
        .chain(plan.menus.iter().map(|menu| {
            format!(
                "{}|{}|{}|{}",
                menu.path,
                menu.stored,
                menu.changes.join(","),
                menu.source
            )
        }))
        .collect();
    lines.sort();
    digest_of(&format!(
        "corlith.content-import-plan.3\n{}",
        lines.join("\n")
    ))
}

#[async_trait]
impl Tool<AppContext, Invoker> for ContentImport {
    type Input = ImportInput;
    type Output = Imported;
    type Plan = ImportPlan;

    fn definition(&self) -> &'static Definition {
        &IMPORT_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ImportInput) -> Result<ImportPlan> {
        operator_only(site)?;
        let (manifest, files, passed_over) = placed(&input.files)?;
        let mut problems = ValidationErrors::new();
        // What the import creates: the items its files name that no item has now.
        let mut creating = BTreeSet::new();
        for (_, place, _) in &files {
            if let Place::Item {
                kind,
                type_name,
                key,
            } = place
                && let Ok(subtype) = site.item_type(kind.entity_type(), type_name.as_str()).await
                && site.key_holder(&subtype, key.as_str()).await? == crate::keys::Held::Free
            {
                creating.insert((
                    kind.entity_type().to_owned(),
                    type_name.to_string(),
                    key.to_string(),
                ));
            }
        }
        let creating = Creating(&creating);
        let mut items = Vec::new();
        let mut menus = Vec::new();
        for (path, place, text) in &files {
            match place {
                Place::Item {
                    kind,
                    type_name,
                    key,
                } => match plan_item(
                    site,
                    (path, *kind, type_name, key),
                    text,
                    &manifest,
                    &creating,
                )
                .await
                {
                    Ok(item) => items.push(item),
                    Err(error) => file_problem(&mut problems, path, error),
                },
                Place::Menu { name } => {
                    let planned = match MenuFile::parse(path, text) {
                        Ok(file) if file.menu != name.as_str() => {
                            Err(refused(path, "its `menu` is not the one its path names"))
                        }
                        Ok(_) if !manifest.menu.contains(name.as_str()) => {
                            Err(refused(path, "the manifest does not list this menu"))
                        }
                        Ok(file) => plan_menu(site, (path, text), file, &creating).await,
                        Err(error) => Err(error),
                    };
                    match planned {
                        Ok(menu) => menus.push(menu),
                        Err(error) => file_problem(&mut problems, path, error),
                    }
                }
                Place::Manifest => {}
            }
        }
        shared_addresses(&items, &mut problems);
        problems.into_result()?;
        Ok(ImportPlan {
            items: in_order(items)?,
            menus,
            passed_over,
            expect: input.expect,
        })
    }

    /// The run held to the digest it was given, if it was; recorded as started (nothing is
    /// written if that fails); each item saved in the plan's order, then each menu; then recorded as completed with what was done — also when a save
    /// fails part way, so what was written is recorded. A save's error is the run's error; a
    /// failure to record after it is logged beside it.
    async fn commit(&self, site: &Writes<'_>, plan: ImportPlan) -> Result<Imported> {
        let report = imported(&plan, false);
        if plan
            .expect
            .as_ref()
            .is_some_and(|expect| *expect != report.digest)
        {
            return Err(Error::conflict(
                "the import would not do what its dry run listed (a file or an item changed meanwhile), and nothing was changed: run it with --dry-run again",
            ));
        }
        let run = Uuid::now_v7();
        Box::pin(site.record_import(
            run,
            (&[], &[]),
            serde_json::json!({
                "phase": "started",
                "files": report.files.len(),
                "plan": report.digest,
            }),
        ))
        .await?;
        let mut done = Done::default();
        let saved = Box::pin(Self::save_all(site, &plan, &mut done)).await;
        let recorded = Box::pin(site.record_import(
            run,
            (&done.written, &done.menus),
            serde_json::json!({
                "phase": "completed",
                "completed": saved.is_ok(),
                "created": done.created,
                "updated": done.updated,
            }),
        ))
        .await;
        match (saved, recorded) {
            (Err(error), Err(unrecorded)) => {
                tracing::error!(%run, %unrecorded, "an import failed part way and its completion could not be recorded");
                Err(error)
            }
            (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
            (Ok(()), Ok(())) => Ok(report),
        }
    }

    fn text(&self, output: &Imported) -> Vec<String> {
        let mut lines: Vec<String> = output
            .passed_over
            .iter()
            .map(|path| format!("{path}: passed over (not a content file)"))
            .collect();
        lines.extend(output.files.iter().map(|file| {
            let changes = if file.changes.is_empty() {
                String::new()
            } else {
                format!(" ({})", file.changes.join(", "))
            };
            let verb = if output.dry_run {
                format!("would be {}", file.outcome)
            } else {
                file.outcome.clone()
            };
            let left = if file.left.is_empty() {
                String::new()
            } else {
                format!("; left as it is, not in the file: {}", file.left.join(", "))
            };
            format!("{}: {verb}{changes}{left}", file.path)
        }));
        lines.push(format!(
            "{}{} created, {} updated, {} unchanged.",
            if output.dry_run {
                "Dry run: nothing was changed. "
            } else {
                ""
            },
            output.created,
            output.updated,
            output.unchanged
        ));
        if output.dry_run {
            lines.push(format!(
                "To import exactly this, run again with --expect {}.",
                output.digest
            ));
        }
        lines
    }
}

impl Preview<AppContext, Invoker> for ContentImport {
    fn preview(&self, plan: &ImportPlan) -> Imported {
        imported(plan, true)
    }
}

// ---------------------------------------------------------------------------------------
// content.prune
// ---------------------------------------------------------------------------------------

const PRUNE_TOOL: Definition = Definition {
    name: "content.prune",
    summary: "Delete the items and terms that have a key but no file in a directory of content files (with what deleting each removes too; an item that only refers to one loses the reference, and is listed), and the menu links a menu's file does not have, among the types and menus its manifest lists; each deletion recorded in the audit log. Run it with --dry-run first: a real run needs --expect, the digest of the set the dry run listed. A type with no file at all is refused, and a menu without its file is left as it is. The operator's only. Destructive: confirmed, never run for an API token on any front and not offered to agents until the approval inbox exists.",
    permissions: &[content_files::CONTENT_FILES],
    authority: false,
    effect: Effect::Destructive,
    idempotent: true,
    audit: Some(actions::CONTENT_DELETE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        files: Files::TreeIn("files"),
        ..CliShape::words(&["content", "prune"])
    },
    not_on: &[(Front::Api, ON_THE_SERVER), (Front::Agent, ON_THE_SERVER)],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PruneInput {
    /// The content files, by path relative to the directory (the command line reads them from
    /// `DIR`, refusing links and anything outside it).
    files: BTreeMap<String, String>,
    /// The digest the dry run printed: a real run is refused unless it would delete exactly the
    /// set the dry run listed — the same items, at the same revisions, with the same items
    /// removed with them and the same items losing a reference, and the same links, stored as
    /// they were (so a changed or wrong directory deletes nothing unseen).
    #[serde(default)]
    expect: Option<String>,
}

/// An item a prune removes or rewrites, as its plan read it.
#[derive(Debug, Clone)]
struct Listed {
    entity_type: String,
    type_name: String,
    id: Uuid,
    /// Its current revision, and its latest version's (the same without a version in review).
    revision: Uuid,
    latest: Uuid,
    title: String,
}

impl From<Entity> for Listed {
    fn from(item: Entity) -> Self {
        Self {
            entity_type: item.entity_type.to_string(),
            type_name: item.subtype.to_string(),
            id: item.id,
            revision: item.revision_id,
            latest: item.latest_revision_id(),
            title: item.title,
        }
    }
}

impl Listed {
    /// As a line of the digest names it.
    fn line(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.entity_type, self.type_name, self.id, self.revision, self.latest
        )
    }

    /// As a report names it.
    fn shown(&self) -> String {
        format!(
            "{}/{} {}: {}",
            self.entity_type, self.type_name, self.id, self.title
        )
    }
}

/// A keyed item a prune deletes.
#[derive(Debug, Clone)]
struct Doomed {
    key: String,
    item: Listed,
    /// What deleting it removes besides: translations, items a `cascade` reference removes.
    with: Vec<Listed>,
    /// What deleting it rewrites: the items a `set_null` reference to one of them is taken out of.
    rewrites: Vec<Listed>,
}

impl Doomed {
    /// The set its deletion is held to, after what the run did already: what was listed for it,
    /// less what an earlier deletion of the run removed, each item the run rewrote at the
    /// revision that gave it.
    fn hold(&self, gone: &Gone) -> corlith_entity::DeletionHold {
        let versions = |item: &Listed| corlith_entity::HeldVersions {
            current: item.revision,
            latest: item.latest,
        };
        gone.hold(&corlith_entity::DeletionHold {
            removes: std::iter::once(&self.item)
                .chain(&self.with)
                .map(|item| (item.id, versions(item)))
                .collect(),
            rewrites: self
                .rewrites
                .iter()
                .map(|item| (item.id, item.revision))
                .collect(),
            // A prune lists what it removes and rewrites; what is left empty it does not tell.
            embeds: None,
        })
    }
}

/// The links a prune removes from one menu.
#[derive(Debug, Clone)]
struct DoomedLinks {
    /// The menu as the plan read it: the change is held to it.
    stored: Menu,
    /// The keys of the links to remove.
    gone: BTreeSet<String>,
}

impl DoomedLinks {
    /// The links `stored` is left with; a conflict unless it is still the menu the plan read.
    fn over(&self, stored: &Menu) -> Result<Vec<MenuLink>> {
        if *stored != self.stored {
            return Err(Error::conflict(
                "the menu changed meanwhile: run it with --dry-run again",
            ));
        }
        Ok(without(&stored.links, &self.gone))
    }
}

pub(super) struct PrunePlan {
    items: Vec<Doomed>,
    /// Links to remove, by menu.
    links: BTreeMap<String, DoomedLinks>,
    expect: Option<String>,
    /// The digest of the set ([`set_digest`](Self::set_digest)).
    digest: String,
}

impl PrunePlan {
    fn of(
        items: Vec<Doomed>,
        links: BTreeMap<String, DoomedLinks>,
        expect: Option<String>,
    ) -> Result<Self> {
        let mut plan = Self {
            items,
            links,
            expect,
            digest: String::new(),
        };
        plan.digest = plan.set_digest()?;
        Ok(plan)
    }

    fn count(&self) -> usize {
        self.items
            .iter()
            .map(|item| 1 + item.with.len())
            .sum::<usize>()
            + self
                .links
                .values()
                .map(|links| links.gone.len())
                .sum::<usize>()
    }

    /// The digest of the set: every item (kind, type, key, id, revisions) with what goes with it
    /// and what loses a reference to it, every link (menu, key, and the link as it is stored),
    /// sorted (forty-fifth review AL2, forty-seventh review AN4).
    fn set_digest(&self) -> Result<String> {
        let mut lines = Vec::new();
        for doomed in &self.items {
            let of = doomed.item.id;
            lines.push(format!("item|{}|{}", doomed.key, doomed.item.line()));
            lines.extend(
                doomed
                    .with
                    .iter()
                    .map(|item| format!("with|{of}|{}", item.line())),
            );
            lines.extend(
                doomed
                    .rewrites
                    .iter()
                    .map(|item| format!("rewrites|{of}|{}", item.line())),
            );
        }
        for (menu, links) in &self.links {
            let mut stored = links.stored.links.clone();
            for id in &links.gone {
                let link = find_link(&mut stored, id, None)
                    .map(|(parent, link)| serde_json::to_string(&(parent, &*link)))
                    .transpose()
                    .map_err(Error::internal)?
                    .ok_or_else(|| Error::internal("a link to remove that is not stored"))?;
                lines.push(format!("link|{menu}|{id}|{}", digest_of(&link)));
            }
        }
        lines.sort();
        Ok(digest_of(&format!(
            "corlith.content-prune.2\n{}",
            lines.join("\n")
        )))
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Pruned {
    /// Nothing was changed: this is what would be.
    dry_run: bool,
    /// The items deleted: `<type>/<key>: <title>`.
    items: Vec<String>,
    /// What deleting them removes besides: `<type>/<key> → <entity type>/<type> <id>: <title>`.
    with: Vec<String>,
    /// The items that stay and lose a reference to a deleted one, each saved as a new revision:
    /// `<type>/<key> → <entity type>/<type> <id>: <title>`.
    rewritten: Vec<String>,
    /// The menu links removed: `<menu>/<key>`.
    links: Vec<String>,
    /// How many deletions in all, what goes with them included.
    count: usize,
    /// The digest of the set (what `--expect` takes).
    digest: String,
}

fn pruned(plan: &PrunePlan, dry_run: bool) -> Pruned {
    let named = |doomed: &Doomed| format!("{}/{}", doomed.item.type_name, doomed.key);
    // What the run itself deletes is listed as deleted, not as rewritten on the way.
    let deleted: BTreeSet<Uuid> = plan
        .items
        .iter()
        .flat_map(|doomed| std::iter::once(&doomed.item).chain(&doomed.with))
        .map(|item| item.id)
        .collect();
    Pruned {
        dry_run,
        items: plan
            .items
            .iter()
            .map(|doomed| format!("{}: {}", named(doomed), doomed.item.title))
            .collect(),
        with: plan
            .items
            .iter()
            .flat_map(|doomed| {
                doomed
                    .with
                    .iter()
                    .map(move |item| format!("{} → {}", named(doomed), item.shown()))
            })
            .collect(),
        rewritten: plan
            .items
            .iter()
            .flat_map(|doomed| doomed.rewrites.iter().map(move |item| (doomed, item)))
            .filter(|(_, item)| !deleted.contains(&item.id))
            .map(|(doomed, item)| format!("{} → {}", named(doomed), item.shown()))
            .collect(),
        links: plan
            .links
            .iter()
            .flat_map(|(menu, links)| links.gone.iter().map(move |id| format!("{menu}/{id}")))
            .collect(),
        count: plan.count(),
        digest: plan.digest.clone(),
    }
}

/// Whether export writes `link` (a link to an item or a term without a key is not written, so
/// a prune never removes it).
fn expressible(link: &MenuLink, keyed: &KeyIndex) -> bool {
    match &link.target {
        LinkTarget::Item { id } | LinkTarget::Term { id } => keyed.contains_key(id),
        LinkTarget::KeyedItem(name) => has_key(keyed, Kind::Content, name),
        LinkTarget::KeyedTerm(name) => has_key(keyed, Kind::Term, name),
        LinkTarget::Path { .. } | LinkTarget::Url { .. } => true,
    }
}

/// Whether an item of `kind` has the key `name` names now.
fn has_key(keys: &KeyIndex, kind: Kind, name: &KeyName) -> bool {
    keys.values().any(|(entity_type, subtype, key)| {
        entity_type == kind.entity_type()
            && subtype == name.subtype.as_str()
            && key == name.key.as_str()
    })
}

/// The keys of `links` to remove: not in `kept`, written by export, and with nothing below
/// them that stays. Whether every link of `links` goes.
fn doomed_links(
    links: &[MenuLink],
    kept: &BTreeSet<String>,
    keyed: &KeyIndex,
    out: &mut BTreeSet<String>,
) -> bool {
    let mut all_go = true;
    for link in links {
        let below_go = doomed_links(&link.children, kept, keyed, out);
        if below_go && !kept.contains(&link.id) && expressible(link, keyed) {
            out.insert(link.id.clone());
        } else {
            all_go = false;
        }
    }
    all_go
}

/// `links` without those whose key is in `gone` (each with nothing below it left).
fn without(links: &[MenuLink], gone: &BTreeSet<String>) -> Vec<MenuLink> {
    links
        .iter()
        .filter(|link| !gone.contains(&link.id))
        .map(|link| MenuLink {
            children: without(&link.children, gone),
            ..link.clone()
        })
        .collect()
}

/// The item files of a prune's directory, read: what each names, checked against its path and
/// the manifest; the menu files by menu. Every problem reported against its file.
fn prune_files(
    manifest: &Manifest,
    files: &[PlacedFile<'_>],
) -> Result<(BTreeSet<Named>, BTreeMap<String, MenuFile>)> {
    let mut present: BTreeSet<Named> = BTreeSet::new();
    let mut menu_files = BTreeMap::new();
    let mut problems = ValidationErrors::new();
    for (path, place, text) in files {
        match place {
            Place::Item {
                kind,
                type_name,
                key,
            } => {
                let read = ItemFile::parse(path, text).and_then(|file| {
                    if file.type_name != type_name.as_str() || file.key != key.as_str() {
                        Err(refused(
                            path,
                            "its `type` and `key` are not the ones its path names",
                        ))
                    } else if !manifest.types(*kind).contains(type_name.as_str()) {
                        Err(refused(
                            path,
                            format!(
                                "the manifest does not list `{type_name}` under `{}`",
                                kind.dir()
                            ),
                        ))
                    } else {
                        Ok(())
                    }
                });
                match read {
                    Ok(()) => {
                        present.insert((
                            kind.entity_type().to_owned(),
                            type_name.to_string(),
                            key.to_string(),
                        ));
                    }
                    Err(error) => file_problem(&mut problems, path, error),
                }
            }
            Place::Menu { name } => match MenuFile::parse(path, text) {
                Ok(file) if file.menu != name.as_str() => file_problem(
                    &mut problems,
                    path,
                    refused(path, "its `menu` is not the one its path names"),
                ),
                Ok(file) => {
                    menu_files.insert(name.to_string(), file);
                }
                Err(error) => file_problem(&mut problems, path, error),
            },
            Place::Manifest => {}
        }
    }
    problems.into_result()?;
    Ok((present, menu_files))
}

struct ContentPrune;

impl ContentPrune {
    /// The keyed items of the manifest's types that have no file, each with what deleting it
    /// removes besides; refused for a type that has keyed items and no file at all (a wrong or
    /// emptied directory would delete every one of them).
    async fn doomed_items(
        site: &Reads<'_>,
        manifest: &Manifest,
        present: &BTreeSet<Named>,
        keys: &[(Uuid, String, String, String)],
    ) -> Result<Vec<Doomed>> {
        let mut items = Vec::new();
        let mut problems = ValidationErrors::new();
        for kind in Kind::ALL {
            for type_name in manifest.types(kind) {
                let subtype = site.item_type(kind.entity_type(), type_name).await?;
                let of_type: Vec<&(Uuid, String, String, String)> = keys
                    .iter()
                    .filter(|(_, entity_type, of, _)| {
                        entity_type == kind.entity_type() && of == type_name
                    })
                    .collect();
                let files = present
                    .iter()
                    .filter(|(entity_type, of, _)| {
                        entity_type == kind.entity_type() && of == type_name
                    })
                    .count();
                if files == 0 && !of_type.is_empty() {
                    problems.add(
                        format!("files.{}/{type_name}", kind.dir()),
                        corlith_core::Text::plain(format!(
                            "no file of `{type_name}`, which has {} keyed item(s): a prune never runs over a type without any file",
                            of_type.len()
                        )),
                    );
                    continue;
                }
                for (id, entity_type, of, key) in of_type {
                    if present.contains(&(entity_type.clone(), of.clone(), key.clone())) {
                        continue;
                    }
                    let stored = site.removable_item(&subtype, *id).await?;
                    let effects = site.deletion_effects(*id).await?;
                    items.push(Doomed {
                        key: key.clone(),
                        item: Listed::from(stored),
                        with: effects
                            .removes
                            .into_iter()
                            .filter(|gone| gone.id != *id)
                            .map(Listed::from)
                            .collect(),
                        rewrites: effects.rewrites.into_iter().map(Listed::from).collect(),
                    });
                }
            }
        }
        problems.into_result()?;
        // An item an earlier listed one's deletion removes is listed with that one, not on its
        // own (in order, so two items whose references remove each other are listed once).
        let mut removed_with: BTreeSet<Uuid> = BTreeSet::new();
        items.retain(|item| {
            if removed_with.contains(&item.item.id) {
                return false;
            }
            removed_with.extend(item.with.iter().map(|with| with.id));
            true
        });
        Ok(items)
    }
}

#[async_trait]
impl Tool<AppContext, Invoker> for ContentPrune {
    type Input = PruneInput;
    type Output = Pruned;
    type Plan = PrunePlan;

    fn definition(&self) -> &'static Definition {
        &PRUNE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: PruneInput) -> Result<PrunePlan> {
        operator_only(site)?;
        let (manifest, files, _) = placed(&input.files)?;
        let (present, menu_files) = prune_files(&manifest, &files)?;
        // A wrong or emptied directory would delete everything in its scope.
        if present.is_empty() {
            return Err(refused(
                ".",
                "no item files: a prune never runs over a directory without any",
            ));
        }
        let keys = site.every_key().await?;
        let keyed: KeyIndex = keys
            .iter()
            .cloned()
            .map(|(id, entity_type, type_name, key)| (id, (entity_type, type_name, key)))
            .collect();
        let items = Box::pin(Self::doomed_items(site, &manifest, &present, &keys)).await?;
        let mut links = BTreeMap::new();
        for name in &manifest.menu {
            // A menu's links are pruned only against its own file: without one, it is left as
            // it is (forty-fifth review AL2).
            let Some(file) = menu_files.get(name) else {
                continue;
            };
            let stored = site.menu(name).await?;
            let mut flat = Vec::new();
            flattened(&file.links, None, &mut flat);
            let kept: BTreeSet<String> = flat.into_iter().map(|(_, link)| link.id).collect();
            let mut gone = BTreeSet::new();
            doomed_links(&stored.links, &kept, &keyed, &mut gone);
            if !gone.is_empty() {
                links.insert(name.clone(), DoomedLinks { stored, gone });
            }
        }
        PrunePlan::of(items, links, input.expect)
    }

    async fn commit(&self, site: &Writes<'_>, plan: PrunePlan) -> Result<Pruned> {
        let digest = &plan.digest;
        match &plan.expect {
            Some(expect) if expect == digest => {}
            Some(_) => {
                return Err(Error::conflict(
                    "the prune would not delete the set its dry run listed (something changed meanwhile): run it with --dry-run again",
                ));
            }
            None => {
                return Err(Error::invalid(
                    "expect",
                    corlith_core::Text::plain(format!(
                        "give --expect {digest}, the digest the dry run prints, to delete what it lists"
                    )),
                ));
            }
        }
        // The links first: a menu changed meanwhile stops the run before any item is deleted. A
        // run stopped later leaves the links removed, and says so. The other way round it would
        // leave links to deleted items, which have no key any more, so no later prune would
        // remove them (`expressible`).
        for (menu, links) in &plan.links {
            Box::pin(site.change_menu(menu, &|stored: &Menu| links.over(stored))).await?;
        }
        let links_too = if plan.links.is_empty() {
            ""
        } else {
            " and the listed menu links were removed"
        };
        let mut gone = Gone::default();
        for (done, doomed) in plan.items.iter().enumerate() {
            let hold = doomed.hold(&gone);
            let item = &doomed.item;
            let rewritten =
                Box::pin(site.remove_listed((&item.entity_type, &item.type_name), item.id, &hold))
                    .await
                    .map_err(|error| match error {
                        Error::Conflict(why) => Error::conflict(format!(
                            "`{}/{}` was not deleted, after {done} of {} item(s) were{links_too}: {why}; run it with --dry-run again",
                            item.type_name,
                            doomed.key,
                            plan.items.len()
                        )),
                        other => other,
                    })?;
            gone.removed.extend(hold.removes.into_keys());
            gone.rewritten.extend(rewritten);
        }
        Ok(pruned(&plan, false))
    }

    fn text(&self, output: &Pruned) -> Vec<String> {
        let verb = if output.dry_run {
            "Would delete"
        } else {
            "Deleted"
        };
        let mut lines: Vec<String> = output
            .items
            .iter()
            .map(|item| format!("{verb} {item}"))
            .chain(
                output
                    .with
                    .iter()
                    .map(|with| format!("{verb} with it {with}")),
            )
            .chain(output.rewritten.iter().map(|item| {
                if output.dry_run {
                    format!("Would remove a reference (a new revision) {item}")
                } else {
                    format!("Removed a reference (a new revision) {item}")
                }
            }))
            .chain(
                output
                    .links
                    .iter()
                    .map(|link| format!("{verb} the menu link {link}")),
            )
            .collect();
        if lines.is_empty() {
            lines.push("Nothing to prune.".to_owned());
        }
        if output.dry_run {
            lines.push(format!(
                "Dry run: nothing was changed. {} deletion(s). To delete these, run again with --yes --expect {}.",
                output.count, output.digest
            ));
        }
        lines
    }
}

impl Preview<AppContext, Invoker> for ContentPrune {
    fn preview(&self, plan: &PrunePlan) -> Pruned {
        pruned(plan, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn link(id: &str, target: LinkTarget, children: Vec<MenuLink>) -> MenuLink {
        MenuLink {
            id: id.to_owned(),
            title: id.to_owned(),
            target,
            position: 0,
            enabled: true,
            children,
        }
    }

    fn path(text: &str) -> LinkTarget {
        LinkTarget::Path {
            path: text.to_owned(),
        }
    }

    /// A menu file's links are laid over the stored ones: one set, one added below its parent,
    /// the others kept; a link is never moved to another parent.
    #[test]
    fn a_menu_file_is_laid_over_the_stored_links() {
        let stored = vec![
            link("a", path("/a"), vec![link("b", path("/b"), Vec::new())]),
            link("c", path("/c"), Vec::new()),
        ];
        let wanted = vec![
            (None, link("a", path("/a2"), Vec::new())),
            (Some("a".to_owned()), link("d", path("/d"), Vec::new())),
        ];
        let links = merged(&stored, &wanted).expect("merged");
        assert_eq!(links[0].target, path("/a2"));
        let below: Vec<&str> = links[0].children.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(below, ["b", "d"]);
        assert_eq!(links[1].id, "c");
        let moved = vec![(None, link("b", path("/b"), Vec::new()))];
        assert!(merged(&stored, &moved).is_err());
    }

    /// Forty-fifth review AL13: a link whose title differs from the stored one only in what the
    /// save cleans is no change, run after run; a real change is one.
    #[test]
    fn a_link_is_compared_as_the_menu_stores_it() {
        let stored = Menu {
            links: vec![link("a", path("/a"), Vec::new())],
            ..Menu::new(Identifier::new("main").expect("a name"), "Main")
        }
        .normalised()
        .expect("a menu");
        let mut untidy = link("a", path("/a"), Vec::new());
        untidy.title = "  a  ".to_owned();
        assert_eq!(
            link_changes(&stored, &[(None, untidy)]).expect("compared"),
            Vec::<String>::new()
        );
        let mut renamed = link("a", path("/a"), Vec::new());
        renamed.title = "b".to_owned();
        assert_eq!(
            link_changes(&stored, &[(None, renamed)]).expect("compared"),
            ["links.a"]
        );
    }

    /// Exploit (prune): a link with something that stays below it is kept, and a link export
    /// does not write (to an item without a key) is never removed.
    #[test]
    fn a_prune_removes_only_what_export_writes_and_nothing_above_what_stays() {
        let unkeyed = Uuid::now_v7();
        let stored = vec![
            link("a", path("/a"), vec![link("kept", path("/k"), Vec::new())]),
            link("b", path("/b"), vec![link("c", path("/c"), Vec::new())]),
            link("hidden", LinkTarget::Item { id: unkeyed }, Vec::new()),
            link("gone", LinkTarget::KeyedItem(about()), Vec::new()),
        ];
        let kept = BTreeSet::from(["kept".to_owned()]);
        let mut gone = BTreeSet::new();
        doomed_links(&stored, &kept, &KeyIndex::new(), &mut gone);
        assert_eq!(
            gone,
            BTreeSet::from(["b".to_owned(), "c".to_owned()]),
            "`a` holds a link that stays; `hidden` and `gone` are not written by export"
        );
        let left = without(&stored, &gone);
        let ids: Vec<&str> = left.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["a", "hidden", "gone"]);
        // An item has the key: export writes the link, so a file without it means it goes.
        let of = |kind: Kind| (kind.entity_type().to_owned(), "page".into(), "about".into());
        for (kind, goes) in [(Kind::Content, true), (Kind::Term, false)] {
            let keyed = KeyIndex::from([(Uuid::now_v7(), of(kind))]);
            let mut gone = BTreeSet::new();
            doomed_links(&stored, &kept, &keyed, &mut gone);
            assert_eq!(gone.contains("gone"), goes);
        }
    }

    fn about() -> KeyName {
        KeyName::parse("key:page/about").expect("a name")
    }

    /// A link that names its item by the key the file says goes on doing so; another item's does
    /// not.
    #[test]
    fn a_link_by_key_stays_one_when_the_file_names_the_same_item() {
        let stored = Menu {
            links: vec![link("a", LinkTarget::KeyedItem(about()), Vec::new())],
            ..Menu::new(Identifier::new("main").expect("a name"), "Main")
        };
        let id = Uuid::now_v7();
        for (key, same) in [("about", true), ("other", false)] {
            let mut skipped = Vec::new();
            let mut file = link_files(
                "main",
                &[link("a", path("/a"), Vec::new())],
                &KeyIndex::new(),
                &mut skipped,
            );
            file[0].path = None;
            file[0].item = Some(format!("page/{key}"));
            let links = vec![(None, file.remove(0))];
            let known = BTreeMap::from([(("content".into(), "page".into(), key.into()), id)]);
            let wanted = wanted_links(&stored, &links, &known).expect("wanted");
            let target = if same {
                LinkTarget::KeyedItem(about())
            } else {
                LinkTarget::Item { id }
            };
            assert_eq!(wanted[0].1.target, target);
        }
    }

    fn listed(title: &str, id: Uuid, revision: Uuid) -> Listed {
        Listed {
            entity_type: "content".to_owned(),
            type_name: "page".to_owned(),
            id,
            revision,
            latest: revision,
            title: title.to_owned(),
        }
    }

    fn doomed(key: &str, id: Uuid, revision: Uuid) -> Doomed {
        Doomed {
            key: key.to_owned(),
            item: listed(key, id, revision),
            with: Vec::new(),
            rewrites: Vec::new(),
        }
    }

    /// Forty-fifth review AL2: the digest names the set — another set of the same size, or the
    /// same items at another revision, has another digest; the same set has the same one.
    /// Forty-seventh review AN4: so do an item that loses a reference, and a link pointing
    /// elsewhere under the same key.
    #[test]
    fn a_prune_digest_names_the_set_not_its_size() {
        let (a, b, r1, r2) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        let plan =
            |items: Vec<Doomed>| PrunePlan::of(items, BTreeMap::new(), None).expect("a plan");
        let one = plan(vec![doomed("a", a, r1)]);
        assert_eq!(one.digest, plan(vec![doomed("a", a, r1)]).digest);
        assert_ne!(one.digest, plan(vec![doomed("b", b, r1)]).digest);
        assert_ne!(one.digest, plan(vec![doomed("a", a, r2)]).digest);
        let mut with = doomed("a", a, r1);
        with.with.push(listed("b", b, r2));
        let cascading = plan(vec![with]);
        assert_ne!(one.digest, cascading.digest);
        assert_eq!(cascading.count(), 2, "what goes with it is counted");
        let mut rewriting = doomed("a", a, r1);
        rewriting.rewrites.push(listed("b", b, r2));
        let rewriting = plan(vec![rewriting]);
        assert_ne!(one.digest, rewriting.digest);
        assert_ne!(cascading.digest, rewriting.digest);
        assert_eq!(rewriting.count(), 1, "what stays is no deletion");

        let links = |target: &str| {
            let stored = Menu {
                links: vec![link("l", path(target), Vec::new())],
                ..Menu::new(Identifier::new("main").expect("a name"), "Main")
            };
            let gone = BTreeSet::from(["l".to_owned()]);
            let links = BTreeMap::from([("main".to_owned(), DoomedLinks { stored, gone })]);
            PrunePlan::of(Vec::new(), links, None)
                .expect("a plan")
                .digest
        };
        assert_eq!(links("/a"), links("/a"));
        assert_ne!(links("/a"), links("/b"), "a link is more than its key");
    }

    /// Forty-ninth review AP8: a menu that is not the one the plan read is refused before any
    /// link is taken out of it, whatever differs — a link that stays, or the label —; the menu as
    /// it was read loses the listed links alone.
    #[test]
    fn a_prune_changes_only_the_menu_its_plan_read() {
        let menu = |links: Vec<MenuLink>| Menu {
            links,
            ..Menu::new(Identifier::new("main").expect("a name"), "Main")
        };
        let stored = menu(vec![
            link("gone", path("/a"), Vec::new()),
            link("stays", path("/b"), Vec::new()),
        ]);
        let doomed = DoomedLinks {
            stored: stored.clone(),
            gone: BTreeSet::from(["gone".to_owned()]),
        };
        let left = doomed.over(&stored).expect("the menu the plan read");
        assert_eq!(left, [link("stays", path("/b"), Vec::new())]);
        let mut renamed = stored.clone();
        renamed.label = "Other".to_owned();
        let elsewhere = menu(vec![
            link("gone", path("/a"), Vec::new()),
            link("stays", path("/c"), Vec::new()),
        ]);
        for changed in [renamed, elsewhere] {
            let refused = doomed.over(&changed);
            assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
        }
    }

    /// Forty-ninth review AP9 (exploit): two texts of a list that swap their formats read as no
    /// change of format, because the formats were named as a set. Each element is named against
    /// the stored one at its place; a list in one format is named by it once.
    #[test]
    fn the_formats_of_a_list_are_named_by_element() {
        let list = |formats: &[&str]| {
            Value::Array(
                formats
                    .iter()
                    .map(|format| json!({ "format": format, "value": "x" }))
                    .collect(),
            )
        };
        for (stored, given, named) in [
            (
                Some(&["plain", "full"][..]),
                &["full", "plain"][..],
                "format 1: plain → full, 2: full → plain",
            ),
            (
                Some(&["plain", "full"]),
                &["plain", "full"],
                "format 1: plain, 2: full",
            ),
            (
                Some(&["plain"]),
                &["plain", "full"],
                "format 1: plain, 2: full",
            ),
            (
                Some(&["plain", "full"]),
                &["full"],
                "format 1: plain → full",
            ),
            (
                Some(&["plain", "plain"]),
                &["full", "full"],
                "format plain → full",
            ),
            (Some(&["plain", "plain"]), &["plain"], "format plain"),
            (None, &["plain", "plain"], "format plain"),
        ] {
            let stored = stored.map(list);
            assert_eq!(
                format_named(stored.as_ref(), &list(given)).as_deref(),
                Some(named)
            );
        }
        let one = |format: &str| json!({ "format": format, "value": "x" });
        assert_eq!(
            format_named(Some(&one("plain")), &one("full")).as_deref(),
            Some("format plain → full")
        );
        let mixed = json!([5, one("full")]);
        assert_eq!(
            format_named(None, &mixed).as_deref(),
            Some("format 2: full")
        );
        assert_eq!(format_named(None, &json!([5])), None);
        assert_eq!(format_named(None, &json!([])), None);
    }

    /// Forty-seventh review AN4: a deletion is held to what was listed for it as the run left it
    /// — without what an earlier deletion removed, and at the revisions the run itself wrote;
    /// a version in review is not one of those.
    #[test]
    fn a_deletion_is_held_to_its_list_as_the_run_left_it() {
        let ids: Vec<Uuid> = (0..5).map(|_| Uuid::now_v7()).collect();
        let (r1, r2) = (Uuid::now_v7(), Uuid::now_v7());
        let at = |current, latest| corlith_entity::HeldVersions { current, latest };
        let mut item = doomed("a", ids[0], r1);
        item.with = vec![listed("b", ids[1], r1), listed("c", ids[2], r1)];
        item.with[1].latest = ids[4];
        item.rewrites = vec![listed("d", ids[3], r1)];
        let hold = item.hold(&Gone::default());
        assert_eq!(
            hold.removes,
            BTreeMap::from([
                (ids[0], at(r1, r1)),
                (ids[1], at(r1, r1)),
                (ids[2], at(r1, ids[4]))
            ])
        );
        assert_eq!(hold.rewrites, BTreeMap::from([(ids[3], r1)]));
        let after = Gone {
            removed: BTreeSet::from([ids[1]]),
            rewritten: BTreeMap::from([(ids[0], r2), (ids[2], r2), (ids[3], r2)]),
        };
        let hold = item.hold(&after);
        assert_eq!(
            hold.removes,
            BTreeMap::from([(ids[0], at(r2, r2)), (ids[2], at(r2, ids[4]))]),
            "the version in review stays, the current one is the run's own (AP7)"
        );
        assert_eq!(hold.rewrites, BTreeMap::from([(ids[3], r2)]));
    }

    /// Forty-seventh review AN12: an export is refused as soon as its files pass what an import
    /// reads, not once all of them are built; up to the bound they are kept.
    #[test]
    fn an_export_is_bounded_as_its_files_are_added() {
        let mut files = Gathered::within(10);
        files
            .add("a".to_owned(), "12345".to_owned())
            .expect("within");
        files
            .add("b".to_owned(), "12345".to_owned())
            .expect("at the bound");
        assert!(files.add("c".to_owned(), "1".to_owned()).is_err());
        assert_eq!(files.files.len(), 2);
    }

    /// Files that name each other in a circle are refused; otherwise each comes after what it
    /// names.
    #[test]
    fn items_are_ordered_by_what_they_name() {
        let item = |key: &str, needs: &[&str]| PlannedItem {
            created_at: None,
            path: format!("content/page/{key}.md"),
            entity_type: "content",
            type_name: "page".to_owned(),
            key: key.to_owned(),
            title: key.to_owned(),
            published: false,
            fields: Map::new(),
            deferred: Map::new(),
            needs: needs
                .iter()
                .map(|key| ("content".to_owned(), "page".to_owned(), (*key).to_owned()))
                .collect(),
            action: Action::Create,
            changes: Vec::new(),
            left: Vec::new(),
            source: String::new(),
            moves: Vec::new(),
            address: None,
            translations: Vec::new(),
        };
        let ordered =
            in_order(vec![item("a", &["b"]), item("b", &[]), item("c", &["a"])]).expect("ordered");
        let keys: Vec<&str> = ordered.iter().map(|item| item.key.as_str()).collect();
        assert_eq!(keys, ["b", "a", "c"]);
        assert!(in_order(vec![item("a", &["b"]), item("b", &["a"])]).is_err());
    }

    /// Every problem of a directory is reported against its file, the manifest's absence too; a
    /// file outside the layout's directories is passed over, one inside them not of the layout
    /// refused (forty-fifth review AL13).
    #[test]
    fn a_directory_without_a_manifest_or_with_a_stray_file_is_refused_by_file() {
        let files = BTreeMap::from([
            ("content/page/a.md".to_owned(), String::new()),
            ("content/page/About.md".to_owned(), String::new()),
            ("../escape.md".to_owned(), String::new()),
        ]);
        let Err(Error::Validation(errors)) = placed(&files) else {
            panic!("refused");
        };
        let fields: Vec<&str> = errors.iter().map(|(field, _)| field).collect();
        assert!(
            fields.contains(&"files.content/page/About.md"),
            "{fields:?}"
        );
        assert!(fields.contains(&"files.../escape.md"), "{fields:?}");
        assert!(fields.contains(&"files.corlith-content.yml"), "{fields:?}");
        let big = BTreeMap::from([(
            MANIFEST.to_owned(),
            "a".repeat(content_files::MAX_FILE_BYTES + 1),
        )]);
        assert!(placed(&big).is_err());
        let beside = BTreeMap::from([
            (MANIFEST.to_owned(), "format: 1\n".to_owned()),
            ("README.md".to_owned(), "# Our content".to_owned()),
            ("docs/how.md".to_owned(), "notes".to_owned()),
        ]);
        let (_, placed_files, passed_over) = placed(&beside).expect("placed");
        assert!(placed_files.is_empty());
        assert_eq!(passed_over, ["README.md", "docs/how.md"]);
    }
}
