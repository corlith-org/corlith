//! Entity hook handlers for `file` and `image` fields. The kernel registers them on its
//! hook bus ([`register`] or [`hook_handlers`]):
//!
//! | Hook | What it does |
//! |---|---|
//! | `entity.validate` | claims the referenced temporary files (those of `file`/`image` fields and those held inside structured values, such as a composition's image and file parts) for the save (not for a draft, `"draft": true`, which saves nothing; their garbage-collection grace period restarts, so collection cannot delete them before `entity.saved` records the references); every referenced file exists; a file not already referenced by this entity must be one the *writer* may use ([`Writer`]), so nobody can attach — and so publish — someone else's upload; type, size and dimensions are within the field's settings |
//! | `entity.saved` | records which fields reference which files ([`FileStore::sync_references`]): referenced files become permanent, files that lost their last reference temporary |
//! | `entity.pending_saved` | the same, for an entity with a pending version: the files of its row and of its pending version (`entity.saved` leaves such an entity to it) |
//! | `entity.deleted` | removes the entity's references the same way |

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use corlith_core::hooks::{HookHandler, handler_fn};
use corlith_core::{HookBus, MachineName, Result, Text, msg};
use corlith_entity::hooks::EntityHook;
use corlith_entity::{FieldTypeRegistry, HOOK_PENDING_SAVED, Subtype, SubtypeStore};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::field::{FileField, FileFieldSettings};
use crate::files::{FileRecord, FileStatus, FileStore};

/// The provider name the handlers register under.
pub const PROVIDER: &str = crate::PROVIDER;

/// Who writes the entity being validated, as far as files are concerned (tenth review A2).
/// A reference this entity did not already hold *in the same field* is new, and a new
/// reference is a use of the file: attaching a private file to a published item serves it to
/// every visitor. So a new reference must be authorised for the *writer*, not judged by who
/// owns the entity.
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

/// The items of a field value (one value or a list).
fn items(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(items) => items.iter().collect(),
        Value::Null => Vec::new(),
        other => vec![other],
    }
}

/// One file reference: the field it is in, the file, and whether it is shown as an image.
/// `nested` marks a file inside a structured value (a composition's image or file part),
/// checked with the default settings of its kind (`image` or `file`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileUse {
    field: MachineName,
    id: Uuid,
    image: bool,
    nested: bool,
}

