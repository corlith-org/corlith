//! What a tool's body is handed in place of the site (thirty-eighth review AE3, AE4): a view
//! that reads only, for its plan ([`Reads`]), and a handle whose writes act as its bound invoker
//! through the authority gate, for its commit ([`Writes`]). Neither gives the body the site's
//! context, its database pool, the gate's transaction or a service that can write, and
//! neither takes an actor from the body: each acts as the invoker the executor bound.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use corlith_auth::{NewRole, Role, User, UserQuery, UserStatus};
use corlith_core::{Error, Identifier, Result};
use corlith_entity::{Entity, EntityQuery, Page, Revision, Subtype};
use corlith_media::rendition::ImageRendition;
use corlith_paths::menu::{Menu, MenuLink};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Invoker, SiteFacts};
use crate::config_transfer::Documents;
use crate::context::AppContext;
use crate::describe::DescribedType;
use crate::events::{EVENTS_VIEW, EventPage, EventQuery, StoredEvent};
use crate::governance::accounts::{self, Change};
use crate::governance::{
    self, Actor, AuditEntry, AuditPage, AuditQuery, CACHE_CLEAR, Source, UserChange, actions,
};
use crate::governance::{agents, approvals, undo};
use crate::items::{self, Save};
use crate::jobs::{DueReport, JobAttempt, JobCount, JobFilter, JobInfo, PausedQueue};
use crate::language::exchange;
use crate::stages::items::{MoveRequest, Version};

/// Who may read the audit log (declared by the administration module).
const AUDIT_VIEW: &str = "audit.view";
/// Who may see and change content types with every field (declared by the system module).
const STRUCTURE_ADMINISTER: &str = "structure.administer";

impl corlith_tools::Site<Invoker> for AppContext {
    type Reads<'a> = Reads<'a>;
    type Writes<'a> = Writes<'a>;

    /// Only the executor can ask: it alone makes an [`corlith_tools::Admitted`] (thirty-ninth
    /// review AF6).
    fn reads<'a>(&'a self, invoker: &'a Invoker, _: corlith_tools::Admitted) -> Reads<'a> {
        Reads { ctx: self, invoker }
    }

    fn writes<'a>(&'a self, invoker: &'a Invoker, _: corlith_tools::Admitted) -> Writes<'a> {
        Writes { ctx: self, invoker }
    }

    /// A tool that changes authority, called by an invoker that gave its password in this
    /// request, is admitted by that proof once for the whole call (forty-first review AH5): the
    /// gate is asked here, before the plan, and both halves act as the witness it returns — the
    /// plan does not use up what the commit needs.
    fn prepare<'a>(
        &'a self,
        invoker: &'a Invoker,
        definition: &'static corlith_tools::Definition,
        dry_run: bool,
    ) -> corlith_tools::Half<'a, Result<Option<Invoker>>> {
        Box::pin(async move {
            // A tool that changes something is one of an agent's changes; a dry run is none.
            if definition.effect != corlith_tools::Effect::Read && !dry_run {
                governance::agents::count_change(self, invoker.actor()).await?;
            }
            if !definition.authority {
                return Ok(None);
            }
            Ok(governance::two_step::admit_call(self, invoker.actor())
                .await?
                .map(|actor| invoker.acting_as(actor)))
        })
    }

    /// Each half runs with its bound actor as the actor of the request (thirty-ninth review
    /// AF5): a service the half reaches that records a change of the account without being
    /// handed an actor ([`governance::request_actor`]) records it as this actor — the tool's
    /// binding, its ceiling, its token and its front —, never as the request's unbound one.
    fn acting<'a, T: Send + 'a>(
        &'a self,
        invoker: &'a Invoker,
        half: corlith_tools::Half<'a, T>,
    ) -> corlith_tools::Half<'a, T> {
        Box::pin(governance::acting_for_request(
            invoker.actor().clone(),
            invoker.principal(),
            half,
        ))
    }
}

/// A plan's view of the site: reads only, as the plan's invoker (bound to reading: the gate
/// records nothing for it). It has no method that writes, so a write from a plan does not
/// compile.
pub struct Reads<'a> {
    ctx: &'a AppContext,
    invoker: &'a Invoker,
}

impl std::fmt::Debug for Reads<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reads")
            .field("invoker", self.invoker)
            .finish_non_exhaustive()
    }
}

/// The actor of an import: recorded as one (as the admin's import is), with the front it came
/// through kept beside it.
fn importer(invoker: &Invoker) -> Actor {
    invoker.actor().clone().via(Source::Import)
}

impl Reads<'_> {
    /// Refused unless the invoker holds `permission` now, as the gate reads it (narrowed to
    /// its scope).
    pub async fn require(&self, permission: &str) -> Result<()> {
        governance::require_now(self.ctx, self.invoker.actor(), permission).await
    }

    /// Role `name` (not found if there is none).
    pub async fn role(&self, name: &str) -> Result<Role> {
        self.ctx.roles.get(name).await
    }

    /// Every role.
    pub async fn roles(&self) -> Result<Vec<Role>> {
        self.ctx.roles.list().await
    }

    /// What role `name` is granted.
    pub async fn role_permissions(&self, name: &str) -> Result<Vec<String>> {
        self.ctx.roles.permissions_of(name).await
    }

    /// Whether the site declares `permission`.
    pub fn declares(&self, permission: &str) -> bool {
        self.ctx.permissions.contains(permission)
    }

    /// The account named `username`, if there is one.
    pub async fn user_named(&self, username: &str) -> Result<Option<User>> {
        self.ctx.users.find_by_username(username).await
    }

    /// Every configuration document the invoker administers, as the gate reads its authority
    /// now (never past its scope): secrets redacted but for the command-line operator, content the
    /// invoker may view named by its key where it has one.
    pub async fn exported_configuration(&self) -> Result<BTreeMap<String, Value>> {
        let actor = self.invoker.actor();
        let authority = governance::authority_now(self.ctx, actor).await?;
        let mut documents = crate::config_transfer::export_documents_within(
            self.ctx,
            &authority,
            actor.is_operator(),
        )
        .await?;
        crate::config_keys::by_key(self.ctx, self.viewer(), &mut documents).await?;
        Ok(documents)
    }

    /// Whose view decides what configuration may say of the content it names.
    fn viewer(&self) -> crate::keys::Viewer<'_> {
        if self.by_operator() {
            crate::keys::Viewer::Everyone
        } else {
            crate::keys::Viewer::Of(self.invoker.principal())
        }
    }

    /// What importing `documents` would change, as an import by the invoker: the gate's
    /// preview, which writes nothing ([`governance::preview_import`]).
    pub async fn preview_import(
        &self,
        documents: Documents,
        scope: &governance::ImportScope,
    ) -> Result<corlith_entity::ImportSummary> {
        governance::preview_import_in(self.ctx, &importer(self.invoker), documents, scope).await
    }

    /// The search index's status.
    pub async fn search_status(&self) -> Result<Value> {
        crate::search::status(self.ctx).await
    }

    /// The background jobs `filter` selects, newest first.
    pub async fn jobs(&self, filter: &JobFilter) -> Result<Vec<JobInfo>> {
        self.ctx.jobs.jobs().list(filter).await
    }

    /// The background job `id`, and why its attempts failed.
    pub async fn job(&self, id: Uuid) -> Result<Option<(JobInfo, Vec<JobAttempt>)>> {
        let jobs = self.ctx.jobs.jobs();
        match jobs.get(id).await? {
            Some(info) => Ok(Some((info, jobs.attempts(id).await?))),
            None => Ok(None),
        }
    }

    /// The queues that are paused.
    pub async fn paused_queues(&self) -> Result<Vec<PausedQueue>> {
        self.ctx.jobs.jobs().paused().await
    }

    /// How many jobs there are, by queue and state.
    pub async fn job_counts(&self) -> Result<Vec<JobCount>> {
        self.ctx.jobs.jobs().counts().await
    }

    /// The migration steps recorded as applied: provider, name and step.
    pub async fn applied_steps(&self) -> Result<Vec<(String, String, i32)>> {
        self.ctx.db.applied_steps().await
    }

    /// What the application was built from.
    pub fn facts(&self) -> &SiteFacts {
        &self.ctx.facts
    }

    /// The database backend's name.
    pub fn database_backend(&self) -> &'static str {
        self.ctx.db.backend().name()
    }

    /// Where public and private files are stored.
    pub fn storage(&self) -> (String, String) {
        let media = self.ctx.media.settings();
        (media.public_backend.clone(), media.private_backend.clone())
    }

    /// The mail transport and whether it is configured.
    pub fn mail(&self) -> (&'static str, bool) {
        (
            self.ctx.mail.transport_kind(),
            self.ctx.mail.is_configured(),
        )
    }

    /// The cache backend's setting, as JSON.
    pub fn cache_backend(&self) -> Result<Value> {
        serde_json::to_value(self.ctx.settings.cache.backend).map_err(corlith_core::Error::internal)
    }

    /// What each bin of the cache holds.
    pub async fn cache_usage(&self) -> Result<Vec<corlith_cache::BinUsage>> {
        self.ctx.cache.usage().await
    }

    /// Whether the site is in maintenance, as stored now.
    pub async fn maintenance(&self) -> Result<Option<crate::maintenance::Maintenance>> {
        crate::maintenance::stored(&self.ctx.kv).await
    }

    /// How the backups the site makes by itself stand.
    pub async fn scheduled_backups(&self) -> Result<Option<crate::backup::schedule::Report>> {
        crate::backup::schedule::report(self.ctx).await
    }

    /// Every check of the site's health ([`crate::doctor`]), and which keys the configuration the
    /// invoker administers names that name nothing the invoker may view.
    pub async fn examined(&self) -> Vec<crate::doctor::Check> {
        let mut checks = crate::doctor::examine(self.ctx).await;
        checks.push(crate::doctor::keys_named(self.unresolved_keys().await));
        checks
    }

    async fn unresolved_keys(&self) -> Result<BTreeSet<(String, String)>> {
        let authority = governance::authority_now(self.ctx, self.invoker.actor()).await?;
        let documents =
            crate::config_transfer::export_documents_within(self.ctx, &authority, false).await?;
        crate::config_keys::unresolved(self.ctx, self.viewer(), &documents).await
    }

    /// What differs between `files` and the configuration the invoker administers: never a
    /// secret's value.
    pub async fn compared_configuration(
        &self,
        files: &Documents,
    ) -> Result<Vec<crate::config_transfer::DocumentDifference>> {
        let authority = governance::authority_now(self.ctx, self.invoker.actor()).await?;
        crate::config_transfer::compare(self.ctx, &authority, files, Some(self.viewer())).await
    }

    /// The name of this preview and what was changed in it since it was made, as far as the invoker
    /// may see it (`None`: this site is no preview).
    pub(crate) async fn preview_changes(
        &self,
    ) -> Result<Option<(String, Vec<crate::preview::compare::Change>)>> {
        crate::preview::changes_seen_by(self.ctx, self.invoker).await
    }

    /// One configuration document the invoker administers (not found otherwise), a secret
    /// redacted for everyone.
    pub async fn configuration_document(&self, name: &str) -> Result<Value> {
        let authority = governance::authority_now(self.ctx, self.invoker.actor()).await?;
        crate::config_transfer::document(self.ctx, &authority, name).await
    }

    /// The last deploy.
    pub async fn last_deploy(&self) -> Result<Option<crate::deploy::Deploy>> {
        crate::deploy::last(self.ctx).await
    }

    /// Every one-time step of a deploy, and how it stands.
    pub async fn deploy_steps(&self) -> Result<Vec<crate::deploy::StepStatus>> {
        crate::deploy::steps(self.ctx).await
    }

    /// Whether this version has the one-time step `name`.
    pub fn knows_deploy_step(&self, name: &str) -> bool {
        crate::deploy::knows_step(self.ctx, name)
    }
}

