//! Entity hook handlers for `file` and `image` fields. The kernel registers them on its
//! hook bus ([`register`] or [`hook_handlers`]):
//!
//! | Hook | What it does |
//! |---|---|
//! | `entity.validate` | claims the referenced temporary files for the save (their garbage-collection grace period restarts, so collection cannot delete them before `entity.saved` records the references); every referenced file exists; a file not already referenced by this entity must be one the *writer* may use ([`Writer`]), so nobody can attach — and so publish — someone else's upload; type, size and dimensions are within the field's settings |
//! | `entity.saved` | records which fields reference which files ([`FileStore::sync_references`]): referenced files become permanent, files that lost their last reference temporary |
//! | `entity.deleted` | removes the entity's references the same way |

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use corlith_core::hooks::{HookHandler, handler_fn};
use corlith_core::{HookBus, MachineName, Result};
use corlith_entity::hooks::EntityHook;
use corlith_entity::{Bundle, BundleStore, FieldDefinition};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::field::{FileField, FileFieldSettings};
use crate::files::{FileRecord, FileStatus, FileStore};

/// The provider name the handlers register under.
pub const PROVIDER: &str = crate::PROVIDER;

/// Who writes the entity being validated, as far as files are concerned (tenth review A2).
/// A reference this entity did not already hold is new, and a new reference is a use of the
/// file: attaching a private file to a published item serves it to every visitor. So a new
/// reference must be authorised for the *writer*, not judged by who owns the entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    /// Compiled-in code writing as the site: may reference any file.
    Site,
    /// A signed-in principal: may newly reference a file they own if they may upload
    /// (`upload`), and any file if they administer media (`administer`).
    Account {
        id: Option<Uuid>,
        upload: bool,
        administer: bool,
    },
    /// No author (a plugin's host write, a save nested inside another save's handlers): may
    /// keep the references the stored entity already holds, and add none.
    Nobody,
    /// Embedding without principals (this crate's own tests, tools with no accounts): the
    /// entity's owner is taken as the writer, as if they had saved it themselves. The kernel
    /// never uses this.
    EntityOwner,
}

/// Who writes the entity being validated, asked by the `entity.validate` handler.
pub type WriterOf = Arc<dyn Fn() -> Writer + Send + Sync>;

/// The `file`/`image` fields of a bundle.
fn file_fields(bundle: &Bundle) -> impl Iterator<Item = (&FieldDefinition, bool)> {
    bundle
        .fields
        .iter()
        .filter_map(|field| match field.field_type.as_str() {
            "file" => Some((field, false)),
            "image" => Some((field, true)),
            _ => None,
        })
}

/// The items of a field value (one value or a list).
fn items(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(items) => items.iter().collect(),
        Value::Null => Vec::new(),
        other => vec![other],
    }
}

/// `(field, file id)` for every file reference in `entity`'s file fields.
fn references(bundle: &Bundle, entity: &Value) -> Vec<(MachineName, Uuid)> {
    let mut found = Vec::new();
    for (field, _) in file_fields(bundle) {
        let value = &entity["fields"][field.name.as_str()];
        for item in items(value) {
            if let Some(id) = FileField::file_id(item) {
                found.push((field.name.clone(), id));
            }
        }
    }
    found
}

fn machine(value: &Value) -> Option<MachineName> {
    value.as_str().and_then(|text| MachineName::new(text).ok())
}

fn uuid(value: &Value) -> Option<Uuid> {
    value.as_str().and_then(|text| Uuid::parse_str(text).ok())
}

async fn bundle_of(bundles: &BundleStore, entity: &Value) -> Result<Option<Bundle>> {
    let (Some(entity_type), Some(bundle)) =
        (machine(&entity["entity_type"]), machine(&entity["bundle"]))
    else {
        return Ok(None);
    };
    bundles.get(&entity_type, &bundle).await.map(Some)
}

/// The problems of one reference, given the file (if it exists).
fn check(
    file: Option<&FileRecord>,
    settings: &FileFieldSettings,
    image: bool,
    writer: Writer,
    owner: Option<Uuid>,
    already_referenced: bool,
) -> Vec<String> {
    let Some(file) = file else {
        return vec!["references a file that does not exist".to_owned()];
    };
    let mut problems = Vec::new();
    if !already_referenced && !may_newly_reference(writer, file, owner) {
        problems.push("references a file that belongs to someone else".to_owned());
    }
    if !settings.allows(&file.mime, image) {
        problems.push(format!("does not accept files of type {}", file.mime));
    }
    if let Some(max) = settings.max_size.filter(|max| file.size > *max) {
        problems.push(format!("accepts files of at most {max} bytes"));
    }
    if image {
        let too_wide = settings
            .max_width
            .zip(file.width)
            .is_some_and(|(max, w)| w > max);
        let too_tall = settings
            .max_height
            .zip(file.height)
            .is_some_and(|(max, h)| h > max);
        if too_wide || too_tall {
            problems.push("the image is larger than this field allows".to_owned());
        }
    }
    problems
}

