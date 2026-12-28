//! The entity service: the save and delete pipelines, revisions, reference integrity and
//! queries. Hook names, payloads, failure handling and transaction placement are documented
//! in [`crate::hooks`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use corlith_core::boxed::Boxed;
use corlith_core::{Error, HookBus, Identifier, Message, Result, Text, ValidationErrors, msg};
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::entity::{Entity, EntityData, NewEntity, Pending, Revision, RevisionMeta, now};
use crate::field_type::{FieldTypeRegistry, ReferenceTarget};
use crate::grouping::{Group, GroupBy, Grouping};
use crate::hooks::{self, EntityHook};
use crate::query::{EntityQuery, MAX_RESTRICTION_SIZE, Page, Restriction};
use crate::references::{
    self, EntityKind, IndexedReference, MAX_REFERENCE_CASCADE, OnDelete, Referrer,
};
use crate::storage::{EntityStorage, EntityTransaction};
use crate::subtype::{Subtype, SubtypeStore};

/// `entity.before_save`; see [`crate::hooks`].
pub const HOOK_BEFORE_SAVE: &str = EntityHook::BeforeSave.name();
/// `entity.saved`; see [`crate::hooks`].
pub const HOOK_SAVED: &str = EntityHook::Saved.name();
/// `entity.deleted`; see [`crate::hooks`].
pub const HOOK_DELETED: &str = EntityHook::Deleted.name();
/// Notification, in process only (no plugin may subscribe: it is not an entity event plugins
/// are classified for): the item's pending version was saved, or its row was saved while it
/// has one. The payload is the row, with `pending_version` the pending version as an entity —
/// so what a pending version references counts as used by the item (file usage; sixteenth
/// review G3) without the pending values reaching any `saved` subscriber.
pub const HOOK_PENDING_SAVED: &str = "entity.pending_saved";
/// The event of `entity.<type>.pending_saved` and `entity.<type>.<subtype>.pending_saved`, which
/// plugins may have: a pending version of an item was saved. The payload is `{entity_type,
/// subtype, id}` and nothing of what waits. Not sent when the row of an item that has one is
/// saved: that is `saved`.
pub const PENDING_SAVED_EVENT: &str = "pending_saved";

/// Longest accepted title, in characters.
pub const MAX_TITLE_CHARS: usize = 255;
/// Revisions walked back to find what the row was when its pending version was saved (a
/// longer history fails closed: the promotion is a conflict).
pub const MAX_PENDING_WALK: usize = 1000;
/// The conflict of a promotion of entity `id` whose item changed since its pending version
/// was written.
pub fn pending_base_moved(id: Uuid) -> Message {
    msg!("entity-pending-base-moved", id = id.to_string())
}
const MAX_LANGUAGE_CHARS: usize = 12;
/// Entities per batch when rebuilding the reference index.
const SCAN_BATCH: u32 = 200;

/// How [`EntityService::revert_keeping`] restores a revision.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Restore {
    /// The entity's revision the restore is made against: another is a conflict (`None`: the
    /// one current when it is written).
    pub expected: Option<Uuid>,
    /// Keep the published state the entity has, rather than the revision's.
    pub keep_status: bool,
}

/// Creates, changes, deletes and finds entities.
///
/// Save pipeline (create, update, revert, and `set_null` reference removal):
///
/// 1. `before_save` filter (veto) → `normalize_field` filters → core normalisation and
///    validation (including that referenced entities exist) → `validate` (veto, additive).
///    No transaction is open and no lock is held while these run.
/// 2. One transaction: share-lock the subtype document and the referenced entities, re-check
///    both, write the row, the revision and the reference index (an update only if the
///    revision is still the one edited).
/// 3. After commit: `inserted` or `updated`, `saved`, `revision_created`
///    (and `revision_reverted`), all isolated.
///
/// Delete pipeline: plan the reference policies ([`OnDelete`]), `before_delete` (veto) for
/// every entity to be removed, the `set_null` updates through steps 1 above, then one
/// transaction that locks the entities, re-checks the references and writes everything,
/// then the notifications. Access control is the caller's concern, except that list
/// queries pass through `restrict_query`.
#[derive(Debug, Clone)]
pub struct EntityService {
    storage: Arc<dyn EntityStorage>,
    hooks: Arc<HookBus>,
    subtypes: SubtypeStore,
    /// Whether this service writes entities of the closed types
    /// ([`corlith_core::CLOSED_ENTITY_TYPES`]): only the service their owning module builds
    /// ([`owning_closed_types`](Self::owning_closed_types)) does.
    owns_closed: bool,
}

/// A save that passed the filters and validation.
struct Prepared {
    entity: Entity,
    /// References to re-check inside the transaction.
    references: Vec<Reference>,
    index: Vec<IndexedReference>,
}

/// What one delete removes and changes.
struct DeletePlan {
    /// The entity asked for first, then cascaded ones in discovery order.
    deletes: Vec<Entity>,
    /// Referrers that lose references, with the fields to clear.
    detach: Vec<(Entity, BTreeSet<Identifier>)>,
    /// The entities that hold one of those deleted inside a structured value: not changed.
    embeds: BTreeSet<Uuid>,
}

/// What a deletion does ([`EntityService::deletion_effects`]).
#[derive(Debug, Clone)]
pub struct DeletionEffects {
    /// What it removes: the entity first, then its translations and what `cascade` references
    /// remove with it.
    pub removes: Vec<Entity>,
    /// What it rewrites: the entities a `set_null` reference is taken out of, each saved as a new
    /// revision, as they are stored now.
    pub rewrites: Vec<Entity>,
    /// The entities that stay and hold one of the removed inside a structured value (a
    /// composition's embedded item), which then shows nothing in its place: they are not changed.
    pub embeds: BTreeSet<Uuid>,
}

/// The versions of an entity a deletion that removes it is held to: both of them, for a version
/// in review stays as it is when the current one is rewritten (forty-ninth review AP7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldVersions {
    /// Its current revision.
    pub current: Uuid,
    /// Its latest version's revision: the same without a version in review.
    pub latest: Uuid,
}

impl HeldVersions {
    /// The versions `entity` has as it was read.
    pub fn of(entity: &Entity) -> Self {
        Self {
            current: entity.revision_id,
            latest: entity.latest_revision_id(),
        }
    }
}

/// The set a deletion is held to ([`EntityService::delete_exactly`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeletionHold {
    /// Every entity it removes, the one asked for among them, at the versions listed.
    pub removes: BTreeMap<Uuid, HeldVersions>,
    /// Every entity it may rewrite: its current revision. (Fewer may be rewritten: a reference
    /// already gone needs no rewriting.)
    pub rewrites: BTreeMap<Uuid, Uuid>,
    /// Exactly the entities that are left holding a removed one inside a structured value, when
    /// whoever planned the deletion told of them; `None` does not look at those.
    pub embeds: Option<BTreeSet<Uuid>>,
}

impl DeletionHold {
    /// The hold of exactly what `effects` lists.
    pub fn of(effects: &DeletionEffects) -> Self {
        Self {
            removes: effects
                .removes
                .iter()
                .map(|entity| (entity.id, HeldVersions::of(entity)))
                .collect(),
            rewrites: effects
                .rewrites
                .iter()
                .map(|entity| (entity.id, entity.revision_id))
                .collect(),
            embeds: Some(effects.embeds.clone()),
        }
    }
}

/// What a deletion is held to, compared under its locks.
#[derive(Debug, Clone, Copy)]
enum Held<'a> {
    Nothing,
    /// The entity's latest version.
    Root(Uuid),
    Set(&'a DeletionHold),
}

impl EntityService {
    /// The service over SQL storage on `db` that records nothing before its commits: tests only
    /// (`testing` feature; thirty-third review Z11). An application builds its storage with
    /// [`DbEntityStorage::recorded`](crate::storage::DbEntityStorage::recorded) and uses
    /// [`with_storage`](Self::with_storage). Also attaches `hooks` to `subtypes` for subtype and
    /// field events.
    #[cfg(any(test, feature = "testing"))]
    pub fn new(db: impl Into<corlith_db::Db>, hooks: Arc<HookBus>, subtypes: SubtypeStore) -> Self {
        Self::with_storage(
            Arc::new(crate::storage::DbEntityStorage::new(db)),
            hooks,
            subtypes,
        )
    }

    /// The service over any [`EntityStorage`] backend.
    pub fn with_storage(
        storage: Arc<dyn EntityStorage>,
        hooks: Arc<HookBus>,
        subtypes: SubtypeStore,
    ) -> Self {
        subtypes.attach_hooks(Arc::clone(&hooks));
        Self {
            storage,
            hooks,
            subtypes,
            owns_closed: false,
        }
    }

    /// The same service, writing the closed entity types too: for the module that owns one
    /// (the kernel's account cards), never for a generic path. **Every other service refuses
    /// to create, change or delete an entity of a closed type** (nineteenth review K3), so a
    /// generic path that forgets to ask [`corlith_core::is_closed_entity_type`] fails closed.
    #[must_use]
    pub fn owning_closed_types(mut self) -> Self {
        self.owns_closed = true;
        self
    }

    /// Refuse a write of an entity of a closed type unless this service owns them.
    fn refuse_closed(&self, entity_type: &Identifier) -> Result<()> {
        if !self.owns_closed && corlith_core::is_closed_entity_type(entity_type.as_str()) {
            return Err(Error::access_denied(
                corlith_core::Text::from(msg!(
                    "entity-closed-type",
                    entity_type = entity_type.as_str()
                ))
                .current(),
            ));
        }
        Ok(())
    }

    pub fn subtypes(&self) -> &SubtypeStore {
        &self.subtypes
    }

    pub fn hooks(&self) -> &Arc<HookBus> {
        &self.hooks
    }

    pub fn storage(&self) -> &Arc<dyn EntityStorage> {
        &self.storage
    }

    /// Create an entity and its first revision.
    pub async fn create(&self, new: NewEntity, meta: RevisionMeta) -> Result<Entity> {
        hooks::nested(self.create_inner(new, meta)).await
    }

    async fn create_inner(&self, new: NewEntity, meta: RevisionMeta) -> Result<Entity> {
        self.subtypes
            .entity_types()
            .require("entity_type", new.entity_type.as_str())?;
        let subtype = self.subtype_for(&new.entity_type, &new.subtype).await?;
        let at = now();
        let mut entity = Entity {
            id: new.id.unwrap_or_else(Uuid::now_v7),
            entity_type: new.entity_type,
            subtype: new.subtype,
            title: String::new(),
            status: false,
            owner_id: None,
            language: String::new(),
            fields: serde_json::Map::new(),
            revision_id: new_revision_id(),
            created_at: new.created_at.unwrap_or(at),
            updated_at: at,
            translation_of: new.translation_of,
            stage: new.stage,
            pending: None,
        };
        entity.apply(new.data);
        let prepared = self.prepare(entity, None, &subtype).await?;

        let notifying = self
            .write(|| async {
                let mut tx = self.storage.begin().await?;
                // A new translation locks its original: a deletion of the original either sees
                // the translation or is over before it, and the translation is then refused,
                // never left without its original (forty-seventh review AN4). Locked with what
                // the translation references, in one statement (forty-ninth review AP6).
                let original = prepared.entity.translation_of;
                let locked = self
                    .recheck_with(tx.as_mut(), &prepared, &subtype, original, None)
                    .await?;
                if original.is_some_and(|original| !locked.contains_key(&original)) {
                    return Err(Error::invalid(
                        "translation_of",
                        msg!("entity-translation-original-missing"),
                    ));
                }
                tx.insert(&prepared.entity, &meta, &prepared.index).await?;
                self.commit(tx, "save", prepared.entity.id).await
            })
            .await?;
        self.after_save(&prepared.entity, None, &meta, None).await;
        notifying.done();
        Ok(prepared.entity)
    }

    /// Replace an entity's data, recording a new revision.
    ///
    /// `expected_revision` is the revision the caller edited; if the entity has moved on
    /// since, nothing is written and [`Error::Conflict`] is returned.
    ///
    /// `data` replaces everything editable, so build it from [`get_raw`](Self::get_raw)
    /// (the stored entity), not from [`get`](Self::get), whose title and fields may have
    /// been altered for display by `load` handlers — or use [`edit`](Self::edit).
    pub async fn update(
        &self,
        id: Uuid,
        expected_revision: Uuid,
        data: EntityData,
        meta: RevisionMeta,
    ) -> Result<Entity> {
        hooks::nested(self.update_inner(id, expected_revision, data, meta, None, None)).await
    }