impl Reads<'_> {
    /// Type `name` of entity type `entity_type` (content, terms), if the invoker may see it
    /// (`crate::items::visible_type`; not found otherwise).
    pub async fn item_type(&self, entity_type: &str, name: &str) -> Result<Subtype> {
        items::visible_type(self.ctx, self.invoker.principal(), entity_type, name).await
    }

    /// Every type of `entity_type` the invoker may see, each with only the fields it may see on
    /// a new item of the type (field access; forty-first review: a field's settings say things
    /// about content).
    pub async fn item_types(&self, entity_type: &str) -> Result<Vec<Subtype>> {
        visible_types(self.ctx, self.invoker, entity_type).await
    }

    /// Refused as not found unless item `id` is an original of `entity_type` the invoker may view:
    /// one answer for none, another kind and a hidden one.
    pub async fn viewable_of_type(&self, entity_type: &str, id: Uuid) -> Result<()> {
        let entity = self
            .ctx
            .entity_access
            .load(self.invoker.principal(), id, crate::Operation::View)
            .await
            .map_err(items::hidden)?;
        if entity.entity_type.as_str() != entity_type || entity.is_translation() {
            return Err(Error::not_found("item"));
        }
        Ok(())
    }

    /// Item `id` of `subtype` as the invoker may view it, or not found.
    pub async fn viewable_item(&self, subtype: &Subtype, id: Uuid) -> Result<Entity> {
        items::viewable(self.ctx, self.invoker.principal(), subtype, id).await
    }

    /// One page of `query`, restricted in the database to what the invoker may view.
    pub async fn item_page(&self, query: EntityQuery) -> Result<Page<Entity>> {
        self.ctx
            .entity_access
            .query(self.invoker.principal(), query)
            .await
    }

    /// `found` (items of `subtype` the invoker may view) as it may see them, in `language`
    /// (its translation there when it may view one; `None`: the site's language), each with
    /// its stage.
    pub async fn presented_items(
        &self,
        subtype: &Subtype,
        found: Vec<Entity>,
        language: Option<&str>,
    ) -> Result<Vec<Value>> {
        presented(self.ctx, self.invoker, subtype, found, language).await
    }

    /// The item `text` names among `subtype`'s: its id, or `key:<key>` (`crate::keys::resolve`;
    /// what names nothing is not found).
    pub async fn item_id(&self, subtype: &Subtype, text: &str) -> Result<Uuid> {
        crate::keys::resolve(
            &self.ctx.db,
            subtype.entity_type.as_str(),
            subtype.name.as_str(),
            text,
        )
        .await
    }

    /// Whether the invoker may say when an item was created (`content.set_dates`).
    pub(crate) fn may_set_dates(&self) -> Result<()> {
        self.invoker
            .principal()
            .require(crate::content_files::SET_DATES)
    }

    /// Key `key` as the invoker may give it to item `item` of `subtype` (`None`: a new one):
    /// refused without the permission, malformed, or held by another item now or before.
    pub async fn key_for(
        &self,
        subtype: &Subtype,
        key: &str,
        item: Option<Uuid>,
    ) -> Result<corlith_core::Identifier> {
        key_for(self.ctx, self.invoker.principal(), subtype, key, item).await
    }

    /// Item `item`'s key, if it has one.
    pub async fn key_of(&self, item: Uuid) -> Result<Option<String>> {
        Ok(crate::keys::keys_of(&self.ctx.db, &[item])
            .await?
            .remove(&item))
    }

    /// Whether the invoker is the command line's operator.
    pub fn by_operator(&self) -> bool {
        self.invoker.actor().is_operator()
    }

    /// Whether key `key` of `subtype` is retired (no item has it, and one had it).
    pub async fn key_retired(&self, subtype: &Subtype, key: &str) -> Result<bool> {
        Ok(crate::keys::held(
            &self.ctx.db,
            subtype.entity_type.as_str(),
            subtype.name.as_str(),
            key,
        )
        .await?
            == crate::keys::Held::Retired)
    }

    /// Whether the invoker holds `permission` (its principal, narrowed to its scope).
    pub fn holds(&self, permission: &str) -> bool {
        self.invoker.principal().can(permission)
    }

    /// Whether `code` is a language of the site.
    pub async fn knows_language(&self, code: &str) -> Result<bool> {
        Ok(self
            .ctx
            .languages
            .settings()
            .await?
            .language(code)
            .is_some())
    }

    /// A new item as the invoker would save it (`crate::items::new_item`; nothing written).
    pub async fn new_item(
        &self,
        subtype: &Subtype,
        title: String,
        fields: serde_json::Map<String, Value>,
        published: bool,
    ) -> Result<Save> {
        items::new_item(
            self.ctx,
            self.invoker.principal(),
            subtype,
            title,
            fields,
            published,
        )
        .await
    }

    /// A change of an item as the invoker would save it (`crate::items::changed_item`; nothing
    /// written).
    pub async fn changed_item(
        &self,
        subtype: &Subtype,
        id: Uuid,
        expected: Option<Uuid>,
        title: Option<String>,
        fields: serde_json::Map<String, Value>,
    ) -> Result<Save> {
        items::changed_item(
            self.ctx,
            self.invoker.principal(),
            subtype,
            id,
            expected,
            title,
            fields,
        )
        .await
    }

    /// An item published or unpublished as the invoker would save it
    /// (`crate::items::published_item`; nothing written).
    pub async fn published_item(
        &self,
        subtype: &Subtype,
        id: Uuid,
        published: bool,
    ) -> Result<Save> {
        items::published_item(self.ctx, self.invoker.principal(), subtype, id, published).await
    }

    /// The item whose revision the invoker would restore (`crate::items::revertible`).
    pub async fn revertible(&self, subtype: &Subtype, id: Uuid, revision: Uuid) -> Result<Entity> {
        items::revertible(self.ctx, self.invoker.principal(), subtype, id, revision).await
    }

    /// Item `id` of `subtype`, as stored, if the invoker may view it (else not found) and remove
    /// it (else refused).
    pub async fn removable_item(&self, subtype: &Subtype, id: Uuid) -> Result<Entity> {
        items::changeable(
            self.ctx,
            self.invoker.principal(),
            subtype,
            id,
            crate::Operation::Delete,
        )
        .await
    }

    /// Item `id` of `subtype`, as stored, if the invoker may view and remove it, first of
    /// everything its deletion would remove and rewrite, nothing changed. What the invoker may
    /// not see is in it: only its number and kind may be told
    /// ([`describe_deletion`](Self::describe_deletion)). A refusal names no referrer.
    pub async fn removable_set(
        &self,
        subtype: &Subtype,
        id: Uuid,
    ) -> Result<corlith_entity::DeletionEffects> {
        self.removable_item(subtype, id).await?;
        self.ctx
            .entities
            .deletion_effects(id)
            .await
            .map_err(items::masked_deletion)
    }

    /// What the deletion of what `effects` lists is, told as the invoker may see it.
    pub(crate) async fn describe_deletion(
        &self,
        effects: &corlith_entity::DeletionEffects,
    ) -> Result<corlith_tools::Description> {
        crate::told::deleted(self.ctx, self.invoker.principal(), effects).await
    }

    /// What taking item `id` down is — `by` a stage move, its name and its note, or not —, told as
    /// the invoker may see it.
    pub(crate) async fn describe_unpublishing(
        &self,
        id: Uuid,
        by: Option<(&str, &str)>,
    ) -> Result<corlith_tools::Description> {
        let stored = self.told_item(id).await?;
        crate::told::unpublished(self.ctx, self.invoker.principal(), &stored, by).await
    }

    /// What giving item `id` the key `new` instead of `old` is, told as the invoker may see it.
    pub(crate) async fn describe_rekeying(
        &self,
        id: Uuid,
        old: Option<&str>,
        new: &str,
    ) -> Result<corlith_tools::Description> {
        let stored = self.told_item(id).await?;
        crate::told::rekeyed(self.ctx, self.invoker.principal(), &stored, old, new).await
    }

    /// What taking the link with key `id` out of `menu` is, told as the invoker may see it.
    pub(crate) async fn describe_unlinking(
        &self,
        menu: &Menu,
        id: &str,
    ) -> Result<corlith_tools::Description> {
        crate::told::unlinked(self.ctx, self.invoker.principal(), menu, id).await
    }

    /// Item `id` as stored, if the invoker may view it.
    async fn told_item(&self, id: Uuid) -> Result<Entity> {
        let principal = self.invoker.principal();
        self.ctx
            .entity_access
            .load(principal, id, crate::Operation::View)
            .await
            .map_err(items::hidden)?;
        self.ctx.entities.get_raw(id).await
    }

    /// The revisions of item `id` of `subtype` the invoker may see, newest first, for an invoker
    /// that may view and change it (the admin's and the web API's rule for an item's history),
    /// with the item as stored.
    pub async fn item_revisions(
        &self,
        subtype: &Subtype,
        id: Uuid,
    ) -> Result<(Entity, Vec<Revision>)> {
        let principal = self.invoker.principal();
        let stored =
            items::changeable(self.ctx, principal, subtype, id, crate::Operation::Update).await?;
        let mut revisions = self.ctx.entities.revisions(id).await?;
        let hidden = self
            .ctx
            .entity_access
            .hidden_revisions(principal, &stored, &revisions)
            .await?;
        revisions.retain(|revision| !hidden.contains(&revision.id));
        Ok((stored, revisions))
    }

    /// The usernames of accounts `ids` (who made an item's revisions: the web API's revision
    /// list names them to whoever may change the item).
    pub async fn usernames(&self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, String>> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        Ok(self
            .ctx
            .users
            .summaries(ids)
            .await?
            .into_iter()
            .map(|(id, summary)| (id, summary.username))
            .collect())
    }

    /// Every menu, as stored.
    pub async fn menus(&self) -> Result<Vec<Menu>> {
        self.ctx.paths.menus().await
    }

    /// Refused unless the invoker is the command line's operator: what follows reads past every
    /// view check, for the content file tools alone.
    fn operator_only(&self) -> Result<()> {
        operator_only(self.invoker)
    }

    /// Every current key of every item and term: (item, entity type, type, key), by type and
    /// key. The operator's only.
    pub async fn every_key(&self) -> Result<Vec<(Uuid, String, String, String)>> {
        self.operator_only()?;
        crate::keys::every_key(&self.ctx.db).await
    }

    /// Item `id` as stored, whoever may view it. The operator's only.
    pub async fn stored_item(&self, id: Uuid) -> Result<Entity> {
        self.operator_only()?;
        self.ctx.entities.get_raw(id).await
    }

    /// Item `id` as stored, and its latest version: the one a change builds on (for an item of
    /// a staged type with a version in review, that version; else the item itself), whoever may
    /// view it. The operator's only.
    pub async fn latest_item(&self, id: Uuid) -> Result<(Entity, Entity)> {
        self.operator_only()?;
        let stored = self.ctx.entities.get_raw(id).await?;
        let latest = self.ctx.entities.latest(&stored).await?;
        Ok((stored, latest))
    }

    /// What deleting item `id` would remove (the item, its translations and what `cascade`
    /// references remove with it) and rewrite (the items that lose a reference), nothing
    /// changed. The operator's only.
    pub async fn deletion_effects(&self, id: Uuid) -> Result<corlith_entity::DeletionEffects> {
        self.operator_only()?;
        self.ctx.entities.deletion_effects(id).await
    }

    /// Refused as a save of `fields` would be, values naming items still to be made under
    /// stand-in ids (`crate::items::coming`; nothing written).
    pub async fn coming_fields(
        &self,
        subtype: &Subtype,
        stored: Option<&Entity>,
        fields: serde_json::Map<String, Value>,
    ) -> Result<()> {
        items::coming(self.ctx, self.invoker.principal(), subtype, stored, fields).await
    }

    /// How many items of `subtype` (originals) the invoker may view.
    pub async fn item_count(&self, subtype: &Subtype) -> Result<u64> {
        let query = EntityQuery::new(subtype.entity_type.clone())
            .subtype(subtype.name.clone())
            .limit(1);
        Ok(self
            .ctx
            .entity_access
            .query(self.invoker.principal(), query)
            .await?
            .total)
    }

    /// The item of `entity_type` / `type_name` that holds key `key` now, if one does. The
    /// operator's only: it answers for items whatever their view.
    pub async fn item_by_key(
        &self,
        entity_type: &str,
        type_name: &str,
        key: &str,
    ) -> Result<Option<Uuid>> {
        self.operator_only()?;
        held_by(self.ctx, entity_type, type_name, key).await
    }

    /// What key `key` of `subtype` is now. The operator's only.
    pub(crate) async fn key_holder(
        &self,
        subtype: &Subtype,
        key: &str,
    ) -> Result<crate::keys::Held> {
        self.operator_only()?;
        crate::keys::held(
            &self.ctx.db,
            subtype.entity_type.as_str(),
            subtype.name.as_str(),
            key,
        )
        .await
    }

    /// Whether items of `subtype` move through review stages.
    pub async fn staged(&self, subtype: &Subtype) -> Result<bool> {
        Ok(self
            .ctx
            .entity_access
            .staged_type(&subtype.entity_type, &subtype.name)
            .await?
            .is_some())
    }

    /// The stage the latest version of `stored` is in, when its type has stages.
    pub(crate) async fn latest_stage(&self, stored: &Entity) -> Result<Option<String>> {
        let stages = self.ctx.entity_access.staged_item(stored).await?;
        Ok(stages.and_then(|stages| crate::stages::items::latest_stage(&stages, stored)))
    }

    /// Move `request` on `version` of item `id` of `subtype`, refused as making it would be
    /// ([`crate::EntityAccess::check_move`]; nothing written).
    pub(crate) async fn stage_step(
        &self,
        subtype: &Subtype,
        id: Uuid,
        version: Version,
        request: &MoveRequest,
    ) -> Result<crate::stages::items::Step> {
        let principal = self.invoker.principal();
        items::changeable(self.ctx, principal, subtype, id, crate::Operation::Update).await?;
        self.ctx
            .entity_access
            .check_move(principal, id, version, request)
            .await
    }

    /// The translation of item `id` of `subtype` into `language` (its id), or
    /// [`crate::access::unseen`]: whether the invoker may do anything with it is decided where it
    /// is used, with the same answer.
    pub(crate) async fn version_in(
        &self,
        subtype: &Subtype,
        id: Uuid,
        language: &str,
    ) -> Result<Uuid> {
        let original = match self.ctx.entities.get_raw(id).await {
            Ok(original) => original,
            Err(Error::NotFound(_)) => return Err(crate::access::unseen()),
            Err(error) => return Err(error),
        };
        crate::language::translation::translation_in(self.ctx, &original, language)
            .await?
            .filter(|found| found.subtype == subtype.name)
            .map(|found| found.id)
            .ok_or_else(crate::access::unseen)
    }

    /// The live links that share a preview of item or translation `id` of `subtype`, for an
    /// invoker that may share it ([`crate::editorial::share::list`]).
    pub(crate) async fn preview_links(
        &self,
        subtype: &Subtype,
        id: Uuid,
    ) -> Result<Vec<crate::editorial::share::Link>> {
        let principal = self.invoker.principal();
        crate::editorial::share::list(self.ctx, principal, &subtype.entity_type, id).await
    }

    /// How many days a link to item or translation `id` of `subtype` would last, refused as
    /// making it would be ([`crate::editorial::share::check`]; nothing written).
    pub(crate) async fn shareable_for(
        &self,
        subtype: &Subtype,
        id: Uuid,
        days: Option<i64>,
    ) -> Result<i64> {
        let principal = self.invoker.principal();
        crate::editorial::share::check(self.ctx, principal, &subtype.entity_type, id, days)
            .await
            .map(|(_, days)| days)
    }

    /// How an item of `subtype` (`stored`; `None`: one still to be made) gets to the stage its file
    /// says ([`crate::stages::items::route`]); refused when the type has no stages here.
    pub(crate) async fn stage_route(
        &self,
        subtype: &Subtype,
        stored: Option<&Entity>,
        changes: bool,
        wanted: (&str, bool),
    ) -> Result<crate::stages::items::Route> {
        let stages = self
            .ctx
            .entity_access
            .staged_type(&subtype.entity_type, &subtype.name)
            .await?
            .ok_or_else(|| {
                corlith_core::Error::invalid(
                    "stage",
                    corlith_core::Text::plain("this type has no review stages on this site"),
                )
            })?;
        crate::stages::items::route(&stages, self.invoker.principal(), stored, changes, wanted)
    }

    /// The address somebody typed for the item `item` (its entity type, its id, and the language
    /// of its translation or `und`), if one did. The operator's only.
    pub(crate) async fn typed_address(&self, item: (&str, Uuid, &str)) -> Result<Option<String>> {
        self.operator_only()?;
        let (entity_type, id, slot) = item;
        if !self.ctx.paths.routed().contains(entity_type) {
            return Ok(None);
        }
        let alias = self
            .ctx
            .paths
            .store()
            .alias_of(entity_type, id, slot)
            .await?;
        Ok(alias.filter(|alias| alias.manual).map(|alias| alias.path))
    }

    /// `wanted` as the address the invoker would give `item` (`None`: one still to be made) in
    /// `slot`: its type has addresses, the invoker administers them (`paths.administer`), and the
    /// path is one an item may have and nothing else has.
    pub(crate) async fn address_for(
        &self,
        (entity_type, item, slot): (&str, Option<Uuid>, &str),
        wanted: &str,
    ) -> Result<String> {
        if !self.ctx.paths.routed().contains(entity_type) {
            return Err(corlith_core::Error::invalid(
                "address",
                corlith_core::Text::plain("items of this type have no address"),
            ));
        }
        self.invoker
            .principal()
            .require(crate::paths::PATHS_ADMINISTER)?;
        let path = crate::paths::check_address(self.ctx, wanted, "address").await?;
        let item = item.unwrap_or_else(Uuid::now_v7);
        crate::paths::address_fits(self.ctx, (entity_type, item, slot), &path).await?;
        Ok(path)
    }

    /// Every translation of `original` as stored, by language. The operator's only.
    pub(crate) async fn translations(&self, original: &Entity) -> Result<BTreeMap<String, Entity>> {
        self.operator_only()?;
        Ok(
            crate::language::translation::translations_of(self.ctx, original)
                .await?
                .into_iter()
                .map(|translation| (translation.language.clone(), translation))
                .collect(),
        )
    }

    /// A translation into `language`, not yet made, of item `original` of `subtype` (`None`: one
    /// still to be made): refused as adding it would be, for the language and for who adds it.
    pub(crate) async fn unsaved_translation(
        &self,
        subtype: &Subtype,
        original: Option<&Entity>,
        language: &str,
    ) -> Result<Entity> {
        use crate::language::translation::original_language;
        let settings = self.ctx.languages.settings().await?;
        let refused = |why| Err(corlith_core::Error::invalid("language", why));
        if settings.language(language).is_none() {
            return refused(corlith_core::msg!("kernel-language-not-a-site-language"));
        }
        let written_in = original.map_or_else(
            || settings.default.clone(),
            |original| original_language(original, &settings),
        );
        if written_in == language {
            return refused(corlith_core::msg!("kernel-language-is-original"));
        }
        let principal = self.invoker.principal();
        let mut unsaved = crate::display::unsaved_item(subtype, principal);
        language.clone_into(&mut unsaved.language);
        if let Some(original) = original {
            self.ctx
                .entity_access
                .authorize_translation(principal, original, language)
                .await?;
            unsaved.translation_of = Some(original.id);
            unsaved.owner_id = original.owner_id;
        }
        Ok(unsaved)
    }

    /// The new translation `unsaved` as the invoker would save it
    /// (`crate::items::new_translation`; nothing written).
    pub(crate) async fn new_translation(
        &self,
        subtype: &Subtype,
        unsaved: &Entity,
        title: String,
        fields: serde_json::Map<String, Value>,
        published: bool,
    ) -> Result<Save> {
        items::new_translation(
            self.ctx,
            self.invoker.principal(),
            subtype,
            unsaved,
            title,
            fields,
            published,
        )
        .await
    }

    /// A change of translation `id` as the invoker would save it, publishing it when `publish`:
    /// decided as its editor's is (nothing written).
    pub(crate) async fn changed_translation(
        &self,
        subtype: &Subtype,
        id: Uuid,
        expected: Uuid,
        title: String,
        fields: serde_json::Map<String, Value>,
        publish: bool,
    ) -> Result<Save> {
        changed_translation(
            self.ctx,
            self.invoker.principal(),
            subtype,
            (id, expected),
            (title, fields, publish),
        )
        .await
    }

    /// Menu `name`, as stored (not found if there is none).
    pub async fn menu(&self, name: &str) -> Result<Menu> {
        self.ctx.paths.menu(name).await
    }

    /// The menu that `name` and `label` would make, refused as making it would be.
    pub async fn new_menu(&self, name: &str, label: &str) -> Result<Menu> {
        crate::paths::new_menu(&self.ctx.paths.menus().await?, name, label)
    }
}

