//! What a tool's body is handed in place of the site (thirty-eighth review AE3, AE4): a view
//! that reads only, for its plan ([`Reads`]), and a handle whose writes act as its bound invoker
//! through the authority gate, for its commit ([`Writes`]). Neither gives the body the site's
//! context, its database pool, the gate's transaction or a service that can write, and
//! neither takes an actor from the body: each acts as the invoker the executor bound.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use corlith_auth::{NewRole, Role, User, UserQuery, UserStatus};
use corlith_core::{Error, Result};
use corlith_entity::{Entity, EntityQuery, Page, Revision, Subtype};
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
use crate::items::{self, Save};
use crate::jobs::{DueReport, JobCount, JobFilter, JobInfo};
use crate::language::exchange;

/// Who may read the audit log (declared by the administration module).
const AUDIT_VIEW: &str = "audit.view";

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
    ) -> corlith_tools::Half<'a, Result<Option<Invoker>>> {
        Box::pin(async move {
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
    /// now (never past its scope): secrets redacted but for the command-line operator.
    pub async fn exported_configuration(&self) -> Result<BTreeMap<String, Value>> {
        let actor = self.invoker.actor();
        let authority = governance::authority_now(self.ctx, actor).await?;
        crate::config_transfer::export_documents_within(self.ctx, &authority, actor.is_operator())
            .await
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

    /// Every check of the site's health ([`crate::doctor`]).
    pub async fn examined(&self) -> Vec<crate::doctor::Check> {
        crate::doctor::examine(self.ctx).await
    }

    /// What differs between `files` and the configuration the invoker administers: never a
    /// secret's value.
    pub async fn compared_configuration(
        &self,
        files: &Documents,
    ) -> Result<Vec<crate::config_transfer::DocumentDifference>> {
        let authority = governance::authority_now(self.ctx, self.invoker.actor()).await?;
        crate::config_transfer::compare(self.ctx, &authority, files).await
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

    /// Menu `name`, as stored (not found if there is none).
    pub async fn menu(&self, name: &str) -> Result<Menu> {
        self.ctx.paths.menu(name).await
    }
}

/// The accounts, what the site keeps for itself, its records and its wording.
impl Reads<'_> {
    /// Make `change` as the invoker in the gate's own transaction and roll it back: the refusal
    /// the real change would meet, and nothing kept (a tool's `Preview::rehearse`).
    pub(crate) async fn rehearse_change(&self, change: Change<'_>) -> Result<()> {
        accounts::rehearse(self.ctx, self.invoker.actor(), change).await
    }

    /// One page of the accounts `query` selects, each with its roles, and how many match.
    pub async fn accounts(&self, query: &UserQuery) -> Result<(Vec<(User, Vec<String>)>, i64)> {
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
        let (sessions, complete) = crate::principal::sessions_of(self.ctx, id).await?;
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
        &ctx.db,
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
        governance::import_config_in(self.ctx, &importer(self.invoker), documents, false, scope)
            .await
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
        self.create_item_made(request, None).await
    }

    /// [`create_item`](Self::create_item) for an item made at `created_at`, when given (needs
    /// `content.set_dates`; an import's).
    pub(crate) async fn create_item_made(
        &self,
        request: NewItemRequest,
        created_at: Option<chrono::DateTime<chrono::Utc>>,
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
        let mut log = key.as_ref().map_or_else(
            || "Created".to_owned(),
            |key| crate::keys::Keying::log_for(key, true),
        );
        // A date that is not now is said where the revision's hash covers it.
        if let Some(created_at) = created_at {
            principal.require(crate::content_files::SET_DATES)?;
            log = format!(
                "{log}; its creation date set to {}",
                created_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            );
        }
        let create = ctx.entity_access.create_made(
            principal,
            save.subtype.entity_type.clone(),
            save.subtype.name.clone(),
            save.edit,
            None,
            (&log, created_at),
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

    /// Make `save` — a change of an item, decided as the invoker just now — as the invoker,
    /// giving it `key` (and whether that may replace a key it has: the re-key tools only):
    /// nothing is written when it changes nothing (`None`).
    async fn save_change(
        &self,
        save: Save,
        key: Option<(corlith_core::Identifier, bool)>,
    ) -> Result<Option<Entity>> {
        let actor = author(self.invoker)?;
        let (Some(stored), Some(expected)) = (&save.stored, save.expected) else {
            return Err(Error::internal("a change of an item without the item"));
        };
        if save.changes.is_empty() {
            return Ok(None);
        }
        let principal = self.invoker.principal();
        let log = key.as_ref().map_or_else(
            || "Updated".to_owned(),
            |(key, _)| crate::keys::Keying::log_for(key, false),
        );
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
        let saved = self
            .save_change(save.clone(), key.map(|key| (key, request.replace_key)))
            .await?;
        Ok((save, saved))
    }

    /// Publish (`true`) or unpublish item `id` (`crate::items::published_item`, decided again
    /// now): the save made, or `None` when it already was so.
    pub async fn publish_item(
        &self,
        entity_type: &str,
        type_name: &str,
        id: Uuid,
        published: bool,
    ) -> Result<(Save, Option<Entity>)> {
        author(self.invoker)?;
        let principal = self.invoker.principal();
        let subtype = items::visible_type(self.ctx, principal, entity_type, type_name).await?;
        let save = items::published_item(self.ctx, principal, &subtype, id, published).await?;
        let saved = self.save_change(save.clone(), None).await?;
        Ok((save, saved))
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

    /// Remove item `id` (and what a `cascade` reference removes with it) as the invoker, held to
    /// revision `expected` — the one the plan read (`crate::items::delete`: a reference's refusal
    /// names no referrer): each removal is recorded in the audit log as made by the bound actor.
    pub async fn remove_item(
        &self,
        (entity_type, type_name): (&str, &str),
        id: Uuid,
        expected: Uuid,
    ) -> Result<Entity> {
        let actor = author(self.invoker)?;
        let principal = self.invoker.principal();
        let subtype = items::visible_type(self.ctx, principal, entity_type, type_name).await?;
        items::changeable(self.ctx, principal, &subtype, id, crate::Operation::Delete).await?;
        governance::authoring(
            actor,
            principal,
            items::delete(self.ctx, principal, id, Some(expected)),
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