    /// [`update`](Self::update), with the new current revision in `stage` (see [`Entity`]'s
    /// "Stages"); a pending revision is left as it is.
    pub async fn update_in_stage(
        &self,
        id: Uuid,
        expected_revision: Uuid,
        data: EntityData,
        stage: Option<String>,
        meta: RevisionMeta,
    ) -> Result<Entity> {
        hooks::nested(self.update_inner(id, expected_revision, data, meta, None, Some(stage))).await
    }

    /// The entity `current` as revision `revision` of it holds it: its values, stage and
    /// revision id over the row's identity, owner and language.
    pub fn as_of(current: &Entity, revision: &Revision) -> Entity {
        let mut entity = current.clone();
        entity.title = revision.title.clone();
        entity.status = revision.status;
        entity.fields = revision.fields.clone();
        entity.stage = revision.stage.clone();
        entity.revision_id = revision.id;
        entity.updated_at = revision.created_at;
        entity.pending = None;
        entity
    }

    /// The pending revision of `entity` (as stored), if it has one.
    pub async fn pending_revision(&self, entity: &Entity) -> Result<Option<Revision>> {
        match &entity.pending {
            None => Ok(None),
            Some(pending) => self.get_revision(pending.revision_id).await.map(Some),
        }
    }

    /// The latest version of `entity` (as stored): its pending revision as an entity
    /// ([`as_of`](Self::as_of)) when it has one, else the entity itself.
    pub async fn latest(&self, entity: &Entity) -> Result<Entity> {
        Ok(match self.pending_revision(entity).await? {
            Some(revision) => Self::as_of(entity, &revision),
            None => entity.clone(),
        })
    }

    /// Save `data` in `stage` as entity `id`'s **pending** revision (see [`Entity`]'s
    /// "Stages"): the full save pipeline (filters, validation, the `validate` hook, with the
    /// latest version as `original`, so values it holds count as stored) runs on the new
    /// version, but only a revision is written and the row merely records it as pending — what
    /// the row shows does not change, and no save notification is sent, only
    /// [`PENDING_SAVED_EVENT`]. `expected_latest` is
    /// the latest revision the caller edited (the pending one, or the current one when there
    /// is none); if the entity moved on, nothing is written ([`Error::Conflict`]). Returns the
    /// new pending version as an entity.
    pub async fn save_pending(
        &self,
        id: Uuid,
        expected_latest: Uuid,
        data: EntityData,
        stage: String,
        meta: RevisionMeta,
    ) -> Result<Entity> {
        hooks::nested(async move {
            let current = self.load_raw(id).await?;
            if current.latest_revision_id() != expected_latest {
                return Err(stale(id));
            }
            let subtype = match self
                .subtype_for(&current.entity_type, &current.subtype)
                .await
            {
                Err(Error::Validation(_)) => return Err(stale(id)),
                other => other?,
            };
            let base = self.latest(&current).await?;
            let mut entity = base.clone();
            entity.apply(data);
            entity.stage = Some(stage);
            entity.revision_id = new_revision_id();
            entity.updated_at = now();
            let prepared = self.prepare(entity, Some(&base), &subtype).await?;
            let expected_pending = current.pending.as_ref().map(|pending| pending.revision_id);
            let notifying = self
                .write(|| async {
                    let mut tx = self.storage.begin().await?;
                    self.recheck(tx.as_mut(), &prepared, &subtype)
                        .await
                        .map_err(|error| match error {
                            Error::Validation(errors) if !errors.get("subtype").is_empty() => {
                                stale(id)
                            }
                            other => other,
                        })?;
                    if !tx
                        .insert_pending(
                            &prepared.entity,
                            current.revision_id,
                            expected_pending,
                            &meta,
                            &prepared.index,
                        )
                        .await?
                    {
                        return Err(stale(id));
                    }
                    self.commit(tx, "save", id).await
                })
                .await?;
            let mut row = current;
            row.pending = Some(Pending {
                revision_id: prepared.entity.revision_id,
                stage: prepared.entity.stage.clone().unwrap_or_default(),
            });
            self.notify_pending(&row, &prepared.entity).await;
            let (entity_type, subtype) = (&row.entity_type, &row.subtype);
            let names = [
                format!("entity.{entity_type}.{PENDING_SAVED_EVENT}"),
                format!("entity.{entity_type}.{subtype}.{PENDING_SAVED_EVENT}"),
            ];
            let told = json!({ "entity_type": entity_type, "subtype": subtype, "id": row.id });
            hooks::notify(&self.hooks, &names, &told).await;
            notifying.done();
            Ok(prepared.entity)
        })
        .await
    }