/// A change of translation `id` over its latest version `expected`: its title, its fields, and
/// whether it is published too. Its own id is no item's: the access to it is decided as its
/// editor's is.
async fn changed_translation(
    ctx: &AppContext,
    principal: &corlith_auth::Principal,
    subtype: &Subtype,
    (id, expected): (Uuid, Uuid),
    (title, fields, publish): (String, serde_json::Map<String, Value>, bool),
) -> Result<Save> {
    let stored = ctx
        .entity_access
        .load(principal, id, crate::Operation::Update)
        .await?;
    if !stored.is_translation() {
        return Err(corlith_core::Error::not_found("translation"));
    }
    let staged = ctx.entity_access.staged_item(&stored).await?.is_some();
    let mut save = Box::pin(items::changed_version(
        ctx,
        principal,
        subtype,
        stored,
        Some(expected),
        Some(title),
        fields,
    ))
    .await?;
    if publish && !save.edit.published {
        if staged {
            return Err(corlith_core::Error::invalid(
                "published",
                crate::stages::needs_a_move(),
            ));
        }
        save.edit.published = true;
        save.changes.push("published".to_owned());
    }
    Ok(save)
}

/// Content types and listings, for the tools that make them.
impl Reads<'_> {
    /// Type `name` of entity type `entity_type` as stored, every field of it: for whoever
    /// administers the structure.
    pub async fn stored_type(&self, entity_type: &str, name: &str) -> Result<Subtype> {
        self.require(STRUCTURE_ADMINISTER).await?;
        let name = corlith_core::Identifier::new(name.trim())
            .map_err(|_| Error::not_found("content type"))?;
        self.ctx
            .subtypes
            .get(&corlith_core::Identifier::new(entity_type)?, &name)
            .await
    }

    /// Refused unless `subtype` could be stored as a new type.
    pub async fn new_type_fits(&self, subtype: &Subtype) -> Result<()> {
        self.require(STRUCTURE_ADMINISTER).await?;
        self.ctx.subtypes.check(subtype, None)?;
        let types = self.ctx.subtypes.list(&subtype.entity_type).await?;
        if types.iter().any(|known| known.name == subtype.name) {
            return Err(Error::conflict(format!(
                "a type `{}` exists already",
                subtype.name
            )));
        }
        Ok(())
    }

    /// Refused unless the stored type `before` could become `after`.
    pub fn changed_type_fits(&self, before: &Subtype, after: &Subtype) -> Result<()> {
        self.ctx.subtypes.check(after, Some(before))
    }

    /// How many items of the stored type `subtype`, translations among them and whoever may view
    /// them, hold a value of `field`: a number, for whoever administers the structure.
    pub async fn values_held(
        &self,
        subtype: &Subtype,
        field: &corlith_core::Identifier,
    ) -> Result<u64> {
        self.require(STRUCTURE_ADMINISTER).await?;
        self.ctx.subtypes.holding(subtype, field).await
    }

    /// Refused as the gate refuses to remove `field` while a plugin that restricts `subtype` runs;
    /// otherwise what it warns of.
    pub async fn field_can_go(
        &self,
        subtype: &Subtype,
        field: &corlith_core::Identifier,
    ) -> Result<Vec<String>> {
        self.require(STRUCTURE_ADMINISTER).await?;
        self.ctx
            .plugins
            .refuse_while_bound(
                &subtype.entity_type,
                &subtype.name,
                &format!("deleting the field `{field}` of"),
            )
            .await
    }

    /// How many listings would no longer be sound were the stored type of its name to become `after`.
    pub async fn listings_broken_by(&self, after: &Subtype) -> Result<usize> {
        // Of every type a listing may cover or look at through a reference.
        let mut types = Vec::new();
        for entity_type in crate::listings::LISTED_TYPES {
            types.extend(
                self.ctx
                    .subtypes
                    .list(&Identifier::new(entity_type)?)
                    .await?,
            );
        }
        let same = |one: &Subtype| one.name == after.name && one.entity_type == after.entity_type;
        let changed: Vec<Subtype> = types
            .iter()
            .map(|one| if same(one) { after } else { one })
            .cloned()
            .collect();
        Ok(self
            .listings()
            .await?
            .iter()
            .filter(|listing| {
                listing.problems_against(&types).is_empty()
                    && !listing.problems_against(&changed).is_empty()
            })
            .count())
    }

    /// Listing `name`, as stored.
    pub async fn listing(&self, name: &str) -> Result<corlith_listing::Listing> {
        crate::listings::get(self.ctx, name.trim()).await
    }

    /// Refused unless `listing`, which is stored, could be stored as it is here.
    pub async fn changed_listing_fits(&self, listing: &corlith_listing::Listing) -> Result<()> {
        crate::listings::check_site(self.ctx, listing, &self.listings().await?)
            .await?
            .into_result()
    }

    /// Every listing, as stored.
    pub async fn listings(&self) -> Result<Vec<corlith_listing::Listing>> {
        crate::listings::stored(self.ctx).await
    }

    /// Refused unless `listing` could be stored as a new one: every check of the save, against
    /// the site as it is now.
    pub async fn new_listing_fits(&self, listing: &corlith_listing::Listing) -> Result<()> {
        let others = self.listings().await?;
        if others.iter().any(|other| other.name == listing.name) {
            return Err(Error::invalid(
                "name",
                corlith_core::msg!("kernel-listings-name-used"),
            ));
        }
        crate::listings::check_site(self.ctx, listing, &others)
            .await?
            .into_result()
    }
}

impl Writes<'_> {
    /// Store a new content type through the gate (`structure.administer`), recorded as
    /// `subtype.create`.
    pub async fn create_type(&self, subtype: Subtype) -> Result<Subtype> {
        self.ctx
            .entity_access
            .create_subtype(self.invoker.actor(), subtype)
            .await
    }

    /// Replace the type `base` by `after` through the gate, recorded as `subtype.update`: a
    /// conflict when the stored type is no longer `base`.
    pub async fn change_type(&self, base: &Subtype, after: Subtype) -> Result<Subtype> {
        self.ctx
            .entity_access
            .update_subtype_over(self.invoker.actor(), base, after)
            .await
    }

    /// Store a new listing through the gate (`listings.administer`), recorded as
    /// `listing.update`.
    pub async fn create_listing(
        &self,
        listing: corlith_listing::Listing,
    ) -> Result<corlith_listing::Listing> {
        crate::listings::save(self.ctx, self.invoker.actor(), listing, true).await
    }

    /// Replace the listing `base` by `after` through the gate, recorded as `listing.update`: a
    /// conflict when the stored listing is no longer `base`.
    pub async fn change_listing(
        &self,
        base: &corlith_listing::Listing,
        after: corlith_listing::Listing,
    ) -> Result<corlith_listing::Listing> {
        crate::listings::save_over(self.ctx, self.invoker.actor(), base, after).await
    }

    /// Delete the listing `base` through the gate, recorded as `listing.delete`: a conflict when
    /// the stored listing is no longer `base`.
    pub async fn delete_listing(&self, base: &corlith_listing::Listing) -> Result<()> {
        crate::listings::delete_over(self.ctx, self.invoker.actor(), base).await
    }
}

/// What [`Reads::renditions_in_force`] answers.
#[derive(Debug)]
pub struct RenditionsInForce {
    pub renditions: Vec<ImageRendition>,
    pub uses: BTreeMap<String, Vec<crate::renditions::Use>>,
    pub fixed: bool,
}

/// The library's files, for the tool that lists them.
impl Reads<'_> {
    /// A page of the library as the invoker sees it there: every file for whoever administers
    /// media, otherwise their own; and how many there are. Less when a model is told
    /// ([`Invoker::telling_a_model`]).
    pub async fn library(&self, offset: u64) -> Result<(Vec<crate::media::LibraryFile>, u64)> {
        let (media, principal) = (&self.ctx.media, self.invoker.principal());
        match self.invoker.model {
            None => media.library(principal, offset).await,
            Some(super::ToldModel { private_files }) => {
                media
                    .library_for_a_model(principal, private_files, offset)
                    .await
            }
        }
    }
}

