//! Entity handlers for `file` and `image` fields and for what entities name.
//!
//! | Where | What it does |
//! |---|---|
//! | `entity.validate` ([`register`], [`hook_handlers`]) | claims the referenced temporary files (those of `file`/`image` fields and those held inside structured values, such as a composition's image and file parts) for the save (not for a draft, `"draft": true`, which saves nothing; their garbage-collection grace period restarts, so collection cannot delete them before the save records them); every referenced file exists (a file the entity already held in that field, or a revision being restored held, may be gone: an administrator purged it, and the value is left naming nothing); a file not already referenced by this entity must be one the *writer* may use ([`Writer`]), so nobody can attach — and so publish — someone else's upload; type, size and dimensions are within the field's settings |
//! | every entity write transaction ([`recorder`], a [`BeforeCommit`] of the entity storage) | records, **in the write's own transaction** (thirty-second review Y3: a failure to record fails the save), every file the entity names ([`FileStore::record_entity_in`]): the fields showing one (its row's and its pending version's), the files its values name by id or address ([`NamedBy`]: formatted text, links) — a name the write introduces is in use when its writer may attach the file and kept only otherwise, a name already recorded keeps its marker (thirty-third review Z1) — and everything the revision it wrote names (kept while that revision exists); named files become permanent, files that lost their last reference temporary. Before a delete: the entity's and its revisions' references go ([`FileStore::forget_entities_in`]) |
//!
//! Files a value names by id or address are claimed with the save (so collection cannot
//! delete them before they are recorded) but not checked: naming a file shows nothing that
//! the file's own address does not, and grants no access to it. A name introduced by someone who
//! may not attach the file keeps it from collection and never stops its owner deleting it, even
//! after someone who may attach it saves the item (thirty-second review Y1; thirty-third review
//! Z1).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::hooks::{HookHandler, handler_fn};
use corlith_core::{HookBus, Identifier, Result, Text, msg};
use corlith_db::Tx;
use corlith_entity::hooks::EntityHook;
use corlith_entity::{BeforeCommit, Deleting, FieldTypeRegistry, Subtype, SubtypeStore, Written};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::field::{FileField, FileFieldSettings};
use crate::files::{Decision, EntityFiles, FileRecord, FileStatus, FileStore};

/// The provider name the handlers register under.
pub const PROVIDER: &str = crate::PROVIDER;

/// The most candidate file ids one save's values may name for what they newly name to count as
/// in use (thirty-third review Z4). A save naming more is never refused for it: every
/// candidate is still recorded (a slice at a time), but what it newly names is kept only and
/// left undecided (`~undecided`, with the account that introduced it, decided by the next save
/// that can be read in full with that account's rights: thirty-fourth review AA8, thirty-fifth
/// review AB5), so such a value can neither fail its save nor pin files by volume, nor fix a
/// name as kept only for good, nor have a privileged writer decide someone else's name.
pub const MAX_PINNING_CANDIDATES: usize = 10_000;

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

/// What an account may do now, as a writer, asked by the [`Recorder`] when a save decides an
/// undecided name that account introduced (thirty-fifth review AB5): `None` when the account
/// does not exist any more, is blocked, or may not act at all. Read **through the save's own
/// transaction** (thirty-sixth review AC2): the recorder runs inside the save's write
/// transaction, and must never wait there for a second connection of the pool.
#[async_trait]
pub trait Rights: Send + Sync {
    async fn now_in(&self, tx: &mut Tx, account: Uuid) -> Result<Option<Writer>>;
}

/// The [`Rights`] a [`Recorder`] asks.
pub type RightsOf = Arc<dyn Rights>;

/// [`Rights`] for an embedding without principals: an introducer is the entity's owner
/// ([`Writer::EntityOwner`]).
struct OwnersRights;

#[async_trait]
impl Rights for OwnersRights {
    async fn now_in(&self, _: &mut Tx, _: Uuid) -> Result<Option<Writer>> {
        Ok(Some(Writer::EntityOwner))
    }
}