    /// Run one write transaction — `transaction` begins it on the storage, does only database
    /// work in it and commits it — again when it loses a lock conflict (a deadlock, a
    /// serialization failure), a bounded number of times (thirty-third review Z5). The save's
    /// checks and hooks ran before it; nothing outside the transaction is repeated.
    async fn write<T, F, Fut>(&self, transaction: F) -> Result<T>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        corlith_db::retry_transient(self.storage.retries_transient(), transaction).await
    }

    /// [`HOOK_PENDING_SAVED`] for `row` and its pending version `pending`.
    async fn notify_pending(&self, row: &Entity, pending: &Entity) {
        let payload = with_keys(to_json(row), [("pending_version", to_json(pending))]);
        hooks::notify(&self.hooks, &[HOOK_PENDING_SAVED.to_owned()], &payload).await;
    }

    /// Make entity `id`'s pending revision (`expected_pending`) current, with `data` in
    /// `stage`: an ordinary save of the row (the full pipeline and every save notification),
    /// judged against the pending version as `original` (its values were checked when they
    /// were saved, for whoever supplied them), that also clears the pending revision — only if
    /// neither the row nor the pending revision moved on ([`Error::Conflict`] otherwise).
    pub async fn promote(
        &self,
        id: Uuid,
        expected_pending: Uuid,
        data: EntityData,
        stage: Option<String>,
        meta: RevisionMeta,
    ) -> Result<Entity> {
        hooks::nested(async move {
            let current = self.load_raw(id).await?;
            if current.pending.as_ref().map(|pending| pending.revision_id) != Some(expected_pending)
            {
                return Err(stale(id));
            }
            // The pending version replaces the row's content: only if that content is still
            // what it was written over (sixteenth review G5). A change made to the row since
            // (a plugin's write, a delete's removal of references) is a conflict for whoever
            // promotes, never silently undone.
            if !self
                .pending_base_holds(&current, expected_pending, &data)
                .await?
            {
                return Err(Error::conflict(
                    Text::from(pending_base_moved(id)).current(),
                ));
            }
            let subtype = match self
                .subtype_for(&current.entity_type, &current.subtype)
                .await
            {
                Err(Error::Validation(_)) => return Err(stale(id)),
                other => other?,
            };
            let base = self.latest(&current).await?;
            let mut entity = current.clone();
            entity.apply(data);
            entity.stage = stage;
            entity.pending = None;
            entity.revision_id = new_revision_id();
            entity.updated_at = now();
            let prepared = self.prepare(entity, Some(&base), &subtype).await?;
            let notifying = self
                .write(|| async {
                    let mut tx = self.storage.begin().await?;
                    self.recheck(tx.as_mut(), &prepared, &subtype)
                        .await
                        .map_err(|error| match error {
                            Error::Validation(errors) if !errors.get("subtype").is_empty() => {
                                stale(id)
                            }
                            other => other,
                        })?;
                    if !tx
                        .promote(
                            &prepared.entity,
                            current.revision_id,
                            expected_pending,
                            &meta,
                            &prepared.index,
                        )
                        .await?
                    {
                        return Err(stale(id));
                    }
                    self.commit(tx, "save", id).await
                })
                .await?;
            self.after_save(&prepared.entity, Some(&current), &meta, None)
                .await;
            notifying.done();
            Ok(prepared.entity)
        })
        .await
    }

    /// Whether promoting `data` (the pending version `pending` of `current`) keeps every change
    /// made to the row since that version was last saved: the row's revision current at that
    /// time is the base, and a title or field the row changed since must be what `data` holds
    /// (a move that changed only the stage or the published state changes neither). Saving the
    /// pending version again bases it on the row as it is then. Fails closed past
    /// [`MAX_PENDING_WALK`] revisions.
    async fn pending_base_holds(
        &self,
        current: &Entity,
        pending: Uuid,
        data: &EntityData,
    ) -> Result<bool> {
        let revisions = self.storage.revisions(current.id).await?;
        let by_id: BTreeMap<Uuid, &Revision> = revisions.iter().map(|r| (r.id, r)).collect();
        let Some(saved_at) = by_id.get(&pending).map(|revision| revision.created_at) else {
            return Ok(false);
        };
        let mut next = Some(current.revision_id);
        for _ in 0..=MAX_PENDING_WALK {
            let Some(base) = next.and_then(|id| by_id.get(&id)) else {
                return Ok(false);
            };
            if base.created_at > saved_at {
                next = base.parent_id;
                continue;
            }
            let kept = |before: Option<&Value>, now: Option<&Value>, promoted: Option<&Value>| {
                before == now || promoted == now
            };
            let keys: BTreeSet<&String> = base.fields.keys().chain(current.fields.keys()).collect();
            return Ok((base.title == current.title || data.title == current.title)
                && keys.into_iter().all(|key| {
                    kept(
                        base.fields.get(key),
                        current.fields.get(key),
                        data.fields.get(key),
                    )
                }));
        }
        Ok(false)
    }

    /// Change an entity starting from its stored data (never a `load`-filtered copy):
    /// `change` edits the stored [`EntityData`], and the result is saved like
    /// [`update`](Self::update), conditional on `expected_revision`.
    pub async fn edit(
        &self,
        id: Uuid,
        expected_revision: Uuid,
        meta: RevisionMeta,
        change: impl FnOnce(&mut EntityData) -> Result<()>,
    ) -> Result<Entity> {
        hooks::nested(async move {
            let current = self.load_raw(id).await?;
            if current.revision_id != expected_revision {
                return Err(stale(id));
            }
            let mut data = current.data();
            change(&mut data)?;
            self.update_inner(id, expected_revision, data, meta, None, None)
                .await
        })
        .await
    }

    /// Replace the data of several entities, all or nothing: each change is `(id, the revision
    /// the caller edited, the new data)`. Every save is prepared first (filters, validation)
    /// in order; then **one transaction** re-checks and writes them all (each only if its
    /// revision is still the one edited), so a failure anywhere — a validation error, a stale
    /// revision, a crash — writes nothing. Notifications follow the commit, in order. An id
    /// may appear once.
    pub async fn update_many(
        &self,
        changes: Vec<(Uuid, Uuid, EntityData)>,
        meta: RevisionMeta,
    ) -> Result<Vec<Entity>> {
        hooks::nested(async move {
            let mut seen = BTreeSet::new();
            let mut prepared = Vec::with_capacity(changes.len());
            for (id, expected_revision, data) in changes {
                if !seen.insert(id) {
                    return Err(Error::invalid("entities", msg!("entity-changed-twice")));
                }
                let current = self.load_raw(id).await?;
                if current.revision_id != expected_revision {
                    return Err(stale(id));
                }
                let subtype = match self
                    .subtype_for(&current.entity_type, &current.subtype)
                    .await
                {
                    Err(Error::Validation(_)) => return Err(stale(id)),
                    other => other?,
                };
                let mut entity = current.clone();
                entity.apply(data);
                entity.revision_id = new_revision_id();
                entity.updated_at = now();
                let ready = self.prepare(entity, Some(&current), &subtype).await?;
                prepared.push((current, ready, subtype));
            }
            let notifying = self
                .write(|| async {
                    let mut tx = self.storage.begin().await?;
                    for (current, ready, subtype) in &prepared {
                        self.recheck(tx.as_mut(), ready, subtype).await.map_err(
                            |error| match error {
                                Error::Validation(errors) if !errors.get("subtype").is_empty() => {
                                    stale(current.id)
                                }
                                other => other,
                            },
                        )?;
                        if !tx
                            .update(&ready.entity, current.revision_id, &meta, &ready.index)
                            .await?
                        {
                            return Err(stale(current.id));
                        }
                    }
                    // One guard for them all, naming the first.
                    let first = prepared.first().map(|(current, _, _)| current.id);
                    self.commit(tx, "save of several", first.unwrap_or_default())
                        .await
                })
                .await?;
            let mut saved = Vec::with_capacity(prepared.len());
            for (current, ready, _) in prepared {
                self.after_save(&ready.entity, Some(&current), &meta, None)
                    .await;
                saved.push(ready.entity);
            }
            notifying.done();
            Ok(saved)
        })
        .await
    }

    async fn update_inner(
        &self,
        id: Uuid,
        expected_revision: Uuid,
        data: EntityData,
        meta: RevisionMeta,
        reverted_from: Option<Revision>,
        stage: Option<Option<String>>,
    ) -> Result<Entity> {
        let current = self.load_raw(id).await?;
        if current.revision_id != expected_revision {
            return Err(stale(id));
        }
        // The stored entity's subtype is gone only if it was renamed (moving the entity) or
        // deleted after the entity was read: a concurrent change, reported as such — never
        // as a problem with the editor's input.
        let subtype = match self
            .subtype_for(&current.entity_type, &current.subtype)
            .await
        {
            Err(Error::Validation(_)) => return Err(stale(id)),
            other => other?,
        };
        let mut entity = current.clone();
        entity.apply(data);
        if let Some(stage) = stage {
            entity.stage = stage;
        }
        entity.revision_id = new_revision_id();
        entity.updated_at = now();
        let prepared = self.prepare(entity, Some(&current), &subtype).await?;

        let notifying = self
            .write(|| async {
                let mut tx = self.storage.begin().await?;
                // The subtype existed when the save was prepared: gone now means it was renamed or
                // deleted meanwhile, a concurrent change (as above).
                self.recheck(tx.as_mut(), &prepared, &subtype)
                    .await
                    .map_err(|error| match error {
                        Error::Validation(errors) if !errors.get("subtype").is_empty() => stale(id),
                        other => other,
                    })?;
                if !tx
                    .update(&prepared.entity, expected_revision, &meta, &prepared.index)
                    .await?
                {
                    // Someone saved (or deleted) between our read and this write.
                    return Err(stale(id));
                }
                self.commit(tx, "save", id).await
            })
            .await?;
        self.after_save(
            &prepared.entity,
            Some(&current),
            &meta,
            reverted_from.as_ref(),
        )
        .await;
        notifying.done();
        Ok(prepared.entity)
    }

    /// Delete an entity and its revisions, applying the [`OnDelete`] policy of every
    /// reference to it (and, for `cascade`, to the entities removed with it).
    ///
    /// `restrict` references refuse the delete with a conflict naming the referrer;
    /// `set_null` referrers are saved without the reference (a new revision each, through
    /// the full save pipeline; if that leaves one invalid the delete is refused);
    /// `cascade` referrers are deleted too, through the same pipeline. A reference held inside
    /// a structured value (a composition's embedded item) is left dangling: it never blocks
    /// the delete, and the value shows it as unavailable. Everything happens
    /// in one transaction, at most [`MAX_REFERENCE_CASCADE`] entities, cycles and
    /// self-references included.
    ///
    /// Same as [`delete_with_context`](Self::delete_with_context) with a `null` context.
    pub async fn delete(&self, id: Uuid) -> Result<()> {
        self.delete_with_context(id, Value::Null).await
    }

    /// [`delete`](Self::delete) on behalf of someone: `context` (for example the account and
    /// its roles) reaches the `before_delete` handlers of *every* entity the delete removes,
    /// cascaded ones included, beside `deleted_with` (the entity whose deletion cascades to
    /// this one). A cascade therefore cannot remove an entity its initiator's access hooks
    /// would refuse to delete: one veto refuses the whole delete.
    pub async fn delete_with_context(&self, id: Uuid, context: Value) -> Result<()> {
        hooks::nested(self.delete_inner(id, context, Held::Nothing))
            .await
            .map(drop)
    }

    /// [`delete_with_context`](Self::delete_with_context) held to revision `expected` of the
    /// entity (its latest version's): compared inside the deletion's transaction, with the rows
    /// locked, so a save that lands after the caller read the entity is a conflict, never deleted
    /// unseen (forty-fourth review AK9).
    pub async fn delete_expecting(&self, id: Uuid, context: Value, expected: Uuid) -> Result<()> {
        hooks::nested(self.delete_inner(id, context, Held::Root(expected)))
            .await
            .map(drop)
    }

    /// [`delete_with_context`](Self::delete_with_context) held to the whole set its caller read
    /// ([`deletion_effects`](Self::deletion_effects)): it removes exactly the entities of
    /// `held.removes`, each at the versions named there, and rewrites none but those of
    /// `held.rewrites`, each at the revision named there — compared inside the deletion's
    /// transaction with the rows locked, any difference a conflict with nothing written
    /// (forty-seventh review AN4). Answers the new revision of each entity it rewrote.
    pub async fn delete_exactly(
        &self,
        id: Uuid,
        context: Value,
        held: &DeletionHold,
    ) -> Result<BTreeMap<Uuid, Uuid>> {
        hooks::nested(self.delete_inner(id, context, Held::Set(held))).await
    }

    /// The deletion behind them all: held to `held`, the new revision of each entity rewritten.
    async fn delete_inner(
        &self,
        id: Uuid,
        context: Value,
        held: Held<'_>,
    ) -> Result<BTreeMap<Uuid, Uuid>> {
        let root = self.load_raw(id).await?;
        let plan = self.plan_delete(root).await?;
        for entity in plan
            .deletes
            .iter()
            .chain(plan.detach.iter().map(|(entity, _)| entity))
        {
            self.refuse_closed(&entity.entity_type)?;
        }
        for entity in &plan.deletes {
            let names = EntityHook::BeforeDelete.scoped(&entity.entity_type, &entity.subtype);
            let deleted_with = if entity.id == id {
                Value::Null
            } else {
                json!(id)
            };
            let payload = with_keys(
                to_json(entity),
                [("context", context.clone()), ("deleted_with", deleted_with)],
            );
            hooks::filter_veto(&self.hooks, &names, payload).await?;
        }
        let deleting: BTreeSet<Uuid> = plan.deletes.iter().map(|entity| entity.id).collect();
        let mut detached = Vec::new();
        for (original, fields) in &plan.detach {
            let subtype = self
                .subtype_for(&original.entity_type, &original.subtype)
                .await?;
            let mut next = original.clone();
            for field in fields {
                references::detach(&mut next, field, &deleting);
            }
            next.revision_id = new_revision_id();
            next.updated_at = now();
            let prepared = match self
                .prepare_as(next, Some(original), &subtype, Check::Detach)
                .await
            {
                Err(Error::Validation(errors)) => {
                    return Err(Error::conflict(format!(
                        "deleting entity {id} would leave entity {} invalid: {errors}",
                        original.id
                    )));
                }
                other => other?,
            };
            detached.push((original, prepared, subtype));
        }

        let meta = RevisionMeta::new(None, format!("Removed references to deleted entity {id}"));
        let (locked, notifying) = self
            .write(|| self.delete_planned(id, held, &plan, &detached, &meta))
            .await
            .map_err(|error| {
                // Lost to other changes each time it was run: nothing was deleted, and the caller
                // may try again. On a transaction of the caller's the error stays what it is, for
                // whoever runs that transaction again (forty-ninth review AP6).
                if self.storage.retries_transient() && corlith_db::is_transient(&error) {
                    tracing::warn!(entity = %id, %error, "a deletion kept losing lock conflicts");
                    Error::conflict(format!(
                        "entity {id} was not deleted: what it would change is being changed by \
                         others; try again"
                    ))
                } else {
                    error
                }
            })?;

        for (original, prepared, _) in &detached {
            self.after_save(&prepared.entity, Some(original), &meta, None)
                .await;
        }
        let mut locked: BTreeMap<Uuid, Entity> = locked
            .into_iter()
            .map(|entity| (entity.id, entity))
            .collect();
        for planned in &plan.deletes {
            let entity = locked
                .remove(&planned.id)
                .unwrap_or_else(|| planned.clone());
            let names = EntityHook::Deleted.scoped(&entity.entity_type, &entity.subtype);
            hooks::notify(&self.hooks, &names, &to_json(&entity)).await;
        }
        notifying.done();
        Ok(detached
            .iter()
            .map(|(original, prepared, _)| (original.id, prepared.entity.revision_id))
            .collect())
    }

    /// The transaction of deletion `plan` of entity `id`, held to `held`, with `detached` the
    /// entities it rewrites (as stored, as saved, and their subtypes): the entities deleted, as
    /// they were locked, and the guard of the notifications. Only database work, so that it can
    /// be run again after losing a lock conflict: every comparison is made again under the new
    /// locks.
    async fn delete_planned(
        &self,
        id: Uuid,
        held: Held<'_>,
        plan: &DeletePlan,
        detached: &[(&Entity, Prepared, Subtype)],
        meta: &RevisionMeta,
    ) -> Result<(Vec<Entity>, hooks::Notifying)> {
        let ids: Vec<Uuid> = plan.deletes.iter().map(|entity| entity.id).collect();
        let deleting: BTreeSet<Uuid> = ids.iter().copied().collect();
        // The rows rewritten below are locked with those deleted, in one statement in id order:
        // locked later, one of them could be held by a save that waits for a row deleted here
        // (fiftieth review AQ12).
        let changed: Vec<Uuid> = plan
            .detach
            .iter()
            .map(|(entity, _)| entity.id)
            .chain(ids.iter().copied())
            .collect();
        let mut tx = self.storage.begin().await?;
        let mut locked = tx.lock_for_delete(&changed).await?;
        locked.retain(|entity| deleting.contains(&entity.id));
        let Some(root) = locked.iter().find(|entity| entity.id == id) else {
            return Err(missing(id));
        };
        match held {
            Held::Nothing => {}
            Held::Root(expected) => {
                if expected != root.latest_revision_id() {
                    return Err(stale(id));
                }
            }
            Held::Set(held) => {
                // A rewritten row is written below only over the revision compared here.
                let removes: BTreeMap<Uuid, HeldVersions> = locked
                    .iter()
                    .map(|entity| (entity.id, HeldVersions::of(entity)))
                    .collect();
                let listed = plan.detach.iter().all(|(original, _)| {
                    held.rewrites.get(&original.id) == Some(&original.revision_id)
                });
                if removes != held.removes || !listed {
                    return Err(Error::conflict(format!(
                        "what deleting entity {id} would remove or change is not what was \
                         listed: something changed meanwhile"
                    )));
                }
            }
        }
        let translated = tx.translations_of(&ids).await?;
        if locked.len() != ids.len() || translated.iter().any(|id| !deleting.contains(id)) {
            return Err(Error::conflict(format!(
                "entities affected by deleting {id} changed meanwhile; try again"
            )));
        }
        let allowed: BTreeSet<(Uuid, &Identifier)> = plan
            .detach
            .iter()
            .flat_map(|(entity, fields)| fields.iter().map(|field| (entity.id, field)))
            .collect();
        let mut subtypes = BTreeMap::new();
        let mut embeds = BTreeSet::new();
        for referrer in tx.references_to(&ids).await? {
            if deleting.contains(&referrer.source_id)
                || allowed.contains(&(referrer.source_id, &referrer.field))
            {
                continue;
            }
            if self.policy(&mut subtypes, &referrer).await?.is_some() {
                return Err(Error::conflict(format!(
                    "entity {} gained a reference from entity {} while being deleted; try \
                     again",
                    referrer.target_id, referrer.source_id
                )));
            }
            embeds.insert(referrer.source_id);
        }
        if let Held::Set(DeletionHold {
            embeds: Some(listed),
            ..
        }) = held
            && *listed != embeds
        {
            return Err(Error::conflict(format!(
                "what shows entity {id} inside its text is not what was listed: something \
                 changed meanwhile"
            )));
        }
        for (original, prepared, subtype) in detached {
            self.recheck_with(tx.as_mut(), prepared, subtype, None, None)
                .await?;
            if !tx
                .update(
                    &prepared.entity,
                    original.revision_id,
                    meta,
                    &prepared.index,
                )
                .await?
            {
                return Err(stale(original.id));
            }
        }
        tx.delete(&ids).await?;
        let notifying = self.commit(tx, "delete", id).await?;
        Ok((locked, notifying))
    }

    /// What deleting entity `id` would remove and change, nothing changed: as
    /// [`delete`](Self::delete) would find it now (refused past the cascade's bound, and for a
    /// reference that refuses the deletion).
    pub async fn deletion_effects(&self, id: Uuid) -> Result<DeletionEffects> {
        let root = self.load_raw(id).await?;
        let plan = self.plan_delete(root).await?;
        Ok(DeletionEffects {
            removes: plan.deletes,
            rewrites: plan.detach.into_iter().map(|(entity, _)| entity).collect(),
            embeds: plan.embeds,
        })
    }

    /// Follow `cascade` references to the full set of entities to delete, then decide what
    /// happens to every other referrer.
    async fn plan_delete(&self, root: Entity) -> Result<DeletePlan> {
        let root_id = root.id;
        let too_many = || {
            Error::conflict(format!(
                "deleting entity {root_id} would affect more than {MAX_REFERENCE_CASCADE} \
                 entities"
            ))
        };
        let mut subtypes = BTreeMap::new();
        let mut deleting = BTreeSet::from([root_id]);
        let mut frontier = vec![root_id];
        // An original goes with its translations: they are its language versions.
        let mut deletes = vec![root];
        let translations = self.translations_of_entities(&deletes).await?;
        for translation in translations {
            if deleting.insert(translation.id) {
                frontier.push(translation.id);
                deletes.push(translation);
            }
        }
        let mut edges = Vec::new();
        while !frontier.is_empty() {
            let found = self.storage.references_to(&frontier).await?;
            let mut cascade = Vec::new();
            for referrer in &found {
                if !deleting.contains(&referrer.source_id)
                    && !cascade.contains(&referrer.source_id)
                    && !referrer.pending
                    && self.policy(&mut subtypes, referrer).await? == Some(OnDelete::Cascade)
                {
                    cascade.push(referrer.source_id);
                }
            }
            edges.extend(found);
            if deleting.len() + cascade.len() > MAX_REFERENCE_CASCADE {
                return Err(too_many());
            }
            let mut loaded: BTreeMap<Uuid, Entity> = self
                .storage
                .load_many(&cascade)
                .await?
                .into_iter()
                .map(|entity| (entity.id, entity))
                .collect();
            frontier = Vec::new();
            let mut added = Vec::new();
            for id in cascade {
                if let Some(entity) = loaded.remove(&id) {
                    deleting.insert(id);
                    added.push(entity.clone());
                    deletes.push(entity);
                    frontier.push(id);
                }
            }
            for translation in self.translations_of_entities(&added).await? {
                if deleting.insert(translation.id) {
                    frontier.push(translation.id);
                    deletes.push(translation);
                }
            }
            if deleting.len() > MAX_REFERENCE_CASCADE {
                return Err(too_many());
            }
        }

        let mut detach: BTreeMap<Uuid, BTreeSet<Identifier>> = BTreeMap::new();
        let mut embeds = BTreeSet::new();
        for referrer in edges {
            if deleting.contains(&referrer.source_id) {
                continue;
            }
            match self.policy(&mut subtypes, &referrer).await? {
                // Held inside a structured value: left dangling (twelfth review C7), and told.
                None => {
                    embeds.insert(referrer.source_id);
                }
                // A pending version is not changed by someone else's delete, and a version
                // under review never deletes its item: what it references stays until the
                // version is published or changed (sixteenth review G15).
                Some(_) if referrer.pending => {
                    return Err(Error::conflict(
                        Text::from(msg!(
                            "entity-referenced-by-pending",
                            target = referrer.target_id.to_string(),
                            source = referrer.source_id.to_string(),
                            field = referrer.field.as_str()
                        ))
                        .current(),
                    ));
                }
                Some(OnDelete::Restrict) => {
                    return Err(Error::conflict(format!(
                        "entity {} is referenced by entity {} (field `{}`); remove the \
                         reference first",
                        referrer.target_id, referrer.source_id, referrer.field
                    )));
                }
                Some(OnDelete::SetNull | OnDelete::Cascade) => {
                    detach
                        .entry(referrer.source_id)
                        .or_default()
                        .insert(referrer.field);
                }
            }
        }
        if deleting.len() + detach.len() > MAX_REFERENCE_CASCADE {
            return Err(too_many());
        }
        let ids: Vec<Uuid> = detach.keys().copied().collect();
        let mut originals: BTreeMap<Uuid, Entity> = self
            .storage
            .load_many(&ids)
            .await?
            .into_iter()
            .map(|entity| (entity.id, entity))
            .collect();
        let detach = detach
            .into_iter()
            .filter_map(|(id, fields)| originals.remove(&id).map(|entity| (entity, fields)))
            .collect();
        Ok(DeletePlan {
            deletes,
            detach,
            embeds,
        })
    }

    /// The stored translations of those of `entities` that are originals.
    async fn translations_of_entities(&self, entities: &[Entity]) -> Result<Vec<Entity>> {
        let mut by_type: BTreeMap<Identifier, Vec<Uuid>> = BTreeMap::new();
        for entity in entities.iter().filter(|entity| !entity.is_translation()) {
            by_type
                .entry(entity.entity_type.clone())
                .or_default()
                .push(entity.id);
        }
        let mut found = Vec::new();
        for (entity_type, ids) in by_type {
            for chunk in ids.chunks(crate::query::MAX_LIMIT as usize) {
                let mut offset = 0_u64;
                loop {
                    let page = self
                        .storage
                        .query(
                            &EntityQuery::new(entity_type.clone())
                                .translations_of(chunk.iter().copied())
                                .limit(crate::query::MAX_LIMIT)
                                .offset(offset),
                        )
                        .await?;
                    let read = page.items.len() as u64;
                    found.extend(page.items);
                    offset += read;
                    if read == 0 || offset >= page.total {
                        break;
                    }
                }
            }
        }
        Ok(found)
    }

    /// The language rules of a translation (a row whose `translation_of` names an original)
    /// and of an original whose language changes: a translation translates an existing
    /// original of the same type and subtype (never another translation), into a language that
    /// is not the original's and that the item has no other translation in, and keeps its
    /// language; an original cannot take the language of one of its translations. Errors are
    /// keyed `translation_of` and `language`.
    async fn language_errors(
        &self,
        entity: &Entity,
        stored: Option<&Entity>,
        errors: &mut ValidationErrors,
    ) -> Result<()> {
        let siblings = |original: Uuid| {
            EntityQuery::new(entity.entity_type.clone())
                .translations_of([original])
                .limit(crate::query::MAX_LIMIT)
        };
        match entity.translation_of {
            Some(original_id) => {
                if stored.is_some_and(|stored| stored.translation_of != entity.translation_of) {
                    errors.add("translation_of", msg!("entity-translation-original-fixed"));
                    return Ok(());
                }
                let original = self.storage.load(original_id).await?;
                let Some(original) = original.filter(|original| {
                    original.entity_type == entity.entity_type
                        && original.subtype == entity.subtype
                        && !original.is_translation()
                        && original.id != entity.id
                }) else {
                    errors.add(
                        "translation_of",
                        msg!("entity-translation-original-missing"),
                    );
                    return Ok(());
                };
                if let Some(stored) = stored
                    && stored.language != entity.language
                {
                    errors.add("language", msg!("entity-translation-language-fixed"));
                    return Ok(());
                }
                if original.language == entity.language {
                    errors.add("language", msg!("entity-translation-language-of-original"));
                    return Ok(());
                }
                let taken = self
                    .storage
                    .query(&siblings(original_id).languages([entity.language.clone()]))
                    .await?;
                if taken.items.iter().any(|other| other.id != entity.id) {
                    errors.add("language", msg!("entity-translation-language-taken"));
                }
            }
            None => {
                if let Some(stored) = stored
                    && stored.language != entity.language
                {
                    let taken = self
                        .storage
                        .query(&siblings(entity.id).languages([entity.language.clone()]))
                        .await?;
                    if taken.total > 0 {
                        errors.add("language", msg!("entity-translation-language-in-use"));
                    }
                }
            }
        }
        Ok(())
    }

    /// The delete policy of the field a referrer points through (`Restrict` when the subtype
    /// or field is gone). `None` for a reference held inside a structured value (a
    /// composition's embedded item: [`crate::FieldType::embedded`]): such a reference never
    /// blocks a delete and is not changed by one; it is left pointing at nothing, and the
    /// value shows it as unavailable (twelfth review C7: otherwise anyone who may embed an
    /// item could pin it against deletion by its owner).
    async fn policy(
        &self,
        subtypes: &mut BTreeMap<(Identifier, Identifier), Option<Subtype>>,
        referrer: &Referrer,
    ) -> Result<Option<OnDelete>> {
        let key = (referrer.entity_type.clone(), referrer.subtype.clone());
        if !subtypes.contains_key(&key) {
            let subtype = match self.subtypes.get(&key.0, &key.1).await {
                Ok(subtype) => Some(subtype),
                Err(Error::NotFound(_)) => None,
                Err(error) => return Err(error),
            };
            subtypes.insert(key.clone(), subtype);
        }
        let Some(field) = subtypes
            .get(&key)
            .and_then(Option::as_ref)
            .and_then(|subtype| subtype.field(referrer.field.as_str()))
        else {
            return Ok(Some(OnDelete::Restrict));
        };
        let embedded = self
            .subtypes
            .field_types()
            .get(field.field_type.as_str())
            .is_some_and(|field_type| field_type.reference_target(&field.settings).is_none());
        Ok((!embedded).then(|| OnDelete::from_settings(&field.settings)))
    }

    /// Every index entry pointing at entity `id`: who references it, through which field.
    pub async fn references_to(&self, id: Uuid) -> Result<Vec<Referrer>> {
        self.storage.references_to(&[id]).await
    }

    /// Recompute the reference index from the stored entities (after an upgrade that adds
    /// the index, or after editing rows by hand). Returns the number of index rows written.
    pub async fn rebuild_reference_index(&self) -> Result<u64> {
        let mut after = Uuid::nil();
        let mut written = 0_u64;
        let mut subtypes: BTreeMap<(Identifier, Identifier), Option<Subtype>> = BTreeMap::new();
        loop {
            let batch = self.storage.scan(after, SCAN_BATCH).await?;
            let Some(last) = batch.last() else {
                break;
            };
            after = last.id;
            let mut tx = self.storage.begin().await?;
            for entity in &batch {
                let key = (entity.entity_type.clone(), entity.subtype.clone());
                if !subtypes.contains_key(&key) {
                    let subtype = match self.subtypes.get(&key.0, &key.1).await {
                        Ok(subtype) => Some(subtype),
                        Err(Error::NotFound(_)) => None,
                        Err(error) => return Err(error),
                    };
                    subtypes.insert(key.clone(), subtype);
                }
                let rows = subtypes
                    .get(&key)
                    .and_then(Option::as_ref)
                    .map(|subtype| {
                        references::index_rows(entity, subtype, self.subtypes.field_types())
                    })
                    .unwrap_or_default();
                written += u64::try_from(rows.len()).unwrap_or(u64::MAX);
                tx.replace_references(entity.id, &rows).await?;
            }
            tx.commit().await?;
        }
        Ok(written)
    }

    /// One entity as stored, without the `load` filters. Use this (or
    /// [`get_many_raw`](Self::get_many_raw)) for access decisions and as the base of an
    /// update; use [`get`](Self::get) for display.
    pub async fn get_raw(&self, id: Uuid) -> Result<Entity> {
        self.load_raw(id).await
    }

    /// The stored entities with these ids, in the order given, without the `load` filters;
    /// unknown ids are skipped.
    pub async fn get_many_raw(&self, ids: &[Uuid]) -> Result<Vec<Entity>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut found: BTreeMap<Uuid, Entity> = self
            .storage
            .load_many(ids)
            .await?
            .into_iter()
            .map(|entity| (entity.id, entity))
            .collect();
        Ok(ids.iter().filter_map(|id| found.remove(id)).collect())
    }

    /// One entity, after the `load` filters (which may change only its presentation: title,
    /// language and fields).
    ///
    /// Boxed ([`corlith_core::boxed`]).
    pub fn get(&self, id: Uuid) -> Boxed<'_, Result<Entity>> {
        Box::pin(self.get_now(id))
    }

    async fn get_now(&self, id: Uuid) -> Result<Entity> {
        let entity = self.load_raw(id).await?;
        self.loaded(vec![entity])
            .await?
            .pop()
            .ok_or_else(|| missing(id))
    }

    /// The entities with these ids, in the order given, after the `load` filters (one
    /// round per hook scope for the whole batch); unknown ids are skipped.
    pub async fn get_many(&self, ids: &[Uuid]) -> Result<Vec<Entity>> {
        let ordered = self.get_many_raw(ids).await?;
        self.loaded(ordered).await
    }

    /// Revisions of an entity, newest first.
    pub async fn revisions(&self, id: Uuid) -> Result<Vec<Revision>> {
        self.load_raw(id).await?;
        self.storage.revisions(id).await
    }

    pub async fn get_revision(&self, revision_id: Uuid) -> Result<Revision> {
        self.storage
            .revision(revision_id)
            .await?
            .ok_or_else(|| Error::not_found(format!("revision {revision_id}")))
    }

    /// Restore the title, status and fields of an earlier revision as a new revision.
    ///
    /// Runs the full save pipeline, so the old values must still be valid for the current
    /// subtype. An empty `meta.log` becomes "Reverted to revision <id>". Fires
    /// `revision_reverted` after the usual save events.
    pub async fn revert_to_revision(
        &self,
        id: Uuid,
        revision_id: Uuid,
        meta: RevisionMeta,
    ) -> Result<Entity> {
        self.revert_keeping(id, revision_id, meta, &BTreeSet::new(), Restore::default())
            .await
    }

    /// [`revert_to_revision`](Self::revert_to_revision), except that the fields named in
    /// `keep` keep their current values (or stay empty): what a principal reverts is held to
    /// the fields they may see (field access; twelfth review C3). `restore` may hold it to the
    /// revision its caller read (a conflict otherwise) and keep the published state the entity
    /// has when the restore is written (forty-third review AJ8: decided in the same save, not by a
    /// read before it).
    pub async fn revert_keeping(
        &self,
        id: Uuid,
        revision_id: Uuid,
        mut meta: RevisionMeta,
        keep: &BTreeSet<String>,
        restore: Restore,
    ) -> Result<Entity> {
        // Restoring is the save this operation makes, one level down (thirty-third review Z10).
        restoring(hooks::nested(async move {
            let revision = self.get_revision(revision_id).await?;
            if revision.entity_id != id {
                return Err(Error::not_found(format!(
                    "revision {revision_id} of entity {id}"
                )));
            }
            let current = self.load_raw(id).await?;
            if meta.log.is_empty() {
                meta.log = format!("Reverted to revision {revision_id}");
            }
            let mut fields = revision.fields.clone();
            for name in keep {
                match current.fields.get(name) {
                    Some(value) => {
                        fields.insert(name.clone(), value.clone());
                    }
                    None => {
                        fields.remove(name);
                    }
                }
            }
            let data = EntityData {
                title: revision.title.clone(),
                status: if restore.keep_status {
                    current.status
                } else {
                    revision.status
                },
                fields,
                ..current.data()
            };
            let expected = restore.expected.unwrap_or(current.revision_id);
            self.update_inner(id, expected, data, meta, Some(revision), None)
                .await
        }))
        .await
    }

    /// Run a query after `restrict_query` handlers have narrowed it; items pass through
    /// the `load` filters as one batch.
    ///
    /// Boxed ([`corlith_core::boxed`]).
    pub fn query<'a>(&'a self, query: &'a EntityQuery) -> Boxed<'a, Result<Page<Entity>>> {
        Box::pin(self.query_now(query))
    }

    async fn query_now(&self, query: &EntityQuery) -> Result<Page<Entity>> {
        let restricted = self.restrict(query).await?;
        let mut page = self.storage.query(&restricted).await?;
        page.items = self.loaded(std::mem::take(&mut page.items)).await?;
        Ok(page)
    }

    /// How many entities matching `query` refer to each of `targets` through one of `fields`
    /// (each a field of a subtype), under the same restrictions as [`query`](Self::query): one
    /// statement however many targets there are. The filters and order of `query` hold; its page
    /// does not.
    pub async fn count_referring(
        &self,
        query: &EntityQuery,
        fields: &[(Identifier, Identifier)],
        targets: &[Uuid],
    ) -> Result<BTreeMap<Uuid, u64>> {
        let restricted = self.restrict(query).await?;
        self.storage
            .count_referring(&restricted, fields, targets)
            .await
    }

    /// The groups the entities matching `query` fall into, with their figures, under the same
    /// restrictions as [`query`](Self::query) — those of the items a reference groups by
    /// included. The page and order of `query` do not count.
    pub async fn grouped(&self, query: &EntityQuery, grouping: &Grouping) -> Result<Vec<Group>> {
        let restricted = self.restrict(query).await?;
        let mut grouping = grouping.clone();
        if let GroupBy::Reference(through) = &mut grouping.by {
            *through.query = self.restrict(&through.query).await?;
        }
        self.storage.grouped(&restricted, &grouping).await
    }

    /// `query` with every restriction the `restrict_query` handlers ask for ANDed on, on the
    /// rows themselves and on the items it looks at through references ([`Through`]).
    async fn restrict(&self, query: &EntityQuery) -> Result<EntityQuery> {
        type Access = Vec<(Option<Identifier>, Restriction)>;

        let mut restricted = query.clone();
        // The queries over referenced items first, each kind of question asked once: about the
        // items of those types for that viewer, whatever else the query wants of them.
        let mut asked: Vec<(EntityQuery, Access)> = Vec::new();
        restricted.each_through(&mut |inner| {
            let question = inner.question();
            if !asked.iter().any(|(known, _)| *known == question) {
                asked.push((question, Vec::new()));
            }
        });
        for (question, access) in &mut asked {
            *access = self.restrict_rows(question).await?.access().to_vec();
        }
        restricted.each_through(&mut |inner| {
            let question = inner.question();
            let access = asked.iter().find(|(known, _)| *known == question);
            match access {
                Some((_, access)) => {
                    for (subtype, restriction) in access {
                        inner.restrict_access(subtype.clone(), restriction.clone());
                    }
                }
                // Never: every one was asked about. None would be every item.
                None => inner.restrict_access(None, Restriction::AnyOf(Vec::new())),
            }
        });
        let restricted = self.restrict_rows(&restricted).await?;
        if restricted.restriction_size() > MAX_RESTRICTION_SIZE {
            return Err(Error::plugin(format!(
                "query restrictions exceed the limit of {MAX_RESTRICTION_SIZE} items"
            )));
        }
        Ok(restricted)
    }

    /// `query` with the restrictions the handlers ask for on its own rows.
    async fn restrict_rows(&self, query: &EntityQuery) -> Result<EntityQuery> {
        let hook = EntityHook::RestrictQuery;
        let entity_type = query.entity_type().clone();
        let description = query.describe();
        let mut restricted = query.clone();
        for name in [hook.name().to_owned(), hook.for_type(&entity_type)] {
            for restriction in self
                .restrictions(&name, &entity_type, None, &description, query.context())
                .await?
            {
                restricted.restrict_access(None, restriction);
            }
        }
        let subtypes = if query.subtype_filter().is_empty() {
            self.subtypes.names(&entity_type).await?
        } else {
            query.subtype_filter().to_vec()
        };
        for subtype in subtypes {
            let name = hook.for_subtype(&entity_type, &subtype);
            for restriction in self
                .restrictions(
                    &name,
                    &entity_type,
                    Some(&subtype),
                    &description,
                    query.context(),
                )
                .await?
            {
                restricted.restrict_access(Some(subtype.clone()), restriction);
            }
        }
        Ok(restricted)
    }

    /// Every handler of `name` is called with the same payload; their restrictions are
    /// combined. Any handler error, or a reply that is not a list of restrictions, fails
    /// the query (fail closed).
    async fn restrictions(
        &self,
        name: &str,
        entity_type: &Identifier,
        subtype: Option<&Identifier>,
        description: &Value,
        context: &Value,
    ) -> Result<Vec<Restriction>> {
        // Fails on a closed bus: missing handlers must not mean "no restriction".
        if self.hooks.idle([name])? {
            return Ok(Vec::new());
        }
        let payload = json!({
            "entity_type": entity_type,
            "subtype": subtype,
            "query": description,
            "context": context,
        });
        let mut restrictions = Vec::new();
        for reply in hooks::collect(&self.hooks, &[name.to_owned()], &payload).await? {
            match reply.get("restrictions") {
                None | Some(Value::Null) => {}
                Some(list) => {
                    let parsed: Vec<Restriction> =
                        serde_json::from_value(list.clone()).map_err(|error| {
                            Error::plugin(format!(
                                "{name} returned an invalid restriction: {error}"
                            ))
                        })?;
                    restrictions.extend(parsed);
                }
            }
        }
        Ok(restrictions)
    }

    /// A stored entity without the `load` filters (the pipeline's view of the truth).
    async fn load_raw(&self, id: Uuid) -> Result<Entity> {
        self.storage.load(id).await?.ok_or_else(|| missing(id))
    }

    /// Pass loaded entities through the `load` filters: the general hook with the whole
    /// batch, then each entity type's and each subtype's with their part of it. A failing
    /// handler fails the load (fail closed: a plugin's `load` hook may hide or redact
    /// fields; the plugin host answers failures of hooks whose class may be skipped with
    /// the unchanged payload instead).
    async fn loaded(&self, mut entities: Vec<Entity>) -> Result<Vec<Entity>> {
        if entities.is_empty() {
            return Ok(entities);
        }
        let hook = EntityHook::Load;
        let mut by_type: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut by_subtype: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, entity) in entities.iter().enumerate() {
            by_type
                .entry(hook.for_type(&entity.entity_type))
                .or_default()
                .push(index);
            by_subtype
                .entry(hook.for_subtype(&entity.entity_type, &entity.subtype))
                .or_default()
                .push(index);
        }
        let everything: Vec<usize> = (0..entities.len()).collect();
        self.load_round(hook.name(), &mut entities, &everything)
            .await?;
        for (name, indices) in by_type.iter().chain(&by_subtype) {
            self.load_round(name, &mut entities, indices).await?;
        }
        Ok(entities)
    }

    async fn load_round(
        &self,
        hook: &str,
        entities: &mut [Entity],
        indices: &[usize],
    ) -> Result<()> {
        if self.hooks.idle([hook])? {
            return Ok(());
        }
        let batch: Vec<&Entity> = indices.iter().filter_map(|&i| entities.get(i)).collect();
        // A translation's handlers are told the item it is a version of, as stored (a module
        // that keys on shared values or on the item's id decides on the original: fourteenth
        // review E1), keyed by the translation's id.
        let mut originals = serde_json::Map::new();
        let wanted: Vec<(Uuid, Uuid)> = batch
            .iter()
            .filter_map(|entity| entity.translation_of.map(|original| (entity.id, original)))
            .collect();
        if !wanted.is_empty() {
            let ids: Vec<Uuid> = wanted.iter().map(|(_, original)| *original).collect();
            let found: BTreeMap<Uuid, Entity> = self
                .storage
                .load_many(&ids)
                .await?
                .into_iter()
                .map(|original| (original.id, original))
                .collect();
            for (translation, original) in wanted {
                if let Some(original) = found.get(&original) {
                    originals.insert(
                        translation.to_string(),
                        serde_json::to_value(original).map_err(Error::internal)?,
                    );
                }
            }
        }
        let payload = json!({ "entities": batch, "originals": originals });
        let result = self.hooks.try_filter(hook, payload).await?;
        let altered: Option<Vec<Entity>> = result
            .get("entities")
            .and_then(|list| serde_json::from_value(list.clone()).ok());
        let Some(altered) = altered.filter(|altered| {
            altered.len() == indices.len()
                && altered
                    .iter()
                    .zip(indices)
                    .all(|(new, &i)| entities.get(i).is_some_and(|old| old.id == new.id))
        }) else {
            tracing::warn!(hook, "load handlers returned a malformed batch; discarded");
            return Ok(());
        };
        let mut subtypes: BTreeMap<(Identifier, Identifier), Option<Subtype>> = BTreeMap::new();
        for (new, &i) in altered.into_iter().zip(indices) {
            let Some(entity) = entities.get_mut(i) else {
                continue;
            };
            let key = (entity.entity_type.clone(), entity.subtype.clone());
            if !subtypes.contains_key(&key) {
                let subtype = match self.subtypes.get(&key.0, &key.1).await {
                    Ok(subtype) => Some(subtype),
                    Err(Error::NotFound(_)) => None,
                    Err(error) => return Err(error),
                };
                subtypes.insert(key.clone(), subtype);
            }
            let subtype = subtypes.get(&key).and_then(Option::as_ref);
            // Presentation only: identity, ownership, status, revision and timestamps
            // stay as stored whatever a handler returns, and the fields stay values of
            // their field types (ninth review Z1).
            entity.title = new.title;
            entity.language = new.language;
            entity.fields = typed_load_fields(
                new.fields,
                &entity.fields,
                subtype,
                self.subtypes.field_types(),
            );
        }
        Ok(())
    }

    async fn subtype_for(&self, entity_type: &Identifier, subtype: &Identifier) -> Result<Subtype> {
        match self.subtypes.get(entity_type, subtype).await {
            Err(Error::NotFound(_)) => Err(unknown_subtype(entity_type, subtype)),
            other => other,
        }
    }

    /// The before_save hook, field normalisation, validation and the validate hook.
    async fn prepare(
        &self,
        entity: Entity,
        original: Option<&Entity>,
        subtype: &Subtype,
    ) -> Result<Prepared> {
        self.prepare_as(entity, original, subtype, Check::Save)
            .await
    }

    /// [`prepare`](Self::prepare), checked as `check` ([`Check::Save`] or [`Check::Detach`]).
    async fn prepare_as(
        &self,
        mut entity: Entity,
        original: Option<&Entity>,
        subtype: &Subtype,
        check: Check,
    ) -> Result<Prepared> {
        self.refuse_closed(&entity.entity_type)?;
        // What the writer submitted, before any handler altered it (eleventh review B1).
        let submitted = entity.fields.clone();
        let names = EntityHook::BeforeSave.scoped(&entity.entity_type, &entity.subtype);
        let payload = with_keys(to_json(&entity), [("original", to_json(&original))]);
        let altered = hooks::filter_veto(&self.hooks, &names, payload).await?;
        let altered: Entity = serde_json::from_value(altered).map_err(|error| {
            Error::plugin(format!(
                "{HOOK_BEFORE_SAVE} returned an invalid entity: {error}"
            ))
        })?;
        entity.apply(altered.data());
        self.normalize_fields(&mut entity, subtype).await?;
        let introduced = hook_introduced(
            &entity.fields,
            &submitted,
            original.map(|original| &original.fields),
            subtype,
            self.subtypes.field_types(),
        );

        let (errors, references) = self
            .validate_values(&mut entity, original, subtype, check, &introduced)
            .await?;
        errors.into_result()?;
        let index = references::index_rows(&entity, subtype, self.subtypes.field_types());
        Ok(Prepared {
            entity,
            references,
            index,
        })
    }

    /// The checks every value of a save meets, in one place for saves and drafts alike
    /// (twelfth review C1): core normalisation and validation of `entity` (normalised in
    /// place; `introduced` names the fields a save hook introduced a value into), that its
    /// references exist (a reference held inside a structured value that `original` already
    /// held may point at an item deleted since: it dangles, shown as unavailable, and blocks
    /// nothing; twelfth review C7), and the `validate` hook — where the system's author rules
    /// run (formats, files, compositions). A draft ([`Check::Draft`]) is not held to the
    /// `required` rules, and the `validate` payload says `"draft": true`. Returns the errors
    /// and the references to re-check inside the write transaction.
    async fn validate_values(
        &self,
        entity: &mut Entity,
        original: Option<&Entity>,
        subtype: &Subtype,
        check: Check,
        introduced: &[Identifier],
    ) -> Result<(ValidationErrors, Vec<Reference>)> {
        let field_types = self.subtypes.field_types();
        let (mut errors, mut references) = check_entity(entity, subtype, field_types, check);
        self.language_errors(entity, original, &mut errors).await?;
        for field in introduced {
            errors.add(
                format!("fields.{field}"),
                msg!("entity-hook-introduced-value"),
            );
        }
        let ids: Vec<Uuid> = references.iter().map(|reference| reference.id).collect();
        let kinds = if ids.is_empty() {
            BTreeMap::new()
        } else {
            self.storage.kinds(&ids).await?
        };
        let held = original
            .map(|original| held_embeds(original, subtype, field_types))
            .unwrap_or_default();
        references.retain(|reference| {
            !(reference.embedded
                && !kinds.contains_key(&reference.id)
                && held.contains(&(reference.field.clone(), reference.id)))
        });
        reference_errors(&references, &kinds, &mut errors);
        self.validate_hook(entity, original, check, &mut errors)
            .await?;
        Ok((errors, references))
    }

    /// The problems of `entity` (an unsaved edit: a working copy) as a save of it by the
    /// operation's author would find them — the same checks as a save ([`Self::validate_values`]:
    /// field values, references, and the `validate` hook with the system's author rules),
    /// without the `required` rules and without the save hooks that change values (`before_save`,
    /// `normalize_field`). `original` is the item as stored (`None`: a new item). Nothing is
    /// written. Run it inside the author's scope as a save would be.
    pub async fn check_draft(
        &self,
        entity: Entity,
        original: Option<&Entity>,
    ) -> Result<ValidationErrors> {
        hooks::nested(async move {
            let subtype = self
                .subtype_for(&entity.entity_type, &entity.subtype)
                .await?;
            let mut entity = entity;
            let (errors, _) = self
                .validate_values(&mut entity, original, &subtype, Check::Draft, &[])
                .await?;
            Ok(errors)
        })
        .await
    }

    /// Run the `normalize_field` filters over each non-empty field value.
    /// A failing handler fails the save (fail closed), as for `before_save`.
    async fn normalize_fields(&self, entity: &mut Entity, subtype: &Subtype) -> Result<()> {
        let hook = EntityHook::NormalizeField;
        let (entity_type, subtype_name) = (entity.entity_type.clone(), entity.subtype.clone());
        for definition in &subtype.fields {
            let Some(value) = entity
                .fields
                .get(definition.name.as_str())
                .filter(|value| !is_empty_value(value))
            else {
                continue;
            };
            let names = [
                hook.name().to_owned(),
                hook.for_field_type(&definition.field_type),
                hook.for_type(&entity_type),
                hook.for_subtype(&entity_type, &subtype_name),
                hook.for_field(&entity_type, &subtype_name, &definition.name),
            ];
            if self.hooks.idle(names.iter().map(String::as_str))? {
                continue;
            }
            let payload = json!({
                "entity_type": entity_type,
                "subtype": subtype_name,
                "field": definition.name,
                "field_type": definition.field_type,
                "settings": definition.settings,
                "value": value,
            });
            let result = hooks::filter_veto(&self.hooks, &names, payload).await?;
            match result.get("value") {
                Some(value) => {
                    entity
                        .fields
                        .insert(definition.name.to_string(), value.clone());
                }
                None => tracing::warn!(
                    field = %definition.name,
                    "normalize_field handlers returned no `value`; kept the original"
                ),
            }
        }
        Ok(())
    }

    /// Ask `validate` handlers for additional errors and merge them in.
    async fn validate_hook(
        &self,
        entity: &Entity,
        original: Option<&Entity>,
        check: Check,
        errors: &mut ValidationErrors,
    ) -> Result<()> {
        let names = EntityHook::Validate.scoped(&entity.entity_type, &entity.subtype);
        if self.hooks.idle(names.iter().map(String::as_str))? {
            return Ok(());
        }
        let mut payload = with_keys(
            to_json(entity),
            [
                ("original", to_json(&original)),
                ("errors", to_json(&*errors)),
            ],
        );
        match check {
            Check::Draft => payload = with_keys(payload, [("draft", Value::Bool(true))]),
            Check::Detach => payload = with_keys(payload, [("detaching", Value::Bool(true))]),
            Check::Save => {}
        }
        if is_restoring() {
            payload = with_keys(payload, [("reverting", Value::Bool(true))]);
        }
        for reply in hooks::collect(&self.hooks, &names, &payload).await? {
            merge_errors(errors, &reply)?;
        }
        Ok(())
    }

    /// Inside the write transaction: lock and re-check what validation relied on.
    async fn recheck(
        &self,
        tx: &mut dyn EntityTransaction,
        prepared: &Prepared,
        subtype: &Subtype,
    ) -> Result<()> {
        self.recheck_with(tx, prepared, subtype, None, Some(prepared.entity.id))
            .await
            .map(drop)
    }

    /// [`recheck`](Self::recheck), locking entity `also` with the referenced ones: every entity
    /// locked, by id. They are taken in the order of their ids, as a deletion takes its set:
    /// taken in another, one of them could be held while waiting for a lower one that a deletion
    /// holds while it waits for this one (forty-ninth review AP6).
    ///
    /// `own` is the stored entity the caller goes on to write. Its row has its place in that
    /// order too: a save that held a higher row it references while it waits for its own would
    /// deadlock with the deletion of that one, which holds both (fiftieth review AQ12). So it is
    /// locked, exclusively, before the rows above it; when there are none the write itself comes
    /// at the right moment.
    async fn recheck_with(
        &self,
        tx: &mut dyn EntityTransaction,
        prepared: &Prepared,
        subtype: &Subtype,
        also: Option<Uuid>,
        own: Option<Uuid>,
    ) -> Result<BTreeMap<Uuid, EntityKind>> {
        let entity = &prepared.entity;
        let (entity_type, name) = (&entity.entity_type, &entity.subtype);
        let Some(stored) = tx.lock_subtype(entity_type, name).await? else {
            return Err(unknown_subtype(entity_type, name));
        };
        let stored: Subtype = serde_json::from_value(stored).map_err(|error| {
            Error::config(format!(
                "config `{}` is malformed: {error}",
                Subtype::config_name(entity_type, name)
            ))
        })?;
        if &stored != subtype {
            return Err(Error::conflict(format!(
                "subtype `{entity_type}.{name}` changed while entity {} was being saved; try \
                 again",
                entity.id
            )));
        }
        let ids: Vec<Uuid> = prepared
            .references
            .iter()
            .map(|reference| reference.id)
            .chain(also)
            .collect();
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        // An entity that references itself is among `above`: locked for writing first, not raised
        // from a shared lock another save of it may hold as well.
        let (below, above): (Vec<Uuid>, Vec<Uuid>) = ids
            .into_iter()
            .partition(|id| own.is_none_or(|own| *id < own));
        let mut kinds = tx.lock_targets(&below).await?;
        if let Some(own) = own
            && !above.is_empty()
        {
            tx.lock_for_delete(&[own]).await?;
            kinds.extend(tx.lock_targets(&above).await?);
        }
        let mut errors = ValidationErrors::new();
        reference_errors(&prepared.references, &kinds, &mut errors);
        errors.into_result()?;
        Ok(kinds)
    }

    /// Commit `tx`, which makes change `what` of entity `id`, under the guard of the change's
    /// notifications ([`hooks::committing`]): the caller sends them, then says so. A plain
    /// commit in this service is one that has nothing to notify.
    async fn commit(
        &self,
        tx: Box<dyn EntityTransaction>,
        what: &'static str,
        id: Uuid,
    ) -> Result<hooks::Notifying> {
        hooks::committing(&self.hooks, what, id, tx.commit()).await
    }

    /// The after-commit notifications of a save, sent under the guard its commit gave.
    async fn after_save(
        &self,
        entity: &Entity,
        original: Option<&Entity>,
        meta: &RevisionMeta,
        reverted_from: Option<&Revision>,
    ) {
        let (entity_type, subtype) = (&entity.entity_type, &entity.subtype);
        let plain = to_json(entity);
        match original {
            None => {
                let names = EntityHook::Inserted.scoped(entity_type, subtype);
                hooks::notify(&self.hooks, &names, &plain).await;
            }
            Some(original) => {
                let names = EntityHook::Updated.scoped(entity_type, subtype);
                let payload = with_keys(plain.clone(), [("original", to_json(original))]);
                hooks::notify(&self.hooks, &names, &payload).await;
            }
        }
        let names = EntityHook::Saved.scoped(entity_type, subtype);
        hooks::notify(&self.hooks, &names, &plain).await;
        if entity.pending.is_some() {
            match self.latest(entity).await {
                Ok(pending) => self.notify_pending(entity, &pending).await,
                Err(error) => {
                    tracing::error!(entity = %entity.id, %error, "could not read the pending version after a save");
                }
            }
        }

        let revision = Revision {
            id: entity.revision_id,
            entity_id: entity.id,
            title: entity.title.clone(),
            status: entity.status,
            fields: entity.fields.clone(),
            author_id: meta.author_id,
            log: meta.log.clone(),
            created_at: entity.updated_at,
            stage: entity.stage.clone(),
            parent_id: original.map(|original| original.revision_id),
            // A hook's payload is what it was: who made the revision (its token's id among it)
            // and its place in the item's chain stay with the kernel's record.
            attribution: None,
            recorded_at: None,
            hash: None,
            previous_hash: None,
            seq: None,
        };
        let payload = with_keys(plain, [("revision", to_json(&revision))]);
        let names = EntityHook::RevisionCreated.scoped(entity_type, subtype);
        hooks::notify(&self.hooks, &names, &payload).await;
        if let Some(restored) = reverted_from {
            let payload = with_keys(payload, [("reverted_from", to_json(restored))]);
            let names = EntityHook::RevisionReverted.scoped(entity_type, subtype);
            hooks::notify(&self.hooks, &names, &payload).await;
        }
    }
}