/// The accounts, what the site keeps for itself, its records and its wording.
impl Reads<'_> {
    /// Make `change` as the invoker in the gate's own transaction and roll it back: the refusal
    /// the real change would meet, and nothing kept (a tool's `Preview::rehearse`).
    pub(crate) async fn rehearse_change(&self, change: Change<'_>) -> Result<()> {
        accounts::rehearse(self.ctx, self.invoker.actor(), change).await
    }

    /// The site's agents, and whether all of them are paused. Not for an agent.
    pub async fn agents(&self) -> Result<(Vec<agents::Agent>, bool)> {
        agents::may_read(self.invoker.actor(), None)?;
        Ok((
            agents::list(self.ctx).await?,
            agents::all_paused(self.ctx).await?,
        ))
    }

    /// The agent named `name`, a deleted one included. An agent finds itself; any other name,
    /// taken or not, is refused it alike.
    pub async fn agent(&self, name: &str) -> Result<Option<agents::Agent>> {
        let found = agents::named(self.ctx, name).await?;
        agents::may_read(self.invoker.actor(), found.as_ref().map(|agent| agent.id))?;
        Ok(found)
    }

    /// The names of the agents `ids` (who made an item's revisions).
    pub async fn agent_names(&self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, String>> {
        agents::names(self.ctx, ids).await
    }

    /// What agent `id` used of its budgets, and its tokens without their secrets. An agent reads
    /// its own.
    pub async fn agent_facts(&self, id: Uuid) -> Result<agents::Facts> {
        agents::may_read(self.invoker.actor(), Some(id))?;
        agents::facts(self.ctx, id).await
    }

    /// What the settings let each model provider receive: that of `[ai]` itself, and the named
    /// ones. Not for an agent.
    pub fn data_policies(&self) -> Result<(agents::DataPolicy, Vec<agents::DataPolicy>)> {
        agents::may_read(self.invoker.actor(), None)?;
        Ok(agents::data_policies(self.ctx))
    }

    /// Whose e-mail addresses the invoker may see: the rule the web API has too.
    fn addresses(&self) -> accounts::Addresses {
        accounts::addresses_for(self.invoker.actor(), self.invoker.principal())
    }

    /// `user`'s e-mail address, if the invoker may see it.
    pub fn address_of(&self, user: &User) -> Option<String> {
        let seen = self.addresses().of(user.id, &user.email);
        seen.map(str::to_owned)
    }

    /// One page of the accounts `query` selects, each with its roles, and how many match. A
    /// search looks into addresses, so it is refused whoever may not see them.
    pub async fn accounts(&self, query: &UserQuery) -> Result<(Vec<(User, Vec<String>)>, i64)> {
        if query
            .search
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty())
        {
            self.addresses().may_search()?;
        }
        let page = self.ctx.users.list(query).await?;
        let ids: Vec<Uuid> = page.users.iter().map(|user| user.id).collect();
        let mut roles = self.ctx.users.roles_of_many(&ids).await?;
        let accounts = page
            .users
            .into_iter()
            .map(|user| {
                let roles = roles.remove(&user.id).unwrap_or_default();
                (user, roles)
            })
            .collect();
        Ok((accounts, page.total))
    }

    /// What is known of account `id` beside its row; how it signs in only for who administers
    /// accounts, as the pages of accounts show it (sixty-eighth review BI1).
    pub async fn account_facts(&self, id: Uuid) -> Result<AccountFacts> {
        let users = &self.ctx.users;
        let sign_in = match self.require(governance::USER_ADMINISTER).await {
            Ok(()) => Some(SignInFacts {
                confirmed_at: users.email_verified_at(id).await?,
                two_step: users.two_step_status(id).await?.enrolled(),
                two_step_required: users.two_step_required(id).await?,
            }),
            Err(Error::AccessDenied(_)) => None,
            Err(error) => return Err(error),
        };
        Ok(AccountFacts {
            roles: users.roles_of(id).await?,
            sign_in,
        })
    }

    /// The sessions account `id` is signed in on: the key each is stored under (which is no
    /// credential), and until when it lasts unless it is used; and whether every session of the
    /// site was looked at, which are too many to look at beyond a bound. For whom may end them
    /// ([`accounts::may_see_sessions`]): the same permission and takeover rule.
    pub async fn account_sessions(&self, id: Uuid) -> Result<(Vec<(String, DateTime<Utc>)>, bool)> {
        accounts::may_see_sessions(self.ctx, self.invoker.actor(), id).await?;
        let (sessions, complete) =
            crate::principal::sessions_of(self.ctx, id, crate::principal::MOST_SESSIONS).await?;
        let sessions = sessions
            .into_iter()
            .map(|session| (session.key, session.expires_at))
            .collect();
        Ok((sessions, complete))
    }

    /// The keys of `namespace` of the site's own store that may be read by hand
    /// ([`crate::state`]). The operator's only.
    pub async fn state_keys(&self, namespace: &str) -> Result<Vec<String>> {
        self.operator_only()?;
        crate::state::keys(self.ctx, namespace).await
    }

    /// What the site's own store holds under `key` of `namespace`, if it may be read by hand. The
    /// operator's only.
    pub async fn state_entry(&self, namespace: &str, key: &str) -> Result<Option<Value>> {
        self.operator_only()?;
        crate::state::get(self.ctx, namespace, key).await
    }

    /// One page of the application log.
    pub async fn application_log(&self, query: &EventQuery) -> Result<EventPage> {
        self.require(EVENTS_VIEW).await?;
        self.ctx.events.list(query).await
    }

    /// Record `id` of the application log.
    pub async fn application_record(&self, id: Uuid) -> Result<StoredEvent> {
        self.require(EVENTS_VIEW).await?;
        self.ctx
            .events
            .get(id)
            .await?
            .ok_or_else(|| Error::not_found("log record"))
    }

    /// One page of the audit log as the invoker may see it.
    pub async fn audit_page(&self, query: &AuditQuery) -> Result<AuditPage> {
        self.require(AUDIT_VIEW).await?;
        governance::audit_log_for(self.ctx, self.invoker.principal(), query).await
    }

    /// Record `id` of the audit log as the invoker may see it.
    pub async fn audit_record(&self, id: Uuid) -> Result<AuditEntry> {
        self.require(AUDIT_VIEW).await?;
        governance::audit_entry_for(self.ctx, self.invoker.principal(), id).await
    }

    /// What undoing record `id` of the audit log would do, as things stand.
    pub(crate) async fn undoable(&self, id: Uuid) -> Result<undo::Undo> {
        undo::look(self.ctx, self.invoker, id).await
    }

    /// Make the checks of the undo `found`, keeping nothing.
    pub(crate) async fn rehearse_undo(&self, found: &undo::Undo) -> Result<()> {
        undo::rehearse(self.ctx, self.invoker, found.change()?).await
    }

    /// Whether API tokens may ask a person for what they may not run.
    pub(crate) async fn takes_requests(&self) -> Result<bool> {
        approvals::enabled(self.ctx).await
    }

    /// The call the invoker, a token's, would ask for, planned as the invoker.
    pub(crate) async fn considered_request(
        &self,
        tool: &str,
        input: Value,
        reason: &str,
    ) -> Result<approvals::Asked> {
        approvals::consider(self.ctx, self.invoker, tool, input, reason).await
    }

    /// What the invoker, a token's, asked for.
    pub(crate) async fn own_requests(&self) -> Result<Vec<approvals::Request>> {
        approvals::own(self.ctx, self.invoker.actor()).await
    }

    /// The requests that wait, or every one kept, without their text.
    pub(crate) async fn requests(&self, all: bool) -> Result<Vec<approvals::Shown>> {
        approvals::list(self.ctx, self.invoker.actor(), all).await
    }

    /// Request `id` as the invoker, a person who may decide, may see it.
    pub(crate) async fn request(&self, id: Uuid) -> Result<approvals::Shown> {
        approvals::show(self.ctx, self.invoker, id).await
    }

    /// Request `id`, if the invoker may decide it and nobody has.
    pub(crate) async fn undecided_request(&self, id: Uuid) -> Result<approvals::Request> {
        approvals::undecided(self.ctx, self.invoker.actor(), id).await
    }

    /// The renditions in force, where each is named, and whether the server's settings decide
    /// them alone.
    pub async fn renditions_in_force(&self) -> Result<RenditionsInForce> {
        self.require(crate::media::MEDIA_ADMINISTER).await?;
        let site = self.ctx.media.site_renditions();
        Ok(RenditionsInForce {
            // From the database, as the uses: a plan writes nothing, no cache either.
            renditions: site.stored().await?.to_vec(),
            uses: crate::renditions::uses(self.ctx).await?,
            fixed: site.fixed(),
        })
    }

    /// Rendition `name`, as stored.
    pub async fn rendition(&self, name: &str) -> Result<ImageRendition> {
        self.require(crate::media::MEDIA_ADMINISTER).await?;
        crate::renditions::get(self.ctx, name.trim()).await
    }

    /// Refused unless `change` could be made to the site as it is now.
    pub async fn rendition_change_fits(&self, change: crate::renditions::Change) -> Result<()> {
        self.require(crate::media::MEDIA_ADMINISTER).await?;
        crate::renditions::check(self.ctx, change).await
    }

    /// How many made renditions of images are kept, of `rendition` or of every one.
    pub async fn renditions_made(&self, rendition: Option<&str>) -> Result<u64> {
        self.ctx.media.made_renditions(rendition).await
    }

    /// How many images there are, and how many of their renditions are not made yet.
    pub async fn renditions_missing(
        &self,
        rendition: Option<&str>,
    ) -> Result<crate::media::RenditionsToMake> {
        self.ctx
            .media
            .build_renditions(self.ctx, rendition, false)
            .await
    }

    /// The site's languages: code and name.
    pub async fn languages(&self) -> Result<Vec<(String, String)>> {
        Ok(self
            .ctx
            .languages
            .settings()
            .await?
            .languages
            .into_iter()
            .map(|language| (language.code, language.name))
            .collect())
    }

    /// The interface's wording in language `code` of the site.
    pub async fn wording(&self, code: &str) -> Result<exchange::Wording> {
        exchange::wording(self.ctx, code).await
    }

    /// `subtype` as the invoker may write in it ([`crate::describe`]).
    pub async fn described_type(&self, subtype: &Subtype) -> Result<DescribedType> {
        crate::describe::describe(self.ctx, self.invoker.principal(), subtype).await
    }

    /// The values of the `number`th sample item of `subtype` ([`crate::describe::sample`]).
    pub async fn sample_values(
        &self,
        subtype: &Subtype,
        number: usize,
    ) -> Result<serde_json::Map<String, Value>> {
        crate::describe::sample(self.ctx, self.invoker.principal(), subtype, number).await
    }

    /// Whether the site runs in production.
    pub fn in_production(&self) -> bool {
        self.ctx.settings.app.environment == corlith_core::Environment::Production
    }
}

/// What is known of an account beside its row ([`Reads::account_facts`]).
#[derive(Debug, Clone)]
pub struct AccountFacts {
    pub roles: Vec<String>,
    /// None for an invoker who does not administer accounts.
    pub sign_in: Option<SignInFacts>,
}

/// How an account signs in: which accounts have no second step is not for everyone who may see
/// the list of accounts.
#[derive(Debug, Clone)]
pub struct SignInFacts {
    /// When its address was confirmed.
    pub confirmed_at: Option<DateTime<Utc>>,
    /// Whether it uses two-step sign-in.
    pub two_step: bool,
    /// Whether a role of it requires that.
    pub two_step_required: bool,
}

/// Refused unless `invoker` is the command line's operator.
fn operator_only(invoker: &Invoker) -> Result<()> {
    if invoker.actor().is_operator() {
        Ok(())
    } else {
        Err(Error::access_denied(
            "only the site's operator reads every item",
        ))
    }
}

/// Refused unless the invoker may roll an import back: the operator, or a person signed in — no
/// token, job or schedule — who may administer imports now, through a session whose credentials
/// are good still. The invoker as its account stands now.
async fn may_undo(ctx: &AppContext, invoker: &Invoker) -> Result<Invoker> {
    if !corlith_tools::Invoker::person_present(invoker) {
        return Err(Error::access_denied(
            "only the site's operator or a person signed in rolls an import back",
        ));
    }
    let standing = if invoker.actor().is_operator() {
        invoker.clone()
    } else {
        let now = invoker.account_now(ctx).await?;
        if !now.is_authenticated() {
            return Err(Error::access_denied(
                "the account may not sign in any more, or its sessions were ended",
            ));
        }
        invoker.standing_as(now)
    };
    governance::require_now(ctx, invoker.actor(), crate::imports::IMPORT_ADMINISTER).await?;
    Ok(standing)
}

/// The item of `entity_type` / `type_name` that holds key `key` now, if one does.
async fn held_by(
    ctx: &AppContext,
    entity_type: &str,
    type_name: &str,
    key: &str,
) -> Result<Option<Uuid>> {
    Ok(
        match crate::keys::held(&ctx.db, entity_type, type_name, key).await? {
            crate::keys::Held::By(id) => Some(id),
            crate::keys::Held::Free | crate::keys::Held::Retired => None,
        },
    )
}

/// Every type of `entity_type` `invoker` may see, each with only the fields it may see on a new
/// item of the type.
async fn visible_types(
    ctx: &AppContext,
    invoker: &Invoker,
    entity_type: &str,
) -> Result<Vec<Subtype>> {
    let principal = invoker.principal();
    let mut out = Vec::new();
    for mut subtype in ctx
        .subtypes
        .list(&corlith_core::Identifier::new(entity_type)?)
        .await?
    {
        if !items::type_visible(principal, &subtype) {
            continue;
        }
        let unsaved = crate::display::unsaved_item(&subtype, principal);
        let visible = ctx
            .display
            .visible_fields(principal, &unsaved, &subtype)
            .await?;
        subtype
            .fields
            .retain(|field| visible.contains(field.name.as_str()));
        out.push(subtype);
    }
    Ok(out)
}

/// `found` as `invoker` may see it (`crate::items::present`), in `language`, each with the name
/// of its current stage (`stage`; `null` for a type without stages).
async fn presented(
    ctx: &AppContext,
    invoker: &Invoker,
    subtype: &Subtype,
    found: Vec<Entity>,
    language: Option<&str>,
) -> Result<Vec<Value>> {
    let principal = invoker.principal();
    let shown = crate::language::translation::localize_in(ctx, principal, found, language).await?;
    let (mut values, _) =
        items::present(ctx, principal, &items::one_subtype(subtype), &shown, None).await?;
    let ids: Vec<Uuid> = shown.iter().map(|item| item.id).collect();
    let keys = crate::keys::keys_of(&ctx.db, &ids).await?;
    for value in &mut values {
        let id = value
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| Uuid::try_parse(id).ok())
            .ok_or_else(|| Error::internal("a presented item without its id"))?;
        let stored = ctx.entities.get_raw(id).await?;
        let stage = ctx
            .entity_access
            .item_stage(principal, &stored)
            .await?
            .map(|stage| stage.stage.name.to_string());
        if let Value::Object(map) = value {
            map.insert("stage".to_owned(), json!(stage));
            map.insert("key".to_owned(), json!(keys.get(&id)));
        }
    }
    Ok(values)
}