/// Whether `writer` may add a reference to `file` to an entity owned by `owner`.
fn may_newly_reference(writer: Writer, file: &FileRecord, owner: Option<Uuid>) -> bool {
    match writer {
        Writer::Site => true,
        Writer::Account {
            id,
            upload,
            administer,
        } => administer || (upload && id.is_some() && file.owner_id == id),
        Writer::Nobody => false,
        Writer::EntityOwner => file.owner_id.is_none() || file.owner_id == owner,
    }
}

async fn validate(
    files: &FileStore,
    bundles: &BundleStore,
    writer: Writer,
    payload: &Value,
) -> Result<Value> {
    let Some(bundle) = bundle_of(bundles, payload).await? else {
        return Ok(json!({}));
    };
    let wanted = references(&bundle, payload);
    if wanted.is_empty() {
        return Ok(json!({}));
    }
    let before: BTreeSet<Uuid> = references(&bundle, &payload["original"])
        .into_iter()
        .map(|(_, id)| id)
        .collect();
    let ids: Vec<Uuid> = wanted.iter().map(|(_, id)| *id).collect();
    // Claim first, then look: garbage collection cannot delete a claimed file before the
    // save records its reference, and a file it deleted just before is reported missing.
    files.claim_for_save(&ids).await?;
    let found: BTreeMap<Uuid, FileRecord> = files
        .find(&ids)
        .await?
        .into_iter()
        .map(|file| (file.id, file))
        .collect();
    let owner = uuid(&payload["owner_id"]);
    let mut errors: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (field, image) in file_fields(&bundle) {
        let settings = FileFieldSettings::parse(&field.settings).unwrap_or_default();
        for (_, id) in wanted.iter().filter(|(name, _)| name == &field.name) {
            let file = found.get(id);
            // A permanent file this entity already used stays usable whoever owns it.
            let already =
                before.contains(id) && file.is_some_and(|f| f.status == FileStatus::Permanent);
            for problem in check(file, &settings, image, writer, owner, already) {
                let messages = errors.entry(format!("fields.{}", field.name)).or_default();
                if !messages.contains(&problem) {
                    messages.push(problem);
                }
            }
        }
    }
    Ok(json!({ "errors": errors }))
}

async fn saved(files: &FileStore, bundles: &BundleStore, payload: &Value) -> Result<()> {
    let (Some(entity_type), Some(id)) = (machine(&payload["entity_type"]), uuid(&payload["id"]))
    else {
        return Ok(());
    };
    let Some(bundle) = bundle_of(bundles, payload).await? else {
        return Ok(());
    };
    files
        .sync_references(&entity_type, id, &references(&bundle, payload))
        .await
}

async fn deleted(files: &FileStore, payload: &Value) -> Result<()> {
    let (Some(entity_type), Some(id)) = (machine(&payload["entity_type"]), uuid(&payload["id"]))
    else {
        return Ok(());
    };
    files.sync_references(&entity_type, id, &[]).await
}

/// The handlers, by hook name. Register each under [`PROVIDER`] with the default priority.
pub fn hook_handlers(
    files: &FileStore,
    bundles: &BundleStore,
    writer: WriterOf,
) -> Vec<(&'static str, Arc<dyn HookHandler>)> {
    let (f1, b1) = (files.clone(), bundles.clone());
    let validate = handler_fn(move |payload: Value| {
        let (files, bundles) = (f1.clone(), b1.clone());
        // Asked in the saving task, where the writer is known.
        let writer = writer();
        async move { validate(&files, &bundles, writer, &payload).await }
    });
    let (f2, b2) = (files.clone(), bundles.clone());
    let saved = handler_fn(move |payload: Value| {
        let (files, bundles) = (f2.clone(), b2.clone());
        async move {
            saved(&files, &bundles, &payload).await?;
            Ok(Value::Null)
        }
    });
    let f3 = files.clone();
    let deleted = handler_fn(move |payload: Value| {
        let files = f3.clone();
        async move {
            deleted(&files, &payload).await?;
            Ok(Value::Null)
        }
    });
    vec![
        (EntityHook::Validate.name(), validate),
        (EntityHook::Saved.name(), saved),
        (EntityHook::Deleted.name(), deleted),
    ]
}

/// Register [`hook_handlers`] on `bus` for an embedding without principals
/// ([`Writer::EntityOwner`]). An application with accounts uses [`register_with`].
pub fn register(bus: &HookBus, files: &FileStore, bundles: &BundleStore) {
    register_with(bus, files, bundles, Arc::new(|| Writer::EntityOwner));
}

/// Register [`hook_handlers`] on `bus`, asking `writer` who writes each validated save.
pub fn register_with(bus: &HookBus, files: &FileStore, bundles: &BundleStore, writer: WriterOf) {
    for (hook, handler) in hook_handlers(files, bundles, writer) {
        bus.register(hook, PROVIDER, HookBus::DEFAULT_PRIORITY, handler);
    }
}