/// Serialise a payload part. The types serialised here (entities, revisions, validation
/// errors) always succeed; `null` stands in should that ever change.
fn to_json(value: &impl Serialize) -> Value {
    serde_json::to_value(value).unwrap_or_default()
}

/// Add keys beside an entity's own in a hook payload.
fn with_keys<const N: usize>(base: Value, extra: [(&str, Value); N]) -> Value {
    match base {
        Value::Object(mut map) => {
            for (key, value) in extra {
                map.insert(key.to_owned(), value);
            }
            Value::Object(map)
        }
        other => other,
    }
}

/// Merge the `errors` of a `validate` reply into `errors` (additions only; a message
/// already present for the key is not repeated).
fn merge_errors(errors: &mut ValidationErrors, reply: &Value) -> Result<()> {
    let malformed = || {
        Error::plugin(format!(
            "{} returned malformed errors (expected an object of message lists)",
            EntityHook::Validate.name()
        ))
    };
    let added = match reply.get("errors") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Object(added)) => added,
        Some(_) => return Err(malformed()),
    };
    for (key, messages) in added {
        let messages: Vec<&str> = match messages {
            Value::String(message) => vec![message.as_str()],
            Value::Array(items) => items
                .iter()
                .map(|item| item.as_str().ok_or_else(malformed))
                .collect::<Result<_>>()?,
            _ => return Err(malformed()),
        };
        for message in messages {
            if !errors.get(key).iter().any(|existing| existing == message) {
                errors.add(key.clone(), message);
            }
        }
    }
    Ok(())
}