/// Key `key` for item `item` of `subtype` (`None`: a new one), as `principal` may give it: its own
/// permission ([`crate::keys::SET_KEYS`]; forty-first review, keys (a)), the key's form, and
/// free — or the item's already.
async fn key_for(
    ctx: &AppContext,
    principal: &corlith_auth::Principal,
    subtype: &Subtype,
    key: &str,
    item: Option<Uuid>,
) -> Result<corlith_core::Identifier> {
    if !principal.can(crate::keys::SET_KEYS) {
        return Err(Error::access_denied(
            corlith_core::Text::from(corlith_core::msg!("kernel-keys-permission")).current(),
        ));
    }
    let key = crate::keys::parse(key, "key")?;
    crate::keys::check_free(
        ctx,
        principal,
        subtype.entity_type.as_str(),
        subtype.name.as_str(),
        key.as_str(),
        item,
    )
    .await?;
    Ok(key)
}

/// The key `key` item `id` of `subtype` is to have, as [`key_for`] allows it, noted among `save`'s
/// changes when it changes (`None` when the item has it already). Replacing a key the item has
/// retires that key for ever, so it is allowed only when `replacing` — the destructive tools
/// `content.rekey` and `term.rekey` — and refused to a change that may only give a first key
/// (forty-third review AJ3).
async fn key_change(
    ctx: &AppContext,
    principal: &corlith_auth::Principal,
    (subtype, id): (&Subtype, Uuid),
    key: &str,
    replacing: bool,
    save: &mut Save,
) -> Result<Option<corlith_core::Identifier>> {
    let key = key_for(ctx, principal, subtype, key, Some(id)).await?;
    let current = crate::keys::keys_of(&ctx.db, &[id]).await?;
    match current.get(&id) {
        Some(held) if held == key.as_str() => return Ok(None),
        Some(_) if !replacing => {
            return Err(Error::invalid(
                "set_key",
                corlith_core::msg!("kernel-keys-replace-needs-rekey"),
            ));
        }
        _ => {}
    }
    save.changes.push("key".to_owned());
    Ok(Some(key))
}

/// The account a content write acts as, once it is known to be allowed to write at all: an
/// invoker bound to reading (a plan, a tool declared `read`) writes nothing, here as through
/// the gate (its bound actor is refused).
fn author(invoker: &Invoker) -> Result<&Actor> {
    let actor = invoker.actor();
    actor.refuse_read_only()?;
    Ok(actor)
}

/// A commit's handle on the site: every write acts as the commit's bound invoker through the
/// authority gate, which checks it again under its lock and records it. A tool declared `read`
/// is handed one too, and every write of it is refused by the gate (its invoker is bound to
/// reading).
pub struct Writes<'a> {
    ctx: &'a AppContext,
    invoker: &'a Invoker,
}

impl std::fmt::Debug for Writes<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Writes")
            .field("invoker", self.invoker)
            .finish_non_exhaustive()
    }
}