fn owners_rights() -> RightsOf {
    Arc::new(OwnersRights)
}

/// The files an entity's values (its `fields` object) name by id or address
/// ([`crate::named`]), asked by the `entity.validate` handler and the [`Recorder`].
pub type NamedBy = Arc<dyn Fn(&Value) -> Vec<Uuid> + Send + Sync>;

/// [`NamedBy`] without a reader of markup: ids in any spelling inside strings only (an
/// embedding without text formats).
pub fn named_without_markup() -> NamedBy {
    Arc::new(|fields: &Value| {
        crate::named::named_files(fields, &|_| Vec::new())
            .into_iter()
            .collect()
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

/// One file reference: the field it is in, the file, and whether it is shown as an image.
/// `nested` marks a file inside a structured value (a composition's image or file part),
/// checked with the default settings of its kind (`image` or `file`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileUse {
    field: Identifier,
    id: Uuid,
    image: bool,
    nested: bool,
}

/// Every file reference in the file fields of `fields` (an entity's values), and every file
/// held inside a structured value of another field type
/// ([`corlith_entity::FieldType::embedded`]).
fn references(subtype: &Subtype, types: &FieldTypeRegistry, fields: &Value) -> Vec<FileUse> {
    let mut found = Vec::new();
    for field in &subtype.fields {
        let value = &fields[field.name.as_str()];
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

fn machine(value: &Value) -> Option<Identifier> {
    value.as_str().and_then(|text| Identifier::new(text).ok())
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
    if !already_referenced && !may_newly_reference(writer, file.owner_id, owner) {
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

/// Whether `writer` may add a reference to a file owned by `file_owner` to an entity owned by
/// `owner`.
fn may_newly_reference(writer: Writer, file_owner: Option<Uuid>, owner: Option<Uuid>) -> bool {
    match writer {
        Writer::Site => true,
        Writer::Account {
            id,
            upload,
            administer,
        } => administer || (upload && id.is_some() && file_owner == id),
        Writer::Nobody => false,
        Writer::EntityOwner => file_owner.is_none() || file_owner == owner,
    }
}

async fn validate(
    files: &FileStore,
    subtypes: &SubtypeStore,
    writer: Writer,
    named: &NamedBy,
    payload: &Value,
) -> Result<Value> {
    let Some(subtype) = subtype_of(subtypes, payload).await? else {
        return Ok(json!({}));
    };
    let types = subtypes.field_types();
    let wanted = references(&subtype, types, &payload["fields"]);
    let draft = payload["draft"] == Value::Bool(true);
    // A restored revision's files may have been purged since: its values are restored naming
    // nothing (thirty-second review Y1).
    let reverting = payload["reverting"] == Value::Bool(true);
    if !draft {
        // Files named by id or address are claimed too: collection cannot delete one before
        // the save records it. They are not checked (see the module documentation).
        files.claim_for_save(&named(&payload["fields"])).await?;
    }
    if wanted.is_empty() {
        return Ok(json!({}));
    }
    // What the entity already references, by field: an existing reference keeps its file
    // usable in that same field only (thirteenth review D7: a file moved from a field the
    // writer cannot see — which no write of theirs changes — into one they can is a new use
    // of it, judged for them).
    let before: BTreeSet<(Identifier, Uuid)> =
        references(&subtype, types, &payload["original"]["fields"])
            .into_iter()
            .map(|reference| (reference.field, reference.id))
            .collect();
    let ids: Vec<Uuid> = wanted.iter().map(|reference| reference.id).collect();
    // Claim first, then look: garbage collection cannot delete a claimed file before the
    // save records its reference, and a file it deleted just before is reported missing. A
    // draft (an unsaved edit, checked like a save) records nothing, so it claims nothing.
    if !draft {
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
        let held = before.contains(&(reference.field.clone(), reference.id));
        // A file this entity held in this field, or a restored revision held, that is gone was
        // purged: the value names nothing, and saving it again is no new use.
        if file.is_none() && (held || reverting) {
            continue;
        }
        // A permanent file this entity already used stays usable whoever owns it.
        let already = held && file.is_some_and(|f| f.status == FileStatus::Permanent);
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

/// Records what every entity write names, in the write's own transaction (see the module
/// documentation). Attach it to the entity storage
/// ([`DbEntityStorage::recorded`](corlith_entity::DbEntityStorage::recorded)) of every service
/// that writes entities: [`recorder`].
#[derive(Clone)]
pub struct Recorder {
    files: FileStore,
    types: Arc<FieldTypeRegistry>,
    writer: WriterOf,
    named: NamedBy,
    rights: RightsOf,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder").finish_non_exhaustive()
    }
}

impl Recorder {
    /// Record one write: the entity's row (and its pending version) as `tx` sees it, and the
    /// revision it wrote.
    async fn record(&self, tx: &mut Tx, written: &Written, writer: Writer) -> Result<()> {
        let Some(entity) = corlith_entity::entity_in(tx, written.entity_id).await? else {
            return Ok(());
        };
        let Some(subtype) =
            corlith_entity::subtype_in(tx, &entity.entity_type, &entity.subtype).await?
        else {
            return Ok(());
        };
        let types = &*self.types;
        let row = Value::Object(entity.fields.clone());
        let mut fields: Vec<(Identifier, Uuid)> = references(&subtype, types, &row)
            .into_iter()
            .map(|reference| (reference.field, reference.id))
            .collect();
        let mut named = (self.named)(&row);
        // A file a version under review names is in use from that save until the version is
        // promoted, replaced or gone (sixteenth review G3).
        if let Some(pending) = &entity.pending
            && let Some(revision) = corlith_entity::revision_in(tx, pending.revision_id).await?
        {
            let values = Value::Object(revision.fields);
            fields.extend(
                references(&subtype, types, &values)
                    .into_iter()
                    .map(|reference| (reference.field, reference.id)),
            );
            named.extend((self.named)(&values));
        }
        let revision = match corlith_entity::revision_in(tx, written.revision_id).await? {
            Some(revision) => Value::Object(revision.fields),
            None => Value::Object(Map::new()),
        };
        let in_revision: BTreeSet<Uuid> = references(&subtype, types, &revision)
            .into_iter()
            .map(|reference| reference.id)
            .chain((self.named)(&revision))
            .collect();
        let owner = entity.owner_id;
        // A value naming more candidates than any text plausibly does is recorded in full (so
        // nothing it names is collected) but pins nothing new (thirty-third review Z4).
        let pins = named.len() <= MAX_PINNING_CANDIDATES;
        if !pins {
            tracing::warn!(
                entity = %entity.id,
                candidates = named.len(),
                "an item's values name very many possible files: what they newly name is kept only"
            );
        }
        // An undecided name is decided with the rights of the account that introduced it, as
        // they are now (thirty-fifth review AB5), read in this transaction before anything is
        // decided (thirty-sixth review AC2: never on a second connection while this one is held).
        let mut introducers: BTreeMap<Uuid, Option<Writer>> = BTreeMap::new();
        if pins {
            for account in self
                .files
                .introducers_in(tx, entity.entity_type.as_str(), entity.id)
                .await?
            {
                introducers.insert(account, self.rights.now_in(tx, account).await?);
            }
        }
        let introducer = match writer {
            Writer::Account { id: Some(id), .. } => id,
            Writer::EntityOwner => owner.unwrap_or_else(Uuid::nil),
            _ => Uuid::nil(),
        };
        let may_attach = move |who: Option<Uuid>, file_owner: Option<Uuid>| match who {
            None => Some(may_newly_reference(writer, file_owner, owner)),
            Some(account) => introducers
                .get(&account)
                .copied()
                .flatten()
                .map(|rights| may_newly_reference(rights, file_owner, owner)),
        };
        self.files
            .record_entity_in(
                tx,
                entity.entity_type.as_str(),
                entity.id,
                &EntityFiles { fields, named },
                &Decision {
                    decides: pins,
                    introducer,
                    may_attach: &may_attach,
                },
                Some((written.revision_id, &in_revision)),
            )
            .await
    }
}

#[async_trait]
impl BeforeCommit for Recorder {
    async fn run(&self, tx: &mut Tx, written: &[Written]) -> Result<()> {
        // Asked in the saving task, where the writer is known.
        let writer = (self.writer)();
        for one in written {
            self.record(tx, one, writer).await?;
        }
        Ok(())
    }

    async fn deleting(&self, tx: &mut Tx, deleting: &[Deleting]) -> Result<()> {
        let entities: Vec<(&str, Uuid)> = deleting
            .iter()
            .map(|entity| (entity.entity_type.as_str(), entity.entity_id))
            .collect();
        let revisions: Vec<Uuid> = deleting
            .iter()
            .flat_map(|entity| entity.revisions.iter().copied())
            .collect();
        self.files
            .forget_entities_in(tx, &entities, &revisions)
            .await
    }
}

/// The [`Recorder`] of `files`, asking `writer` who writes each save, `named` what its values
/// name and `rights` what the introducer of an undecided name may do now.
#[must_use = "a recorder records nothing until an entity storage runs it"]
pub fn recorder(
    files: &FileStore,
    subtypes: &SubtypeStore,
    writer: WriterOf,
    named: NamedBy,
    rights: RightsOf,
) -> Arc<dyn BeforeCommit> {
    Arc::new(Recorder {
        files: files.clone(),
        types: Arc::clone(subtypes.field_types()),
        writer,
        named,
        rights,
    })
}

/// The `entity.validate` handler, by hook name. Register it under [`PROVIDER`] with the
/// default priority; what entities name is recorded by the [`recorder`].
pub fn hook_handlers(
    files: &FileStore,
    subtypes: &SubtypeStore,
    writer: WriterOf,
    named: NamedBy,
) -> Vec<(&'static str, Arc<dyn HookHandler>)> {
    let (files, subtypes) = (files.clone(), subtypes.clone());
    let validate = handler_fn(move |payload: Value| {
        let (files, subtypes, named) = (files.clone(), subtypes.clone(), Arc::clone(&named));
        // Asked in the saving task, where the writer is known.
        let writer = writer();
        async move { validate(&files, &subtypes, writer, &named, &payload).await }
    });
    vec![(EntityHook::Validate.name(), validate)]
}

/// Register [`hook_handlers`] on `bus` for an embedding without principals
/// ([`Writer::EntityOwner`]) or text formats ([`named_without_markup`]), and return its
/// [`recorder`], for the entity storage. An application with accounts uses
/// [`register_with`].
#[must_use = "attach the recorder to every entity storage, or saves record nothing they name"]
pub fn register(
    bus: &HookBus,
    files: &FileStore,
    subtypes: &SubtypeStore,
) -> Arc<dyn BeforeCommit> {
    register_with(
        bus,
        files,
        subtypes,
        Arc::new(|| Writer::EntityOwner),
        named_without_markup(),
        owners_rights(),
    )
}

/// Register [`hook_handlers`] on `bus`, asking `writer` who writes each validated save,
/// `named` what its values name and `rights` what an account may do now, and return the
/// matching [`recorder`], for the entity storage of every service that writes entities.
#[must_use = "attach the recorder to every entity storage, or saves record nothing they name"]
pub fn register_with(
    bus: &HookBus,
    files: &FileStore,
    subtypes: &SubtypeStore,
    writer: WriterOf,
    named: NamedBy,
    rights: RightsOf,
) -> Arc<dyn BeforeCommit> {
    for (hook, handler) in hook_handlers(files, subtypes, Arc::clone(&writer), Arc::clone(&named)) {
        bus.register(hook, PROVIDER, HookBus::DEFAULT_PRIORITY, handler);
    }
    recorder(files, subtypes, writer, named, rights)
}