/// Check references against the stored kinds of their targets.
///
/// Every way a reference can be wrong — no such entity, another entity type, another
/// subtype — gets **the same message**, stated from the field's own settings: telling
/// them apart would reveal the existence, type and subtype of entities the editor may not
/// be allowed to see (second review L10). The message never echoes the id.
fn reference_errors(
    references: &[Reference],
    kinds: &BTreeMap<Uuid, EntityKind>,
    errors: &mut ValidationErrors,
) {
    for reference in references {
        let target = &reference.target;
        // A closed type is never a reference's target, whoever writes it (nineteenth review
        // K3): the same message as any other misfit.
        let fits = kinds.get(&reference.id).is_some_and(|kind| {
            !corlith_core::is_closed_entity_type(kind.entity_type.as_str())
                && kind.entity_type == target.entity_type
                && (target.subtypes.is_empty() || target.subtypes.contains(&kind.subtype))
        });
        if !fits {
            errors.add(
                format!("fields.{}", reference.field),
                reference_message(target),
            );
        }
    }
}

/// What a reference field accepts, as its one error message.
fn reference_message(target: &ReferenceTarget) -> Message {
    if target.subtypes.is_empty() {
        return msg!(
            "entity-reference-must-exist",
            entity_type = target.entity_type.as_str()
        );
    }
    let allowed: Vec<&str> = target.subtypes.iter().map(Identifier::as_str).collect();
    msg!(
        "entity-reference-must-exist-subtypes",
        entity_type = target.entity_type.as_str(),
        subtypes = allowed.join(", ")
    )
}