impl Writes<'_> {
    /// Refused unless the invoker is the command line's operator.
    fn operator_only(&self) -> Result<()> {
        operator_only(self.invoker)
    }

    /// Clear every cache on every instance, recorded as `cache.clear` with `summary`.
    pub async fn clear_caches(&self, summary: Value) -> Result<()> {
        let ctx = self.ctx;
        governance::run_cache_action(
            ctx,
            self.invoker.actor(),
            CACHE_CLEAR,
            "all",
            summary,
            || crate::pages::clear_all(&ctx.cache),
            |()| json!({}),
        )
        .await
    }

    /// Forget what is cached under `tags`, on every instance, recorded as `cache.invalidate`.
    pub async fn invalidate_tags(&self, tags: &[corlith_cache::Tag]) -> Result<()> {
        let ctx = self.ctx;
        let names: Vec<String> = tags.iter().map(ToString::to_string).collect();
        governance::run_cache_action(
            ctx,
            self.invoker.actor(),
            governance::actions::CACHE_INVALIDATE,
            "tags",
            json!({ "tags": names }),
            || ctx.cache.invalidate_tags(tags),
            |()| json!({}),
        )
        .await
    }

    /// Render what visitors ask for most into the caches ([`crate::deploy::warm`]), recorded as
    /// `cache.warm`.
    pub async fn warm_caches(&self) -> Result<crate::deploy::Warmed> {
        let ctx = self.ctx;
        governance::run_cache_action(
            ctx,
            self.invoker.actor(),
            governance::actions::CACHE_WARM,
            "pages",
            json!({}),
            || async { Ok(crate::deploy::warm(ctx).await) },
            |warmed| json!({ "pages": warmed.pages, "problems": warmed.problems.len() }),
        )
        .await
    }

    /// Turn maintenance on through the gate, or change its `Retry-After`.
    pub async fn turn_maintenance_on(
        &self,
        retry_after: u32,
    ) -> Result<crate::maintenance::Maintenance> {
        governance::operations::maintenance_on(self.ctx, self.invoker.actor(), retry_after).await
    }

    /// Turn maintenance off through the gate; what was on.
    pub async fn turn_maintenance_off(&self) -> Result<Option<crate::maintenance::Maintenance>> {
        governance::operations::maintenance_off(self.ctx, self.invoker.actor()).await
    }

    /// Deploy ([`crate::deploy::run`]).
    pub async fn deploy(&self, options: crate::deploy::Options) -> Result<crate::deploy::Report> {
        crate::deploy::run(self.ctx, self.invoker.actor(), options).await
    }

    /// Record one-time step `step` as done, or as to be done again, through the gate. Whether
    /// that changed anything.
    pub async fn mark_deploy_step(&self, step: &str, done: bool) -> Result<bool> {
        let actor = self.invoker.actor();
        if done {
            governance::operations::step_done(self.ctx, actor, step, crate::deploy::How::Marked)
                .await
        } else {
            governance::operations::step_undone(self.ctx, actor, step).await
        }
    }

    /// Create an account (the gate's `create_user`).
    pub async fn create_user(&self, change: UserChange) -> Result<User> {
        governance::create_user(self.ctx, self.invoker.actor(), change).await
    }

    /// Set account `id`'s status (the gate's `set_user_status`: the last active administrator
    /// is not blocked).
    pub async fn set_user_status(&self, id: Uuid, status: UserStatus) -> Result<User> {
        governance::set_user_status(self.ctx, self.invoker.actor(), id, status).await
    }

    /// Create a role (not an administrator role) with `grants`, atomically.
    pub async fn create_role(&self, new: NewRole, grants: Vec<String>) -> Result<Role> {
        governance::create_role_with_grants(self.ctx, self.invoker.actor(), new, grants, false)
            .await
    }

    /// Import `documents` as the invoker (the gate's `import_config`, recorded as an import
    /// with the front it came through).
    pub async fn import_configuration(
        &self,
        documents: Documents,
        scope: &governance::ImportScope,
    ) -> Result<corlith_entity::ImportSummary> {
        let importer = importer(self.invoker);
        // On the heap without its type ([`corlith_core::boxed`]): the tools that change
        // configuration end here, close to the depth a release build follows.
        let import: crate::boxed::Boxed<'_, _> = Box::pin(governance::import_config_in(
            self.ctx, &importer, documents, false, scope,
        ));
        import.await
    }

    /// Grant `add` to and revoke `remove` from role `role` (the gate's `change_grants`, recorded
    /// as `role.grants`): its grants after, and whether they changed.
    pub async fn change_grants(
        &self,
        role: &str,
        add: Vec<String>,
        remove: Vec<String>,
        confirmed: bool,
    ) -> Result<(Vec<String>, bool)> {
        governance::change_grants(
            self.ctx,
            self.invoker.actor(),
            role,
            &add,
            &remove,
            confirmed,
        )
        .await
    }

    /// Carry out `change` of agents (the gate's functions of `governance::agents`).
    pub(crate) async fn change_agent(
        &self,
        change: &agents::AgentChange,
    ) -> Result<agents::Changed> {
        agents::change(self.ctx, self.invoker.actor(), change).await
    }

    /// Delete account `id` (the gate's `delete_user`).
    pub async fn delete_user(&self, id: Uuid) -> Result<User> {
        governance::delete_user(self.ctx, self.invoker.actor(), id).await
    }

    /// Assign `add` to and take `remove` from account `id` (the gate's `change_user_roles`,
    /// recorded as `user.update`): its roles after, and whether they changed.
    pub async fn change_roles(
        &self,
        id: Uuid,
        add: &[String],
        remove: &[String],
    ) -> Result<(Vec<String>, bool)> {
        let (_, roles, changed) = accounts::change_user_roles(
            self.ctx,
            self.invoker.actor(),
            id,
            add,
            remove,
            &accounts::ROLES_KEEP,
        )
        .await?;
        Ok((roles, changed))
    }

    /// End account `id`'s sessions, or the one stored under `session` (the gate's
    /// `end_sessions`).
    pub async fn sign_out(&self, id: Uuid, session: Option<&str>) -> Result<User> {
        accounts::end_sessions(self.ctx, self.invoker.actor(), id, session).await
    }

    /// Issue a sign-in link for account `id` (the gate's `issue_sign_in_link`, the operator's
    /// only): its address, and until when it can be used.
    pub async fn sign_in_link(&self, id: Uuid, recovery: bool) -> Result<(String, DateTime<Utc>)> {
        let link =
            accounts::issue_sign_in_link(self.ctx, self.invoker.actor(), id, recovery).await?;
        let base = self.ctx.settings.app.base_url.trim_end_matches('/');
        Ok((
            format!(
                "{base}{}?token={}",
                accounts::SIGN_IN_LINK_PATH,
                link.token.expose()
            ),
            link.expires_at,
        ))
    }

    /// Delete role `name` (the gate's `delete_role`, with the role pages' rules).
    pub async fn delete_role(&self, name: &str) -> Result<()> {
        governance::delete_role(
            self.ctx,
            self.invoker.actor(),
            name,
            &governance::GRANTS_KEEP,
        )
        .await
        .map(drop)
    }

    /// Write (`None`: remove) `key` of `namespace` in the site's own store ([`crate::state::put`],
    /// the operator's only): whether anything changed.
    pub async fn put_state(
        &self,
        namespace: &str,
        key: &str,
        value: Option<&Value>,
    ) -> Result<bool> {
        crate::state::put(self.ctx, self.invoker.actor(), namespace, key, value).await
    }

    /// Fire the schedules and run the jobs that are due, at most `limit`, recorded as
    /// `job.run_due`. They run in a task of their own, as in a worker: as themselves, never as
    /// the invoker.
    pub async fn run_due_jobs(&self, limit: u64) -> Result<DueReport> {
        let jobs = self.ctx.jobs.jobs().clone();
        governance::run_job_action(
            self.ctx,
            self.invoker.actor(),
            actions::JOB_RUN_DUE,
            "due",
            json!({ "limit": limit }),
            || async move {
                tokio::spawn(async move { jobs.run_due(limit).await })
                    .await
                    .map_err(Error::internal)?
            },
            |report| json!(report),
        )
        .await
    }

    /// Change the site's renditions through the gate (`media.administer`), recorded as
    /// `media.renditions.update`; with `base`, a conflict when the stored rendition is no longer
    /// that.
    pub async fn change_renditions(
        &self,
        base: Option<&ImageRendition>,
        change: crate::renditions::Change,
    ) -> Result<()> {
        let actor = self.invoker.actor();
        match base {
            Some(base) => crate::renditions::change_over(self.ctx, actor, base, change).await,
            None => crate::renditions::change(self.ctx, actor, change).await,
        }
    }

    /// Remove the made renditions of images, of `rendition` or of every one, recorded as
    /// `media.renditions.flush`: how many.
    pub async fn flush_renditions(&self, rendition: Option<&str>) -> Result<u64> {
        let ctx = self.ctx;
        governance::run_media_action(
            ctx,
            self.invoker.actor(),
            crate::media::MEDIA_ADMINISTER,
            actions::MEDIA_RENDITIONS_FLUSH,
            rendition.unwrap_or("all"),
            json!({ "rendition": rendition }),
            || ctx.media.flush_renditions(rendition),
            |removed| json!({ "removed": removed }),
        )
        .await
    }

    /// Queue the renditions images do not have yet, recorded as `media.renditions.build`.
    pub async fn build_renditions(
        &self,
        rendition: Option<&str>,
    ) -> Result<crate::media::RenditionsToMake> {
        let ctx = self.ctx;
        governance::run_media_action(
            ctx,
            self.invoker.actor(),
            crate::media::MEDIA_ADMINISTER,
            actions::MEDIA_RENDITIONS_BUILD,
            rendition.unwrap_or("all"),
            json!({ "rendition": rendition }),
            || ctx.media.build_renditions(ctx, rendition, true),
            |built| json!({ "queued": built.renditions }),
        )
        .await
    }

    /// Store the wording `texts` of language `code` as the site's overrides, where it differs
    /// from what is installed ([`exchange::import`], recorded as `interface.overrides.update`).
    pub async fn import_wording(
        &self,
        code: &str,
        texts: &BTreeMap<String, String>,
        replace: bool,
    ) -> Result<exchange::Changed> {
        exchange::import(self.ctx, self.invoker.actor(), code, texts, replace).await
    }

    /// Create the item `request` describes as the invoker, decided again as it is made
    /// (`crate::items::new_item`), its revision recorded as made by the bound actor (its tool,
    /// its token, its front).
    pub async fn create_item(&self, request: NewItemRequest) -> Result<Entity> {
        let log = self.plan_log("Created");
        self.create_item_owned(request, None, None, log.as_deref(), None)
            .await
    }

    /// [`create_item`](Self::create_item) for an item made at `created_at`, when given (needs
    /// `content.set_dates`; an import's).
    pub(crate) async fn create_item_made(
        &self,
        request: NewItemRequest,
        created_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<Entity> {
        self.create_item_owned(request, created_at, None, None, None)
            .await
    }

    /// [`create_item_made`](Self::create_item_made) for an item of `owner`, when given (an
    /// account and its user name), whose first revision's log begins with `log`.
    async fn create_item_owned(
        &self,
        request: NewItemRequest,
        created_at: Option<chrono::DateTime<chrono::Utc>>,
        owner: Option<(Uuid, &str)>,
        log: Option<&str>,
        id: Option<Uuid>,
    ) -> Result<Entity> {
        let actor = author(self.invoker)?;
        let principal = self.invoker.principal();
        let ctx = self.ctx;
        let subtype =
            items::visible_type(ctx, principal, &request.entity_type, &request.subtype).await?;
        let save = items::new_item(
            ctx,
            principal,
            &subtype,
            request.title,
            request.fields,
            request.published,
        )
        .await?;
        let key = match &request.key {
            Some(key) => Some(key_for(ctx, principal, &subtype, key, None).await?),
            None => None,
        };
        let mut log = keyed_log(key.as_ref(), true, log, "Created");
        // A date that is not now is said where the revision's hash covers it.
        if let Some(created_at) = created_at {
            principal.require(crate::content_files::SET_DATES)?;
            log = format!(
                "{log}; its creation date set to {}",
                created_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            );
        }
        if let Some((_, name)) = owner {
            log = format!("{log}; its owner set to {name}");
        }
        let create = ctx.entity_access.create_made(
            principal,
            save.subtype.entity_type.clone(),
            save.subtype.name.clone(),
            save.edit,
            None,
            crate::access::Made {
                log: &log,
                created_at,
                owner: owner.map(|(id, _)| id).or_else(|| principal.user_id()),
                id,
            },
        );
        let create = governance::authoring(actor, principal, create);
        match key {
            Some(key) => {
                let keying = crate::keys::Keying {
                    entity_type: subtype.entity_type.to_string(),
                    subtype: subtype.name.to_string(),
                    key,
                    item: None,
                    log: log.clone(),
                    replace: false,
                };
                let saved = crate::keys::keying(keying.clone(), create).await?;
                crate::keys::saved_with(&ctx.db, &keying, saved.id).await?;
                Ok(saved)
            }
            None => create.await,
        }
    }

    /// What a revision's log says when the save is a step of a plan the site assistant drew up:
    /// said where the revision's hash covers it.
    fn plan_log(&self, done: &str) -> Option<String> {
        self.invoker
            .actor()
            .assistant_plan()
            .map(|plan| format!("{done} by plan {plan} of the site assistant"))
    }

    /// Make `save` — a change of an item, decided as the invoker just now — as the invoker,
    /// giving it `key` (and whether that may replace a key it has: the re-key tools only):
    /// nothing is written when it changes nothing (`None`).
    async fn save_change(
        &self,
        save: Save,
        key: Option<(corlith_core::Identifier, bool)>,
        log: Option<&str>,
    ) -> Result<Option<Entity>> {
        let actor = author(self.invoker)?;
        let (Some(stored), Some(expected)) = (&save.stored, save.expected) else {
            return Err(Error::internal("a change of an item without the item"));
        };
        if save.changes.is_empty() {
            return Ok(None);
        }
        let principal = self.invoker.principal();
        let log = keyed_log(key.as_ref().map(|(key, _)| key), false, log, "Updated");
        let id = stored.id;
        let update = governance::authoring(
            actor,
            principal,
            self.ctx
                .entity_access
                .update_moving_logged(principal, id, expected, save.edit, None, &log),
        );
        let saved = match key {
            Some((key, replace)) => {
                let keying = crate::keys::Keying {
                    entity_type: stored.entity_type.to_string(),
                    subtype: stored.subtype.to_string(),
                    key,
                    item: Some(id),
                    log: log.clone(),
                    replace,
                };
                let saved = crate::keys::keying(keying.clone(), update).await?;
                crate::keys::saved_with(&self.ctx.db, &keying, id).await?;
                Ok(saved)
            }
            None => update.await,
        };
        saved.map(Some)
    }

    /// Change an item as `request` says (`crate::items::changed_item`, decided again now, against
    /// the revision the plan read): the save made, or `None` when it changes nothing.
    pub async fn change_item(&self, request: ItemChangeRequest) -> Result<(Save, Option<Entity>)> {
        let log = self.plan_log("Updated");
        self.change_item_saying(request, None, log.as_deref()).await
    }

    /// [`change_item`](Self::change_item), which publishes the item or takes it down in the same
    /// save when `published` says so, and whose revision's log says `log`.
    async fn change_item_saying(
        &self,
        request: ItemChangeRequest,
        published: Option<bool>,
        log: Option<&str>,
    ) -> Result<(Save, Option<Entity>)> {
        author(self.invoker)?;
        let principal = self.invoker.principal();
        let subtype =
            items::visible_type(self.ctx, principal, &request.entity_type, &request.subtype)
                .await?;
        let mut save = items::changed_item(
            self.ctx,
            principal,
            &subtype,
            request.id,
            Some(request.expected),
            request.title,
            request.fields,
        )
        .await?;
        let key = match &request.set_key {
            Some(key) => {
                key_change(
                    self.ctx,
                    principal,
                    (&subtype, request.id),
                    key,
                    request.replace_key,
                    &mut save,
                )
                .await?
            }
            None => None,
        };
        if let Some(published) = published
            && published != save.edit.published
        {
            if self
                .ctx
                .entity_access
                .staged_type(&subtype.entity_type, &subtype.name)
                .await?
                .is_some()
            {
                return Err(corlith_core::Error::invalid(
                    "published",
                    crate::stages::needs_a_move(),
                ));
            }
            save.edit.published = published;
            save.changes.push("published".to_owned());
        }
        let saved = self
            .save_change(save.clone(), key.map(|key| (key, request.replace_key)), log)
            .await?;
        Ok((save, saved))
    }

    /// Publish (`true`) or unpublish item `id` (`crate::items::published_item`, decided again
    /// now) over revision `expected`, when given the one the plan read — a change made since is a
    /// conflict —: the save made, or `None` when it already was so.
    pub async fn publish_item(
        &self,
        (entity_type, type_name): (&str, &str),
        id: Uuid,
        published: bool,
        expected: Option<Uuid>,
    ) -> Result<(Save, Option<Entity>)> {
        author(self.invoker)?;
        let principal = self.invoker.principal();
        let subtype = items::visible_type(self.ctx, principal, entity_type, type_name).await?;
        let save = items::published_item(self.ctx, principal, &subtype, id, published).await?;
        if expected.is_some() && save.expected != expected {
            return Err(items::stale_revision());
        }
        let log = self.plan_log("Updated");
        let saved = self.save_change(save.clone(), None, log.as_deref()).await?;
        Ok((save, saved))
    }

    /// Make move `request` on `version` of item or translation `id`, which must still be at
    /// revision `expected`, as the invoker ([`crate::EntityAccess::make_move`]: every check of the
    /// item's form).
    pub(crate) async fn move_item(
        &self,
        (id, expected): (Uuid, Uuid),
        version: Version,
        request: &MoveRequest,
    ) -> Result<Entity> {
        let actor = author(self.invoker)?;
        let principal = self.invoker.principal();
        let made = self
            .ctx
            .entity_access
            .make_move(principal, id, expected, version, request);
        governance::authoring(actor, principal, made).await
    }

    /// Make a link that shares a preview of item or translation `id` of `subtype` for `days`
    /// days, as the invoker ([`crate::editorial::share::make`]).
    pub(crate) async fn share_preview(
        &self,
        subtype: &Subtype,
        id: Uuid,
        days: i64,
    ) -> Result<crate::editorial::share::Made> {
        let actor = author(self.invoker)?;
        let principal = self.invoker.principal();
        let kind = &subtype.entity_type;
        crate::editorial::share::make(self.ctx, principal, actor, kind, id, Some(days)).await
    }

    /// Withdraw link `only` of item or translation `id` of `subtype`, or all of its links, as
    /// the invoker ([`crate::editorial::share::withdraw`]). How many.
    pub(crate) async fn withdraw_previews(
        &self,
        subtype: &Subtype,
        id: Uuid,
        only: Option<Uuid>,
    ) -> Result<usize> {
        let actor = author(self.invoker)?;
        let principal = self.invoker.principal();
        let kind = &subtype.entity_type;
        crate::editorial::share::withdraw(self.ctx, principal, actor, kind, id, only).await
    }

    /// Give item `item` (its entity type, its id, and the language of its translation or `und`)
    /// the address `path` through the gate (`paths.administer`), recorded as `paths.alias.update`.
    pub(crate) async fn give_address(&self, item: (&str, Uuid, &str), path: &str) -> Result<()> {
        author(self.invoker)?;
        crate::paths::give_address(self.ctx, self.invoker.actor(), item, path).await
    }

    /// Add the translation `edit` of item `original` into `language` as the invoker, held to what
    /// adding one by hand is.
    pub(crate) async fn add_translation(
        &self,
        subtype: &Subtype,
        (original, language): (Uuid, &str),
        edit: crate::EntityEdit,
    ) -> Result<Entity> {
        let actor = author(self.invoker)?;
        let principal = self.invoker.principal();
        let reads = self.reading();
        let stored = self.ctx.entities.get_raw(original).await?;
        let unsaved = reads
            .unsaved_translation(subtype, Some(&stored), language)
            .await?;
        let save = reads
            .new_translation(subtype, &unsaved, edit.title, edit.fields, edit.published)
            .await?;
        let add = crate::language::translation::add(
            self.ctx, principal, original, language, None, save.edit,
        );
        governance::authoring(actor, principal, add).await
    }

    /// Change translation `id` of item `original` as the invoker, publishing it when `publish`,
    /// and record it as of the item as it stands: `None` when it changes nothing.
    pub(crate) async fn change_translation(
        &self,
        subtype: &Subtype,
        (id, expected, original): (Uuid, Uuid, Uuid),
        title: String,
        fields: serde_json::Map<String, Value>,
        publish: bool,
    ) -> Result<Option<Entity>> {
        author(self.invoker)?;
        let save = changed_translation(
            self.ctx,
            self.invoker.principal(),
            subtype,
            (id, expected),
            (title, fields, publish),
        )
        .await?;
        let saved = self.save_change(save, None, None).await?;
        if saved.is_some() {
            self.import_translation_current(id, original).await?;
        }
        Ok(saved)
    }

    /// Restore revision `revision` of item `id` (`crate::items::revertible`, decided again now)
    /// over revision `expected` — the one the plan read: a change made since is a conflict — and
    /// keeping the item's published state in the same save (forty-third review AJ8).
    pub async fn revert_item(
        &self,
        (entity_type, type_name): (&str, &str),
        id: Uuid,
        revision: Uuid,
        expected: Uuid,
    ) -> Result<Entity> {
        let actor = author(self.invoker)?;
        let principal = self.invoker.principal();
        let subtype = items::visible_type(self.ctx, principal, entity_type, type_name).await?;
        items::revertible(self.ctx, principal, &subtype, id, revision).await?;
        governance::authoring(
            actor,
            principal,
            self.ctx
                .entity_access
                .revert_against(principal, id, revision, Some(expected), true),
        )
        .await
    }

    /// Remove item `id` and what goes with it as the invoker, held to exactly the set the plan
    /// listed, each thing at the revision listed, compared inside the deletion's transaction
    /// (seventy-fifth review BP1): anything else is a conflict that names nothing. Each removal is
    /// recorded in the audit log as made by the bound actor.
    pub async fn remove_item(
        &self,
        (entity_type, type_name): (&str, &str),
        id: Uuid,
        held: &corlith_entity::DeletionHold,
    ) -> Result<()> {
        let actor = author(self.invoker)?;
        let principal = self.invoker.principal();
        let subtype = items::visible_type(self.ctx, principal, entity_type, type_name).await?;
        items::changeable(self.ctx, principal, &subtype, id, crate::Operation::Delete).await?;
        governance::authoring(
            actor,
            principal,
            items::delete_set(self.ctx, principal, id, held),
        )
        .await
    }

    /// [`remove_item`](Self::remove_item) held to the whole set the plan listed for it (forty-
    /// seventh review AN4): the new revision of each item the deletion rewrote. The operator's
    /// only: a conflict says what differs, unmasked.
    pub async fn remove_listed(
        &self,
        (entity_type, type_name): (&str, &str),
        id: Uuid,
        held: &corlith_entity::DeletionHold,
    ) -> Result<BTreeMap<Uuid, Uuid>> {
        let actor = author(self.invoker)?;
        self.operator_only()?;
        let principal = self.invoker.principal();
        let subtype = items::visible_type(self.ctx, principal, entity_type, type_name).await?;
        items::changeable(self.ctx, principal, &subtype, id, crate::Operation::Delete).await?;
        governance::authoring(
            actor,
            principal,
            self.ctx.entity_access.delete_exactly(principal, id, held),
        )
        .await
    }

    /// Release the retired key `key` of `subtype` as the invoker, through the gate
    /// (`crate::keys::release`, recorded `content.key_release`).
    pub async fn release_key(
        &self,
        subtype: &Subtype,
        key: &corlith_core::Identifier,
    ) -> Result<()> {
        author(self.invoker)?;
        crate::keys::release(
            self.ctx,
            self.invoker.actor(),
            subtype.entity_type.as_str(),
            subtype.name.as_str(),
            key,
        )
        .await
    }

    /// Item `saved` of `subtype` as the invoker may see it now (what a write tool answers).
    pub async fn presented_item(&self, subtype: &Subtype, saved: Entity) -> Result<Option<Value>> {
        let principal = self.invoker.principal();
        let Ok(shown) = items::viewable(self.ctx, principal, subtype, saved.id).await else {
            return Ok(None);
        };
        Ok(
            presented(self.ctx, self.invoker, subtype, vec![shown], None)
                .await?
                .pop(),
        )
    }

    /// Type `name` of `entity_type`, if the invoker may see it.
    pub async fn item_type(&self, entity_type: &str, name: &str) -> Result<Subtype> {
        items::visible_type(self.ctx, self.invoker.principal(), entity_type, name).await
    }

    /// The item of `entity_type` / `type_name` that holds key `key` now, if one does: what a
    /// content file's reference names, resolved as an import saves. The operator's only.
    pub async fn item_by_key(
        &self,
        entity_type: &str,
        type_name: &str,
        key: &str,
    ) -> Result<Option<Uuid>> {
        self.operator_only()?;
        held_by(self.ctx, entity_type, type_name, key).await
    }

    /// Record a phase of run `run` of `content.import` as the invoker, through the gate:
    /// `summary` with the revisions `written` (item, revision) and the menus changed
    /// (`crate::revisions::record_import`).
    pub async fn record_import(
        &self,
        run: Uuid,
        done: (&[(Uuid, Uuid)], &[String]),
        summary: Value,
    ) -> Result<()> {
        author(self.invoker)?;
        crate::revisions::record_import(self.ctx, self.invoker.actor(), run, done, summary).await
    }

    /// Record a run of `content.export` as the invoker, through the gate
    /// (`crate::revisions::record_export`).
    pub async fn record_export(&self, summary: Value) -> Result<()> {
        author(self.invoker)?;
        crate::revisions::record_export(self.ctx, self.invoker.actor(), summary).await
    }

    /// Store what was considered as a request that waits for a person.
    pub(crate) async fn ask(&self, asked: approvals::Asked) -> Result<approvals::Request> {
        approvals::ask(self.ctx, self.invoker.actor(), asked).await
    }

    /// Approve request `id`, shown with plan `plan`, and run it as the invoker.
    pub(crate) async fn approve_request(&self, id: Uuid, plan: &str) -> Result<approvals::Decided> {
        approvals::approve(self.ctx, self.invoker, id, plan).await
    }

    /// Refuse request `id`.
    pub(crate) async fn refuse_request(
        &self,
        id: Uuid,
        note: Option<&str>,
    ) -> Result<approvals::Request> {
        approvals::refuse(self.ctx, self.invoker.actor(), id, note).await
    }

    /// Let tokens ask, or not any more: how many waiting requests ended.
    pub(crate) async fn take_requests(&self, on: bool) -> Result<u64> {
        let actor = self.invoker.actor();
        if on {
            approvals::enable(self.ctx, actor).await.map(|()| 0)
        } else {
            approvals::disable(self.ctx, actor).await
        }
    }

    /// Undo record `id` of the audit log.
    pub(crate) async fn undo(&self, id: Uuid) -> Result<undo::Undo> {
        undo::undo(self.ctx, self.invoker, id).await
    }

    /// Change menu `name`'s links to what `change` makes of the menu as stored now, through the
    /// gate (`crate::paths::save_menu`: `menus.administer`, the links' targets checked against
    /// what the invoker may view, recorded as `menu.update`).
    pub async fn change_menu(
        &self,
        name: &str,
        change: &(dyn Fn(&Menu) -> Result<Vec<MenuLink>> + Sync),
    ) -> Result<Menu> {
        let menu = self.ctx.paths.menu(name).await?;
        let links = change(&menu)?;
        crate::paths::save_menu_over(self.ctx, self.invoker.actor(), menu, links).await
    }

    /// Make an empty menu through the gate (`menus.administer`), recorded as `menu.create`.
    pub async fn create_menu(&self, name: &str, label: &str) -> Result<Menu> {
        crate::paths::create_menu(self.ctx, self.invoker.actor(), name, label).await
    }

    /// Give the menu `base` another label through the gate, recorded as `menu.update`: a conflict
    /// when the stored menu is no longer `base`.
    pub async fn relabel_menu(&self, base: Menu, label: &str) -> Result<Menu> {
        crate::paths::relabel_menu_over(self.ctx, self.invoker.actor(), base, label).await
    }
}