/// Every file reference in `entity`'s file fields, and every file held inside a structured
/// value of another field type ([`corlith_entity::FieldType::embedded`]).
fn references(subtype: &Subtype, types: &FieldTypeRegistry, entity: &Value) -> Vec<FileUse> {
    let mut found = Vec::new();
    for field in &subtype.fields {
        let value = &entity["fields"][field.name.as_str()];
        let image = match field.field_type.as_str() {
            "file" => false,
            "image" => true,
            other => {
                let Some(field_type) = types.get(other) else {
                    continue;
                };
                for item in items(value) {
                    for file in field_type.embedded(item, &field.settings).files {
                        found.push(FileUse {
                            field: field.name.clone(),
                            id: file.id,
                            image: file.image,
                            nested: true,
                        });
                    }
                }
                continue;
            }
        };
        for item in items(value) {
            if let Some(id) = FileField::file_id(item) {
                found.push(FileUse {
                    field: field.name.clone(),
                    id,
                    image,
                    nested: false,
                });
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

async fn subtype_of(subtypes: &SubtypeStore, entity: &Value) -> Result<Option<Subtype>> {
    let (Some(entity_type), Some(subtype)) =
        (machine(&entity["entity_type"]), machine(&entity["subtype"]))
    else {
        return Ok(None);
    };
    subtypes.get(&entity_type, &subtype).await.map(Some)
}

/// The problems of one reference, given the file (if it exists).
fn check(
    file: Option<&FileRecord>,
    settings: &FileFieldSettings,
    image: bool,
    writer: Writer,
    owner: Option<Uuid>,
    already_referenced: bool,
) -> Vec<Text> {
    let Some(file) = file else {
        return vec![msg!("media-reference-missing").into()];
    };
    let mut problems = Vec::new();
    if !already_referenced && !may_newly_reference(writer, file, owner) {
        problems.push(msg!("media-reference-not-yours").into());
    }
    if !settings.allows(&file.mime, image) {
        problems.push(msg!("media-reference-type", mime = file.mime.as_str()).into());
    }
    if let Some(max) = settings.max_size.filter(|max| file.size > *max) {
        problems.push(msg!("media-reference-size", max = max).into());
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
            problems.push(msg!("media-reference-dimensions").into());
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
    subtypes: &SubtypeStore,
    writer: Writer,
    payload: &Value,
) -> Result<Value> {
    let Some(subtype) = subtype_of(subtypes, payload).await? else {
        return Ok(json!({}));
    };
    let types = subtypes.field_types();
    let wanted = references(&subtype, types, payload);
    if wanted.is_empty() {
        return Ok(json!({}));
    }
    // What the entity already references, by field: an existing reference keeps its file
    // usable in that same field only (thirteenth review D7: a file moved from a field the
    // writer cannot see — which no write of theirs changes — into one they can is a new use
    // of it, judged for them).
    let before: BTreeSet<(MachineName, Uuid)> = references(&subtype, types, &payload["original"])
        .into_iter()
        .map(|reference| (reference.field, reference.id))
        .collect();
    let ids: Vec<Uuid> = wanted.iter().map(|reference| reference.id).collect();
    // Claim first, then look: garbage collection cannot delete a claimed file before the
    // save records its reference, and a file it deleted just before is reported missing. A
    // draft (an unsaved edit, checked like a save) records nothing, so it claims nothing.
    if payload["draft"] != Value::Bool(true) {
        files.claim_for_save(&ids).await?;
    }
    let found: BTreeMap<Uuid, FileRecord> = files
        .find(&ids)
        .await?
        .into_iter()
        .map(|file| (file.id, file))
        .collect();
    let owner = uuid(&payload["owner_id"]);
    let mut errors: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for reference in &wanted {
        let settings = match subtype.field(reference.field.as_str()) {
            Some(field) if !reference.nested => {
                FileFieldSettings::parse(&field.settings).unwrap_or_default()
            }
            _ => FileFieldSettings::default(),
        };
        let file = found.get(&reference.id);
        // A permanent file this entity already used stays usable whoever owns it.
        let already = before.contains(&(reference.field.clone(), reference.id))
            && file.is_some_and(|f| f.status == FileStatus::Permanent);
        for problem in check(file, &settings, reference.image, writer, owner, already) {
            // The reply is JSON text: written in the language of the saving request.
            let problem = problem.current();
            let messages = errors
                .entry(format!("fields.{}", reference.field))
                .or_default();
            if !messages.contains(&problem) {
                messages.push(problem);
            }
        }
    }
    Ok(json!({ "errors": errors }))
}

/// Record the files the saved entity (`payload`) uses: those of its row and, when it has one, of
/// its pending version (`pending_version`, on [`HOOK_PENDING_SAVED`]): a file a version under
/// review names is in use from that save until the version is promoted, replaced or gone
/// (sixteenth review G3). A row save of an entity with a pending version is followed by that
/// notification, which records both, so `entity.saved` leaves it alone.
async fn saved(files: &FileStore, subtypes: &SubtypeStore, payload: &Value) -> Result<()> {
    let (Some(entity_type), Some(id)) = (machine(&payload["entity_type"]), uuid(&payload["id"]))
    else {
        return Ok(());
    };
    let pending = payload.get("pending_version");
    if pending.is_none() && !payload["pending"].is_null() {
        return Ok(());
    }
    let Some(subtype) = subtype_of(subtypes, payload).await? else {
        return Ok(());
    };
    let types = subtypes.field_types();
    let mut uses: Vec<(MachineName, Uuid)> = references(&subtype, types, payload)
        .into_iter()
        .map(|reference| (reference.field, reference.id))
        .collect();
    if let Some(pending) = pending {
        uses.extend(
            references(&subtype, types, pending)
                .into_iter()
                .map(|reference| (reference.field, reference.id)),
        );
    }
    files.sync_references(&entity_type, id, &uses).await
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
    subtypes: &SubtypeStore,
    writer: WriterOf,
) -> Vec<(&'static str, Arc<dyn HookHandler>)> {
    let (f1, b1) = (files.clone(), subtypes.clone());
    let validate = handler_fn(move |payload: Value| {
        let (files, subtypes) = (f1.clone(), b1.clone());
        // Asked in the saving task, where the writer is known.
        let writer = writer();
        async move { validate(&files, &subtypes, writer, &payload).await }
    });
    let (f2, b2) = (files.clone(), subtypes.clone());
    let saved = handler_fn(move |payload: Value| {
        let (files, subtypes) = (f2.clone(), b2.clone());
        async move {
            saved(&files, &subtypes, &payload).await?;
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
        (EntityHook::Saved.name(), Arc::clone(&saved)),
        (HOOK_PENDING_SAVED, saved),
        (EntityHook::Deleted.name(), deleted),
    ]
}

/// Register [`hook_handlers`] on `bus` for an embedding without principals
/// ([`Writer::EntityOwner`]). An application with accounts uses [`register_with`].
pub fn register(bus: &HookBus, files: &FileStore, subtypes: &SubtypeStore) {
    register_with(bus, files, subtypes, Arc::new(|| Writer::EntityOwner));
}

/// Register [`hook_handlers`] on `bus`, asking `writer` who writes each validated save.
pub fn register_with(bus: &HookBus, files: &FileStore, subtypes: &SubtypeStore, writer: WriterOf) {
    for (hook, handler) in hook_handlers(files, subtypes, writer) {
        bus.register(hook, PROVIDER, HookBus::DEFAULT_PRIORITY, handler);
    }
}