fn unknown_subtype(entity_type: &Identifier, subtype: &Identifier) -> Error {
    Error::invalid(
        "subtype",
        msg!(
            "entity-unknown-subtype",
            entity_type = entity_type.as_str(),
            subtype = subtype.as_str()
        ),
    )
}

fn missing(id: Uuid) -> Error {
    Error::not_found(format!("entity {id}"))
}

fn stale(id: Uuid) -> Error {
    Error::conflict(format!(
        "entity {id} was changed by someone else; reload and try again"
    ))
}

/// What values are checked for: a save, a draft (an unsaved edit, which need not be
/// complete: no `required` rule), or a delete's removal of references to what it deletes (a
/// save whose `validate` payload says `"detaching": true`: the only change it makes is taking
/// those references out, which no review can hold back; sixteenth review G5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Check {
    Save,
    Draft,
    Detach,
}

tokio::task_local! {
    /// Set while a save restores an earlier revision's values ([`restoring`]): the entity
    /// nesting depth `restoring` was entered at.
    static RESTORING: u32;
}

/// Run `work` as the restoring of an earlier revision: the `validate` payload of the save it
/// makes says `"reverting": true`, so a value naming something gone since — a file an
/// administrator purged — is restored naming nothing (thirty-second review Y1). Only the
/// entity operation `work` starts — one level below where `restoring` was entered — is the
/// restore: a save a hook handler makes inside it is not (thirty-third review Z10).
/// [`EntityService::revert_keeping`] runs in it; so does a restore that goes through another
/// save path (a staged item's).
pub async fn restoring<F: std::future::Future>(work: F) -> F::Output {
    RESTORING.scope(hooks::hook_depth(), work).await
}