/// What an import reads of its file and of the site (`crate::imports`): the operator's only.
impl Reads<'_> {
    /// What the file at `path` holds, read once with `source`.
    pub(crate) async fn import_survey(
        &self,
        source: &'static dyn corlith_import::Source,
        path: &str,
    ) -> Result<corlith_import::Survey> {
        self.operator_only()?;
        crate::imports::survey(source, path.into()).await
    }

    /// What the file at `path` holds, and what the values entries have of their own look like.
    pub(crate) async fn import_inspection(
        &self,
        source: &'static dyn corlith_import::Source,
        path: &str,
    ) -> Result<(corlith_import::Survey, corlith_import::Inspection)> {
        self.operator_only()?;
        crate::imports::inspection(source, path.into()).await
    }

    /// The entries of the file at `path`, one after another.
    pub(crate) fn import_entries(
        &self,
        source: &'static dyn corlith_import::Source,
        path: &str,
    ) -> Result<crate::imports::Entries> {
        self.operator_only()?;
        Ok(crate::imports::entries(source, path.into()))
    }

    /// The mapping file at `path`.
    pub(crate) async fn import_mapping(&self, path: &str) -> Result<corlith_import::Mapping> {
        self.operator_only()?;
        crate::imports::mapping(path.into()).await
    }

    /// What `ids` of `kind` became already.
    pub(crate) async fn import_records(
        &self,
        from: (&str, &str),
        kind: corlith_import::Kind,
        ids: &[String],
    ) -> Result<BTreeMap<String, crate::imports::Record>> {
        self.require(crate::imports::IMPORT_ADMINISTER).await?;
        crate::imports::records(&self.ctx.db, from, kind, ids).await
    }

    /// The runs of imports, newest first.
    pub(crate) async fn import_runs(&self, limit: u64) -> Result<Vec<crate::imports::Run>> {
        crate::imports::by_a_person(self.invoker.actor())?;
        self.require(crate::imports::IMPORT_ADMINISTER).await?;
        crate::imports::runs(&self.ctx.db, limit).await
    }

    /// Run `id` of an import.
    pub(crate) async fn import_run(&self, id: Uuid) -> Result<crate::imports::Run> {
        crate::imports::by_a_person(self.invoker.actor())?;
        self.require(crate::imports::IMPORT_ADMINISTER).await?;
        crate::imports::run(&self.ctx.db, id).await
    }

    /// The messages of run `run`.
    pub(crate) async fn import_messages(
        &self,
        run: Uuid,
        level: Option<&str>,
        after: Option<Uuid>,
        limit: u64,
    ) -> Result<Vec<crate::imports::StoredMessage>> {
        crate::imports::by_a_person(self.invoker.actor())?;
        self.require(crate::imports::IMPORT_ADMINISTER).await?;
        crate::imports::messages(&self.ctx.db, run, level, after, limit).await
    }

    /// What run `run` made of `kind`, after `after`.
    pub(crate) async fn import_made(
        &self,
        run: Uuid,
        kind: &str,
        after: Option<Uuid>,
    ) -> Result<Vec<crate::imports::Record>> {
        may_undo(self.ctx, self.invoker).await?;
        crate::imports::made_by(&self.ctx.db, run, kind, after, IMPORT_PAGE).await
    }

    /// What a rollback would do with what `made` records.
    pub(crate) async fn import_fate(
        &self,
        made: &crate::imports::Record,
    ) -> Result<crate::imports::Fate> {
        self.operator_only()?;
        crate::imports::fate(self.ctx, made, crate::imports::Asked::Rehearsal).await
    }

    /// Why the old address `path` cannot lead to a new item, if it cannot.
    pub(crate) async fn address_clash(
        &self,
        path: &str,
        language: Option<&str>,
    ) -> Result<Option<corlith_core::Text>> {
        self.operator_only()?;
        crate::paths::address_clash(self.ctx, path, language).await
    }

    /// `path` as the checked path of a page of this site.
    pub(crate) fn page_path(&self, path: &str) -> Result<String> {
        crate::paths::page_path(self.ctx, path)
    }

    /// The addresses of the listings that take an author after them.
    pub(crate) async fn author_pages(&self) -> Result<Vec<String>> {
        self.operator_only()?;
        Ok(crate::listings::stored(self.ctx)
            .await?
            .into_iter()
            .filter(|listing| {
                matches!(
                    listing.parameter,
                    Some(corlith_listing::AddressParameter::Author { .. })
                )
            })
            .filter_map(|listing| Some(listing.page?.path))
            .collect())
    }

    /// The languages of the site and how its addresses say them.
    pub(crate) async fn language_settings(&self) -> Result<crate::language::LanguageSettings> {
        self.ctx.languages.settings().await
    }

    /// The field types of the site: what checks a value before it is saved.
    pub(crate) fn field_types(&self) -> std::sync::Arc<corlith_entity::FieldTypeRegistry> {
        std::sync::Arc::clone(self.ctx.subtypes.field_types())
    }

    /// The database's time, which decides whether an import works still.
    pub(crate) async fn import_clock(&self) -> Result<corlith_db::Timestamp> {
        crate::imports::clock(&self.ctx.db).await
    }

    /// How item or translation `id` stands; `None` when it is gone.
    pub(crate) async fn import_stands(&self, id: Uuid) -> Result<Option<crate::imports::Stands>> {
        self.operator_only()?;
        match self.ctx.entities.get_raw(id).await {
            Ok(item) => Ok(Some(crate::imports::Stands {
                revision: item.latest_revision_id(),
                published: item.status,
                original: item.translation_of,
            })),
            Err(Error::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The terms of the set `of` by id: title and parent.
    pub(crate) async fn import_terms(&self, of: &Subtype) -> Result<Vec<crate::terms::Place>> {
        self.operator_only()?;
        crate::terms::stored_places(&self.ctx.entities, &of.name).await
    }

    /// Whether file `id` is in the library.
    pub(crate) async fn import_file_is_here(&self, id: Uuid) -> Result<bool> {
        self.operator_only()?;
        Ok(!self.ctx.media.files().find(&[id]).await?.is_empty())
    }

    /// Every text format, compiled.
    pub(crate) async fn text_formats(
        &self,
    ) -> Result<Vec<std::sync::Arc<corlith_text::CompiledFormat>>> {
        self.ctx.text.formats().await
    }
}

/// How many records of a run are read at a time.
const IMPORT_PAGE: u64 = 200;

/// The log of a revision that sets `key` (on a new item when `created`), or that does something
/// else: `said`, or `usual`. A key is named first, where the revision's hash covers it.
fn keyed_log(
    key: Option<&corlith_core::Identifier>,
    created: bool,
    said: Option<&str>,
    usual: &str,
) -> String {
    let keyed = key.map(|key| crate::keys::Keying::log_for(key, created));
    match (keyed, said) {
        (Some(keyed), Some(said)) => format!("{keyed}; {said}"),
        (Some(log), None) => log,
        (None, said) => said.unwrap_or(usual).to_owned(),
    }
}

/// What bringing changes from a preview writes (`crate::preview::promote`): through the same
/// saves as the tools', saying where they come from. The operator's only.
impl<'a> Writes<'a> {
    /// The handle a promotion works with: refused unless `invoker` is the command line's operator.
    pub(crate) fn promoting(ctx: &'a AppContext, invoker: &'a Invoker) -> Result<Self> {
        operator_only(invoker)?;
        Ok(Self { ctx, invoker })
    }

    /// A new item under the id it has in the preview.
    pub(crate) async fn promote_new(
        &self,
        request: NewItemRequest,
        id: Uuid,
        log: &str,
    ) -> Result<Entity> {
        self.operator_only()?;
        self.create_item_owned(request, None, None, Some(log), Some(id))
            .await
    }

    /// A change of an item, its publication with it.
    pub(crate) async fn promote_change(
        &self,
        request: ItemChangeRequest,
        published: Option<bool>,
        log: &str,
    ) -> Result<Option<Entity>> {
        self.operator_only()?;
        let (_, saved) = self
            .change_item_saying(request, published, Some(log))
            .await?;
        Ok(saved)
    }

    /// Record a phase of bringing changes from preview `preview`, through the gate.
    pub(crate) async fn record_promotion(&self, preview: Uuid, detail: Value) -> Result<()> {
        self.operator_only()?;
        governance::record_promotion(self.ctx, author(self.invoker)?, preview, detail).await
    }
}

impl<'a> Writes<'a> {
    /// The handle the administration's page rolls an import back with
    /// (`super::roll_back_import`): `invoker` is bound to the tool as the executor binds
    /// it, and every step asks [`may_undo`].
    pub(super) fn rolling_back(ctx: &'a AppContext, invoker: &'a Invoker) -> Self {
        Self { ctx, invoker }
    }
}

/// What a run of an import writes: items through the same save as every tool's, with the record
/// of the foreign id in the save's own transaction; files, addresses and menus through the
/// functions the administration uses. The operator's only.
impl Writes<'_> {
    /// Write `text` to a new file at `path`, on the machine the site runs on: nothing of the
    /// site. The operator's only.
    pub(crate) async fn write_import_mapping(&self, path: &str, text: &str) -> Result<()> {
        self.operator_only()?;
        crate::imports::write_new(path.into(), text.to_owned()).await
    }

    fn importing(&self) -> Result<&Actor> {
        self.operator_only()?;
        author(self.invoker)
    }

    /// What an import reads while it writes: the site as this handle's invoker reads it.
    pub(crate) fn reading(&self) -> Reads<'_> {
        Reads {
            ctx: self.ctx,
            invoker: self.invoker,
        }
    }

    /// Begin a run, or go on with the unfinished one over the same file (`crate::imports::begin`).
    pub(crate) async fn begin_import(
        &self,
        new: &crate::imports::NewRun,
        summary: Value,
    ) -> Result<crate::imports::Lease> {
        let actor = self.importing()?;
        crate::imports::begin(self.ctx, actor, actions::IMPORT_RUN, new, summary).await
    }

    /// Begin to roll run `run` back.
    pub(crate) async fn begin_import_rollback(&self, run: Uuid) -> Result<crate::imports::Lease> {
        may_undo(self.ctx, self.invoker).await?;
        let actor = author(self.invoker)?;
        crate::imports::begin_rollback(self.ctx, actor, actions::IMPORT_ROLLBACK, run).await
    }

    /// Keep what the rollback `lease` holds left here, and why. The lease is what allows it: it is
    /// the record of what was done under it, also when the account has lost the right since.
    pub(crate) async fn note_import_kept(
        &self,
        lease: &crate::imports::Lease,
        messages: &[crate::imports::Message],
    ) -> Result<()> {
        author(self.invoker)?;
        crate::imports::note_kept(&self.ctx.db, lease, messages).await
    }

    /// The end of a run or of its rollback, recorded through the gate for whoever holds the
    /// lease (`crate::imports::end`).
    pub(crate) async fn end_import(
        &self,
        action: crate::governance::AuditAction,
        lease: &crate::imports::Lease,
        state: crate::imports::State,
        counts: Option<&Value>,
        summary: Value,
    ) -> Result<()> {
        let actor = author(self.invoker)?;
        crate::imports::end(self.ctx, actor, action, lease, state, counts, summary).await
    }

    /// Keep what the run `lease` holds counted so far, and `messages`.
    pub(crate) async fn note_import(
        &self,
        lease: &crate::imports::Lease,
        counts: &Value,
        messages: &[crate::imports::Message],
    ) -> Result<()> {
        self.importing()?;
        crate::imports::note(&self.ctx.db, lease, counts, messages).await
    }

    /// Create the item `request` describes, made at `created_at` and owned by `owner`, with
    /// `recording`'s record in the same transaction.
    pub(crate) async fn import_item(
        &self,
        request: NewItemRequest,
        created_at: Option<DateTime<Utc>>,
        owner: Option<(Uuid, &str)>,
        log: &str,
        foreign: &crate::imports::Foreign,
        record: crate::imports::Record,
    ) -> Result<Entity> {
        self.importing()?;
        // The log as the save writes it: what tells the save the record belongs to.
        let mut whole = log.to_owned();
        if let Some(at) = created_at {
            whole = format!(
                "{whole}; its creation date set to {}",
                at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            );
        }
        if let Some((_, name)) = owner {
            whole = format!("{whole}; its owner set to {name}");
        }
        let recording = crate::imports::Recording {
            foreign: foreign.clone(),
            record,
            log: whole,
        };
        let save = self.create_item_owned(request, created_at, owner, Some(log), None);
        let saved = Box::pin(crate::imports::recording(recording, save)).await?;
        self.recorded(foreign, saved).await
    }

    /// Add the translation `request` describes of item `original` into `language`, with
    /// `record` in the same transaction.
    pub(crate) async fn import_translation(
        &self,
        request: NewItemRequest,
        (original, language): (Uuid, &str),
        log: &str,
        foreign: &crate::imports::Foreign,
        record: crate::imports::Record,
    ) -> Result<Entity> {
        let actor = self.importing()?;
        let principal = self.invoker.principal();
        let subtype =
            items::visible_type(self.ctx, principal, &request.entity_type, &request.subtype)
                .await?;
        corlith_api::input::known_fields(&subtype, &request.fields)?;
        let edit = crate::EntityEdit {
            title: request.title,
            published: request.published,
            fields: request.fields,
        };
        let recording = crate::imports::Recording {
            foreign: foreign.clone(),
            record,
            log: log.to_owned(),
        };
        let save = governance::authoring(
            actor,
            principal,
            self.ctx
                .entity_access
                .create_translation_logged(principal, original, language, edit, log),
        );
        let saved = Box::pin(crate::imports::recording(recording, save)).await?;
        self.import_translated(saved.id, original, language).await?;
        self.recorded(foreign, saved).await
    }

    /// Record that translation `id` of item `original` into `language` is of the original as it
    /// stands, unless that is recorded.
    pub(crate) async fn import_translated(
        &self,
        id: Uuid,
        original: Uuid,
        language: &str,
    ) -> Result<()> {
        use crate::language::translation;
        self.importing()?;
        let known = translation::states(&self.ctx.db, original).await?;
        if known.iter().any(|state| state.translation_id == id) {
            return Ok(());
        }
        let translated = self.ctx.entities.get_raw(id).await?;
        if translated.translation_of != Some(original) || translated.language != language {
            return Ok(());
        }
        let original = self.ctx.entities.get_raw(original).await?;
        let settings = self.ctx.languages.settings().await?;
        translation::record(
            &self.ctx.db,
            &translated,
            &translation::original_language(&original, &settings),
            original.latest_revision_id(),
            false,
        )
        .await
    }

    /// Record that translation `id`, just brought up to date, is of item `original` as it
    /// stands, so it is not shown as outdated.
    pub(crate) async fn import_translation_current(&self, id: Uuid, original: Uuid) -> Result<()> {
        use crate::language::translation;
        self.importing()?;
        let known = translation::states(&self.ctx.db, original).await?;
        let Some(state) = known.into_iter().find(|state| state.translation_id == id) else {
            return Ok(());
        };
        let translated = self.ctx.entities.get_raw(id).await?;
        let original = self.ctx.entities.get_raw(original).await?;
        translation::record(
            &self.ctx.db,
            &translated,
            &state.source_language,
            original.latest_revision_id(),
            false,
        )
        .await
    }

    /// Change an item an import made as `request` says, publishing it when `publish`, with
    /// `recording`'s record in the same transaction: `None` when it changes nothing.
    pub(crate) async fn import_change(
        &self,
        request: ItemChangeRequest,
        publish: bool,
        log: &str,
        foreign: &crate::imports::Foreign,
        record: crate::imports::Record,
    ) -> Result<Option<Entity>> {
        self.importing()?;
        let principal = self.invoker.principal();
        let subtype =
            items::visible_type(self.ctx, principal, &request.entity_type, &request.subtype)
                .await?;
        let stored = self.ctx.entities.get_raw(request.id).await?;
        let (expected, title, fields) = (Some(request.expected), request.title, request.fields);
        let mut save = if stored.is_translation() {
            // Its own id is no item's: the access to it is decided as its editor's is.
            let stored = self
                .ctx
                .entity_access
                .load(principal, request.id, crate::Operation::Update)
                .await?;
            Box::pin(items::changed_version(
                self.ctx, principal, &subtype, stored, expected, title, fields,
            ))
            .await?
        } else {
            Box::pin(items::changed_item(
                self.ctx, principal, &subtype, request.id, expected, title, fields,
            ))
            .await?
        };
        if publish && !save.edit.published {
            save.edit.published = true;
            save.changes.push("published".to_owned());
        }
        if save.changes.is_empty() {
            crate::imports::remember(&self.ctx.db, foreign, &record).await?;
            return Ok(None);
        }
        let recording = crate::imports::Recording {
            foreign: foreign.clone(),
            record,
            log: log.to_owned(),
        };
        let change = self.save_change(save, None, Some(log));
        match Box::pin(crate::imports::recording(recording, change)).await? {
            Some(saved) => self.recorded(foreign, saved).await.map(Some),
            None => Ok(None),
        }
    }

    /// Refuse to answer a save as an import's unless its record was written with it.
    async fn recorded(&self, foreign: &crate::imports::Foreign, saved: Entity) -> Result<Entity> {
        let records = crate::imports::records(
            &self.ctx.db,
            (&foreign.source, &foreign.site),
            foreign.kind,
            std::slice::from_ref(&foreign.id),
        )
        .await?;
        let held = records
            .get(&foreign.id)
            .is_some_and(|record| record.revision == Some(saved.latest_revision_id()));
        if held {
            Ok(saved)
        } else {
            Err(Error::internal(
                "an import saved an item without the record of what it is",
            ))
        }
    }

    /// Record what a foreign id became, when it is no item.
    pub(crate) async fn import_remember(
        &self,
        foreign: &crate::imports::Foreign,
        record: &crate::imports::Record,
    ) -> Result<()> {
        self.importing()?;
        crate::imports::remember(&self.ctx.db, foreign, record).await
    }

    /// Fetch the file at `address`, from one of `hosts` only, and put it into the library under
    /// `name`, owned by `owner` (`crate::imports::fetch`, `MediaService::bring_in`): its id, and
    /// whether the import made it — else it is one `owner` had.
    pub(crate) async fn import_file(
        &self,
        address: &str,
        hosts: &[String],
        name: String,
        owner: Option<Uuid>,
    ) -> Result<(Uuid, bool)> {
        let actor = self.importing()?;
        let bytes = crate::imports::fetch(self.ctx, address, hosts).await?;
        let stored = self
            .ctx
            .media
            .bring_in(self.ctx, actor, owner, name, &bytes)
            .await?;
        Ok((stored.file.id, !stored.duplicate))
    }

    /// Make the old address `path` lead to `lead` (`crate::paths::keep_address`).
    pub(crate) async fn import_address(
        &self,
        path: &str,
        lead: &crate::paths::LeadsTo,
    ) -> Result<crate::paths::KeptAddress> {
        let actor = self.importing()?;
        crate::paths::keep_address(self.ctx, actor, path, lead).await
    }

    /// Create the empty menu `name`.
    pub(crate) async fn import_menu(&self, name: &str, label: &str) -> Result<Menu> {
        let actor = self.importing()?;
        crate::paths::create_menu(self.ctx, actor, name, label).await
    }

    /// Delete the item or translation `id` that an import made, held to `hold`; the items an
    /// import made that lose a reference to it stay known as they are then.
    async fn undo_item(
        &self,
        (entity_type, type_name): (&str, &str),
        id: Uuid,
        hold: &corlith_entity::DeletionHold,
    ) -> Result<()> {
        let actor = author(self.invoker)?;
        let principal = self.invoker.principal();
        let subtype = items::visible_type(self.ctx, principal, entity_type, type_name).await?;
        // A translation's own id is no item's: its deletion is decided by entity access alone.
        if !self.ctx.entities.get_raw(id).await?.is_translation() {
            items::changeable(self.ctx, principal, &subtype, id, crate::Operation::Delete).await?;
        }
        let moved = hold.rewrites.iter().map(|(id, at)| (*id, *at)).collect();
        let delete = governance::authoring(
            actor,
            principal,
            self.ctx.entity_access.delete_exactly(principal, id, hold),
        );
        crate::imports::moving(moved, delete).await.map(drop)
    }

    /// Undo what `record` says an import made: deleted if it is as the import left it and
    /// nothing else needs it (`circle`: but what the same run made), and its record with it.
    /// Decided and done with the rights the invoker's account has at this moment. What was
    /// decided, as a rollback reports it.
    pub(crate) async fn import_undo(
        &self,
        record: &crate::imports::Record,
        circle: bool,
    ) -> Result<crate::imports::Fate> {
        let invoker = may_undo(self.ctx, self.invoker).await?;
        Writes {
            ctx: self.ctx,
            invoker: &invoker,
        }
        .import_undo_now(record, circle)
        .await
    }

    async fn import_undo_now(
        &self,
        record: &crate::imports::Record,
        circle: bool,
    ) -> Result<crate::imports::Fate> {
        use crate::imports::{Asked, Fate};
        let actor = author(self.invoker)?;
        let asked = if circle { Asked::Circle } else { Asked::Now };
        let fate = crate::imports::fate(self.ctx, record, asked).await?;
        let id = || Uuid::try_parse(&record.target).map_err(Error::internal);
        let done = match &fate {
            Fate::Kept(_) | Fate::Needed(_) => return Ok(fate),
            Fate::Gone => Ok(()),
            Fate::Item(hold) => {
                let (entity_type, name) = record.target_type.split_once('/').unwrap_or_default();
                Box::pin(self.undo_item((entity_type, name), id()?, hold)).await
            }
            Fate::Other => match record.target_kind.as_str() {
                crate::imports::FILE => self
                    .ctx
                    .media
                    .delete(self.ctx, self.invoker.principal(), actor, id()?)
                    .await
                    .map(drop),
                crate::imports::REDIRECT => {
                    crate::paths::delete_redirect(self.ctx, actor, id()?).await
                }
                crate::imports::MENU => match self.ctx.paths.menu(&record.target).await {
                    Ok(menu) if menu.links.is_empty() => {
                        crate::paths::delete_menu_over(self.ctx, actor, menu).await
                    }
                    Ok(_) => Err(Error::conflict("it holds links")),
                    Err(error) => Err(error),
                },
                crate::imports::MENU_LINK => self
                    .change_menu(&record.target_type, &|menu| {
                        crate::imports::without_link(&menu.links, record)
                    })
                    .await
                    .map(drop),
                _ => return Err(Error::internal("an import record of an unknown kind")),
            },
        };
        match done {
            Ok(()) | Err(Error::NotFound(_)) => {}
            Err(Error::AccessDenied(_)) => {
                return Ok(Fate::Kept(
                    "whoever rolls the import back may not delete it",
                ));
            }
            Err(Error::Conflict(_) | Error::Validation(_)) => {
                return Ok(Fate::Needed("something else uses it, or did a moment ago"));
            }
            Err(error) => return Err(error),
        }
        crate::imports::forget(&self.ctx.db, record.id).await?;
        Ok(fate)
    }
}

/// What [`Writes::create_item`] creates: the type, and the item's title, values and state.
#[derive(Debug, Clone)]
pub struct NewItemRequest {
    pub entity_type: String,
    pub subtype: String,
    pub title: String,
    pub fields: serde_json::Map<String, Value>,
    pub published: bool,
    /// Its key (`crate::keys`), if it is given one.
    pub key: Option<String>,
}

/// What [`Writes::change_item`] changes: the item, the revision the plan read, and what to set.
#[derive(Debug, Clone)]
pub struct ItemChangeRequest {
    pub entity_type: String,
    pub subtype: String,
    pub id: Uuid,
    pub expected: Uuid,
    pub title: Option<String>,
    pub fields: serde_json::Map<String, Value>,
    /// A key to give it (`crate::keys`).
    pub set_key: Option<String>,
    /// `set_key` may replace a key it has (retiring that one): the destructive rekey tools only.
    pub replace_key: bool,
}