/// Whether the save being validated is the restore itself ([`restoring`]).
fn is_restoring() -> bool {
    RESTORING
        .try_with(|depth| hooks::hook_depth() == depth.saturating_add(1))
        .unwrap_or(false)
}

/// A reference value that needs an existence check.
#[derive(Debug)]
struct Reference {
    field: Identifier,
    id: Uuid,
    target: ReferenceTarget,
    /// Held inside a structured value ([`crate::FieldType::embedded`]), not a reference field.
    embedded: bool,
}

/// The references held inside structured values of `entity` (field, item), as stored.
fn held_embeds(
    entity: &Entity,
    subtype: &Subtype,
    field_types: &FieldTypeRegistry,
) -> BTreeSet<(Identifier, Uuid)> {
    let mut held = BTreeSet::new();
    for definition in &subtype.fields {
        let (Some(value), Some(field_type)) = (
            entity.fields.get(definition.name.as_str()),
            field_types.get(definition.field_type.as_str()),
        ) else {
            continue;
        };
        if field_type.reference_target(&definition.settings).is_some() {
            continue;
        }
        let items: Vec<&Value> = match value {
            Value::Array(items) => items.iter().collect(),
            single => vec![single],
        };
        for item in items {
            for (id, _) in field_type.embedded(item, &definition.settings).references {
                held.insert((definition.name.clone(), id));
            }
        }
    }
    held
}

fn is_empty_value(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

/// One field value checked against its definition: the value normalised (`None` when it is
/// not even the right shape: a list for a multi-valued field), the problems found (keyed by
/// item for a multi-valued field) and the references still to be checked against storage.
struct CheckedField {
    value: Option<Value>,
    problems: Vec<Text>,
    references: Vec<Reference>,
}

/// The problems of `value` as the value of field `definition`, as a save would find them: its
/// shape, how many values it has, and each value by its field type. Whether a reference's target
/// exists is not looked at: for a value naming something that is still to be made.
pub fn value_problems(
    definition: &crate::FieldDefinition,
    value: &Value,
    field_types: &FieldTypeRegistry,
) -> Vec<Text> {
    match field_types.get(definition.field_type.as_str()) {
        Some(field_type) => check_field(definition, value.clone(), field_type.as_ref()).problems,
        // A type nobody registered: the save's own check of the item says so.
        None => Vec::new(),
    }
}

fn check_field(
    definition: &crate::FieldDefinition,
    value: Value,
    field_type: &dyn crate::FieldType,
) -> CheckedField {
    let settings = &definition.settings;
    let mut problems = Vec::new();
    let mut references = Vec::new();
    let items = if definition.cardinality.is_multiple() {
        let Value::Array(items) = value else {
            return CheckedField {
                value: None,
                problems: vec![msg!("entity-must-be-list").into()],
                references,
            };
        };
        if !definition.cardinality.allows(items.len()) {
            problems.push(
                msg!(
                    "entity-allows-at-most",
                    count = definition.cardinality.to_string()
                )
                .into(),
            );
        }
        items
    } else {
        vec![value]
    };
    let mut normalized = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let item = field_type.normalize(item, settings);
        let found = if item.is_null() {
            vec![msg!("entity-must-not-be-empty").into()]
        } else {
            field_type.validate_value_text(&item, settings)
        };
        if found.is_empty()
            && let (Some(target), Some(id)) = (
                field_type.reference_target(settings),
                item.as_str().and_then(|text| Uuid::parse_str(text).ok()),
            )
        {
            references.push(Reference {
                field: definition.name.clone(),
                id,
                target,
                embedded: false,
            });
        }
        // References held inside a structured value get the same storage check.
        if found.is_empty() {
            for (id, target) in field_type.embedded(&item, settings).references {
                references.push(Reference {
                    field: definition.name.clone(),
                    id,
                    target,
                    embedded: true,
                });
            }
        }
        for problem in found {
            problems.push(if definition.cardinality.is_multiple() {
                msg!(
                    "entity-item-problem",
                    number = index + 1,
                    problem = problem.current()
                )
                .into()
            } else {
                problem
            });
        }
        normalized.push(item);
    }
    let value = if definition.cardinality.is_multiple() {
        Value::Array(normalized)
    } else {
        normalized.pop().unwrap_or_default()
    };
    CheckedField {
        value: Some(value),
        problems,
        references,
    }
}

/// The fields a `load` handler returned, held to the subtype's field types as a save is
/// (ninth review Z1): a value the handler changed is kept only if it is a valid value of its
/// field (normalised as a save would); a changed value that is not, or a key that is no
/// field of the subtype, is dropped — never replaced by the stored value, which the handler
/// may have meant to hide. Values the handler left as stored are kept as they are.
///
/// Fields whose values carry authority when shown (formatted text, files, references: see
/// [`FieldType::load_may_rewrite`](crate::FieldType::load_may_rewrite)) may only be kept or
/// hidden (tenth review A3, A4): a changed value is kept only when every item of it is an
/// item stored in the field (a multi-valued field may lose items); otherwise it is dropped.
/// No capability lifts this: a plugin that means to change such a value saves it, where the
/// author rules apply.
fn typed_load_fields(
    returned: serde_json::Map<String, Value>,
    stored: &serde_json::Map<String, Value>,
    subtype: Option<&Subtype>,
    field_types: &crate::FieldTypeRegistry,
) -> serde_json::Map<String, Value> {
    let mut kept = serde_json::Map::new();
    for (name, value) in returned {
        if stored.get(&name) == Some(&value) {
            kept.insert(name, value);
            continue;
        }
        let definition =
            subtype.and_then(|subtype| subtype.fields.iter().find(|f| f.name.as_str() == name));
        let Some(definition) = definition else {
            tracing::warn!(field = %name, "a load handler returned a value for no field; dropped");
            continue;
        };
        if is_empty_value(&value) {
            // Hidden: as if the field had no value.
            continue;
        }
        let Some(field_type) = field_types.get(definition.field_type.as_str()) else {
            continue;
        };
        if !field_type.load_may_rewrite()
            || field_type.reference_target(&definition.settings).is_some()
        {
            match stored_items_only(definition, value, stored.get(&name)) {
                Some(value) => {
                    kept.insert(name, value);
                }
                None => tracing::warn!(
                    field = %name,
                    "a load handler introduced a value the field does not store; dropped"
                ),
            }
            continue;
        }
        let checked = check_field(definition, value, field_type.as_ref());
        match checked.value {
            Some(value) if checked.problems.is_empty() => {
                kept.insert(name, value);
            }
            _ => tracing::warn!(
                field = %name,
                "a load handler returned an invalid value for the field; dropped"
            ),
        }
    }
    kept
}

/// `value` (a load reply's value for `definition`) when it only keeps items of `stored`: for
/// a multi-valued field a list, no longer than the stored one, whose every item is a stored
/// item; for a single value, the stored value itself (handled before this is asked).
fn stored_items_only(
    definition: &crate::FieldDefinition,
    value: Value,
    stored: Option<&Value>,
) -> Option<Value> {
    if !definition.cardinality.is_multiple() {
        return (stored == Some(&value)).then_some(value);
    }
    let (Value::Array(items), Some(Value::Array(stored))) = (&value, stored) else {
        return None;
    };
    // Each item at most as often as it is stored (a stored item is not repeated to multiply
    // it: eleventh review B20).
    let fits = items.iter().all(|item| {
        let wanted = items.iter().filter(|other| *other == item).count();
        wanted <= stored.iter().filter(|other| *other == item).count()
    });
    fits.then_some(value)
}

/// The fields whose value a `before_save` or `normalize_field` handler introduced although the
/// field's values carry authority (eleventh review B1): fields of a type whose
/// [`FieldType::load_may_rewrite`](crate::FieldType::load_may_rewrite) is `false` (formatted
/// text: its format is the author's privilege; files and images: attaching one is the
/// writer's privilege). The authority rules for such values judge the principal who started
/// the save; a value a handler supplies is the handler's, not that principal's, and a
/// handler (a plugin, in practice) has no authority of its own to attach files or author
/// text. So every item of such a field after the handlers must be an item the writer
/// submitted or the item already stores (normalised as the field type normalises); a
/// handler may keep, reorder or drop those items, never introduce one. Empty values are
/// not checked (dropping is allowed).
fn hook_introduced(
    after: &serde_json::Map<String, Value>,
    submitted: &serde_json::Map<String, Value>,
    stored: Option<&serde_json::Map<String, Value>>,
    subtype: &Subtype,
    field_types: &FieldTypeRegistry,
) -> Vec<Identifier> {
    let mut introduced = Vec::new();
    for definition in &subtype.fields {
        let name = definition.name.as_str();
        let Some(value) = after.get(name).filter(|value| !is_empty_value(value)) else {
            continue;
        };
        if submitted.get(name) == Some(value) {
            continue;
        }
        let Some(field_type) = field_types.get(definition.field_type.as_str()) else {
            continue;
        };
        if field_type.load_may_rewrite() {
            continue;
        }
        let items = |value: Option<&Value>| -> Vec<Value> {
            let list = match value {
                None => Vec::new(),
                Some(Value::Array(items)) if definition.cardinality.is_multiple() => items.clone(),
                Some(value) => vec![value.clone()],
            };
            list.into_iter()
                .filter(|item| !is_empty_value(item))
                .map(|item| field_type.normalize(item, &definition.settings))
                .collect()
        };
        let mut known = items(submitted.get(name));
        known.extend(items(stored.and_then(|stored| stored.get(name))));
        let after = items(Some(value));
        let kept = after.iter().all(|item| {
            let wanted = after.iter().filter(|other| *other == item).count();
            wanted <= known.iter().filter(|other| *other == item).count()
        });
        if !kept {
            introduced.push(definition.name.clone());
        }
    }
    introduced
}

/// The storage-free part of validation. Normalizes `entity.fields` in place (empty values
/// dropped, per-type normalization applied) and returns the problems found plus the
/// references still to be checked against storage.
fn check_entity(
    entity: &mut Entity,
    subtype: &Subtype,
    field_types: &FieldTypeRegistry,
    check: Check,
) -> (ValidationErrors, Vec<Reference>) {
    let mut errors = ValidationErrors::new();
    let mut references = Vec::new();
    let required = check != Check::Draft;

    entity.title = entity.title.trim().to_owned();
    if entity.title.is_empty() {
        if required {
            errors.add("title", msg!("entity-required"));
        }
    } else if entity.title.chars().count() > MAX_TITLE_CHARS {
        errors.add("title", msg!("entity-too-long", max = MAX_TITLE_CHARS));
    }
    let language_ok = !entity.language.is_empty()
        && entity.language.len() <= MAX_LANGUAGE_CHARS
        && entity
            .language
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !language_ok {
        errors.add("language", msg!("entity-language-invalid"));
    }

    // A translation holds the per-language fields only: the shared ones are the original's,
    // so a translation can never carry or change them (nor is it asked for them).
    let translation = entity.is_translation();
    let mut incoming = std::mem::take(&mut entity.fields);
    for definition in &subtype.fields {
        let key = format!("fields.{}", definition.name);
        let value = incoming
            .remove(definition.name.as_str())
            .filter(|value| !is_empty_value(value));
        if translation && !definition.per_language {
            if value.is_some() {
                errors.add(key, msg!("entity-field-shared"));
            }
            continue;
        }
        let Some(value) = value else {
            if definition.required && required {
                errors.add(key, msg!("entity-required"));
            }
            continue;
        };
        let Some(field_type) = field_types.get(definition.field_type.as_str()) else {
            errors.add(
                key,
                msg!(
                    "entity-field-type-unavailable",
                    field_type = definition.field_type.as_str()
                ),
            );
            continue;
        };
        let checked = check_field(definition, value, field_type.as_ref());
        for problem in checked.problems {
            errors.add(key.clone(), problem);
        }
        references.extend(checked.references);
        let Some(stored) = checked.value else {
            continue;
        };
        entity.fields.insert(definition.name.to_string(), stored);
    }
    for unknown in incoming.keys() {
        errors.add(format!("fields.{unknown}"), msg!("entity-unknown-field"));
    }
    (errors, references)
}

/// A new revision's id: a version-7 id, made from this instance's clock. The order of an
/// item's history is never taken from it (forty-second review AI4: two instances' clocks, or one
/// stepped back, may disagree): it is the revision's place in its item's chain.
fn new_revision_id() -> Uuid {
    #[cfg(any(test, feature = "testing"))]
    if let Ok(Some(id)) = NEXT_REVISION_ID.try_with(|next| next.take()) {
        return id;
    }
    Uuid::now_v7()
}

#[cfg(any(test, feature = "testing"))]
tokio::task_local! {
    /// The id the next revision of this task is given (tests only: a clock that went back).
    static NEXT_REVISION_ID: std::cell::Cell<Option<Uuid>>;
}

/// Run `work` with its next revision given the id `id`, as an instance whose clock went back
/// would give it (`testing` feature only).
#[cfg(any(test, feature = "testing"))]
pub async fn with_next_revision_id<F: std::future::Future>(id: Uuid, work: F) -> F::Output {
    NEXT_REVISION_ID
        .scope(std::cell::Cell::new(Some(id)), work)
        .await
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use serde_json::json;

    use super::*;
    use crate::subtype::{Cardinality, FieldDefinition};

    fn name(s: &str) -> Identifier {
        Identifier::new(s).expect("valid")
    }

    fn subtype() -> Subtype {
        Subtype::new(name("content"), name("article"), "Article")
            .with_field(
                FieldDefinition::new(name("body"), "Body", name("long_text")).required(true),
            )
            .with_field(
                FieldDefinition::new(name("tags"), "Tags", name("text"))
                    .cardinality(Cardinality::Limited(NonZeroU32::new(2).expect("2"))),
            )
            .with_field(FieldDefinition::new(name("when"), "When", name("datetime")))
            .with_field(
                FieldDefinition::new(name("related"), "Related", name("entity_reference"))
                    .cardinality(Cardinality::Unlimited)
                    .settings(json!({ "target_type": "content" })),
            )
            .with_field(FieldDefinition::new(name("gone"), "Gone", name("vanished")))
    }

    fn entity(title: &str, fields: Value) -> Entity {
        let Value::Object(fields) = fields else {
            panic!("fields must be an object")
        };
        Entity {
            id: Uuid::now_v7(),
            entity_type: name("content"),
            subtype: name("article"),
            title: title.into(),
            status: false,
            owner_id: None,
            language: "en".into(),
            fields,
            revision_id: Uuid::now_v7(),
            created_at: now(),
            updated_at: now(),
            translation_of: None,
            stage: None,
            pending: None,
        }
    }

    fn check(entity: &mut Entity) -> (ValidationErrors, Vec<Reference>) {
        check_entity(entity, &subtype(), &FieldTypeRegistry::new(), Check::Save)
    }

    #[test]
    fn valid_entities_are_normalized() {
        let target = Uuid::now_v7();
        let mut e = entity(
            "  Hello  ",
            json!({
                "body": "text",
                "tags": ["a", "b"],
                "when": "2024-01-01T02:00:00+02:00",
                "related": [target.simple().to_string()],
                "gone": null,
            }),
        );
        let (errors, references) = check(&mut e);
        assert!(errors.is_empty(), "{errors}");
        assert_eq!(e.title, "Hello");
        assert_eq!(e.fields["when"], json!("2024-01-01T00:00:00.000000Z"));
        assert_eq!(e.fields["related"], json!([target.to_string()]));
        assert!(!e.fields.contains_key("gone"));
        assert_eq!(references.len(), 1);
        assert_eq!(references[0].id, target);
        assert_eq!(references[0].field.as_str(), "related");
    }

    #[test]
    fn reports_every_problem_under_field_keys() {
        let mut e = entity(
            " ",
            json!({
                "tags": ["ok", 5, "x"],
                "when": "yesterday",
                "related": "not-a-list",
                "gone": "value",
                "extra": 1,
            }),
        );
        e.language = "en_US!".into();
        let (errors, references) = check(&mut e);
        assert!(references.is_empty());
        assert_eq!(errors.get("title"), ["is required"]);
        assert_eq!(errors.get("language").len(), 1);
        assert_eq!(errors.get("fields.body"), ["is required"]);
        assert_eq!(
            errors.get("fields.tags"),
            ["allows at most 2 values", "item 2: must be a string"]
        );
        assert_eq!(
            errors.get("fields.when"),
            ["must be an RFC 3339 date and time"]
        );
        assert_eq!(errors.get("fields.related"), ["must be a list of values"]);
        assert_eq!(
            errors.get("fields.gone"),
            ["field type `vanished` is not available"]
        );
        assert_eq!(
            errors.get("fields.extra"),
            ["is not a field of this subtype"]
        );
    }

    #[test]
    fn titles_languages_and_null_items() {
        let mut e = entity(
            &"t".repeat(MAX_TITLE_CHARS + 1),
            json!({ "body": "b", "tags": [null] }),
        );
        e.language = String::new();
        let (errors, _) = check(&mut e);
        assert_eq!(errors.get("title"), ["must be at most 255 characters"]);
        assert_eq!(errors.get("language").len(), 1);
        assert_eq!(errors.get("fields.tags"), ["item 1: must not be empty"]);

        let mut e = entity("ok", json!({ "body": "", "tags": [] }));
        let (errors, _) = check(&mut e);
        assert_eq!(errors.get("fields.body"), ["is required"]);
        assert!(errors.get("fields.tags").is_empty());
        assert!(e.fields.is_empty());
    }

    #[test]
    fn drafts_are_checked_like_saves_but_need_nothing() {
        let types = FieldTypeRegistry::new();
        let mut draft = entity(
            "",
            json!({
                "tags": ["a", "b", "c"],
                "when": "not a time",
                "nope": 1,
                "related": [],
            }),
        );
        let (errors, _) = check_entity(&mut draft, &subtype(), &types, Check::Draft);
        assert!(!errors.get("fields.tags").is_empty());
        assert!(!errors.get("fields.when").is_empty());
        assert_eq!(
            errors.get("fields.nope"),
            ["is not a field of this subtype"]
        );
        // Required fields (and the title) may still be missing; empty values are fine.
        assert!(errors.get("title").is_empty());
        assert!(errors.get("fields.body").is_empty());
        assert!(errors.get("fields.related").is_empty());
        let mut good = entity("", json!({ "tags": ["a"] }));
        assert!(
            check_entity(&mut good, &subtype(), &types, Check::Draft)
                .0
                .is_empty()
        );
        // A save of the same values is held to the required rules.
        let mut saved = entity("", json!({ "tags": ["a"] }));
        let (errors, _) = check_entity(&mut saved, &subtype(), &types, Check::Save);
        assert!(!errors.get("title").is_empty() && !errors.get("fields.body").is_empty());
    }
}
