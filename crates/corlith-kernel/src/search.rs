//! Site search (`corlith-search`), wired: what is indexed and when, who sees which result.
//!
//! * **Index.** One document per entity row of a searched subtype (originals and translations,
//!   each in its own language): the title and the text of the fields the settings name
//!   (`search.settings`), formatted text reduced to plain text by the sanitiser, compositions
//!   to their words. Written by a background job ([`IndexItem`]) after every save and delete
//!   of a `content` or `term` item (the `entity.*.saved`/`deleted` notifications enqueue it),
//!   rebuilt as a whole by [`Rebuild`] (the admin's action, `corlith search rebuild`, and after
//!   every settings change). A subtype a field access or load handler may hide something of
//!   is indexed by its title only: its fields' text is never stored.
//! * **Every result passes the item's own view decision** ([`run`]): the index proposes rows
//!   (`corlith_search::index`), which are joined into an entity query of the searched type
//!   (`EntityQuery::rows_at`: only an entry of the row's current revision counts) that runs
//!   through `EntityAccess::query` — role permissions and every `restrict_query` handler, in
//!   the database — at most [`MAX_SCANNED`] rows per type; then each row goes through
//!   `EntityAccess::allows` (the access hooks, deny wins; a translation only where its
//!   original is visible). In a language, a row is a result only when it is the version the
//!   searcher is shown in that language (`translation::shown`'s rule).
//! * **Nothing the searcher cannot see decides anything.** Whether a row is a result, its
//!   score, its place in the order and its snippet are computed here from text the searcher
//!   may see (`corlith_search::rank`): for a subtype without field access or load handlers the
//!   index entry of the row's current revision (every field of it is visible to whoever may
//!   view the item), else the title and the text of the fields field access leaves the
//!   searcher, read through the load hooks — and such a subtype is matched on its title alone,
//!   so a hidden field can neither add a result nor move one. The count is the number of
//!   results so decided; no database count is ever shown.
//! * **Input** is bounded (`corlith_search::text`): at most 200 characters, 8 terms of letters
//!   and digits, bound as one value in each database's own syntax. Searches are limited per
//!   client address (and per account when signed in): [`SearchService::admit`].
//! * **Pages** for visitors who are not signed in are cached like every public page, keyed by
//!   the canonical terms, the page and the language (the admin crate's `Site/Search`).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use corlith_api::limits::Buckets;
use corlith_auth::Principal;
use corlith_cache::{Computed, Tag};
use corlith_core::{
    Error, HookBus, Identifier, Permission, Result, ValidationErrors, handler_fn, msg,
};
use corlith_db::{Db, Timestamp};
use corlith_entity::{
    ConfigSchema, Direction, Entity, EntityHook, EntityQuery, FormattedText, Restriction, SortKey,
    Subtype,
};
use corlith_jobs::{Job, JobContext, JobError, Jobs, NewJob, Producer};
use corlith_media::ClientKey;
use corlith_search::document::Source;
use corlith_search::index::{self, Candidates, Scope, SearchIndex};
use corlith_search::rank::{self, Reach, Segment};
use corlith_search::settings::{
    DOCUMENT as SETTINGS_DOCUMENT, SEARCHED_TYPES, SearchSettings, SubtypeFields,
};
use corlith_search::{Document, Terms};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{Actor, Target as AuditTarget};
use crate::module::{Module, Registrar};

/// The module's name (reserved).
pub const SEARCH_MODULE: &str = "search";
/// Choose what is searched (restricted).
pub const SEARCH_ADMINISTER: &str = "search.administer";
/// Audit actions.
pub const SETTINGS_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::SEARCH_SETTINGS_UPDATE;
pub const REBUILD: crate::governance::AuditAction = crate::governance::actions::SEARCH_REBUILD;
/// Most rows one search examines, every searched type together (newest changes first): each
/// is one view decision, which may run access hooks (sixteenth review G7).
pub const MAX_SCANNED: usize = 300;
/// Searches by visitors who are not signed in, in all, a minute and process, while the view
/// decisions of a searched type run access hooks: a plugin access module's budget for
/// anonymous visitors is shared with every anonymous page view, and searches never spend more
/// than this share of it — past it the search answers "too many requests", not the site
/// (sixteenth review G7).
pub const HOOKED_ANONYMOUS_SEARCHES_PER_MINUTE: u32 = 20;
/// Of [`HOOKED_ANONYMOUS_SEARCHES_PER_MINUTE`], what one client address (an IPv4 address or an
/// IPv6 /64) may take a minute, and what its wider network (an IPv4 /24 or an IPv6 /48) may: no
/// one client spends every visitor's share (seventeenth review H4).
pub const HOOKED_SEARCHES_PER_CLIENT: u32 = 4;
pub const HOOKED_SEARCHES_PER_NETWORK: u32 = 8;
/// Searches a client address may start a minute (a signed-in account has its own budget).
pub const SEARCHES_PER_MINUTE: u32 = 30;
/// Searches a signed-in account may start a minute.
pub const ACCOUNT_SEARCHES_PER_MINUTE: u32 = 60;
/// The public search page.
pub const PAGE_PATH: &str = "/search";
/// Most pages of results.
pub const MAX_PAGES: u64 = 50;
/// Where the rebuild records its progress (key/value namespace and key).
const PROGRESS: (&str, &str) = ("search", "rebuild");
/// Times a job indexes a row again because it changed meanwhile.
const MAX_REINDEX: usize = 3;

/// Index one entity row (and an original's translations) as it is stored now; forget it when it
/// is gone.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexItem {
    pub id: Uuid,
}

impl Job for IndexItem {
    const TYPE: &'static str = "search.index";

    fn summary(&self) -> Value {
        json!({ "id": self.id })
    }
}

/// Index every row of the searched types and forget what is no longer searched.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Rebuild {}

impl Job for Rebuild {
    const TYPE: &'static str = "search.rebuild";
    /// It may come late: a pause of its queue holds it back.
    const WAITS_WHILE_PAUSED: bool = true;
}

/// The module: permission, schema, jobs.
#[derive(Debug, Clone, Default)]
pub struct SearchModule {
    producer: Arc<OnceLock<Producer>>,
}

impl SearchModule {
    pub(crate) fn new(producer: Arc<OnceLock<Producer>>) -> Self {
        Self { producer }
    }
}

#[async_trait]
impl Module for SearchModule {
    fn name(&self) -> &'static str {
        SEARCH_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM, crate::jobs::JOBS_MODULE]
    }

    fn migrations(&self) -> &'static [corlith_db::schema::Migration] {
        corlith_search::SCHEMA
    }

    fn permissions(&self) -> Vec<Permission> {
        permissions()
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.job::<IndexItem, _, _>(|job, _context, app| async move {
            index_item(&app, job.id).await.map_err(JobError::retry)
        });
        registrar.job::<Rebuild, _, _>(|_job, context, app| async move {
            rebuild(&app, Some(&context))
                .await
                .map(drop)
                .map_err(JobError::retry)
        });
    }

    fn job_producer(&self, producer: Producer) {
        let _ = self.producer.set(producer);
    }

    /// Searches the `body` of the default content types when they have one.
    async fn install(&self, ctx: &AppContext) -> Result<()> {
        if ctx.config.get(SETTINGS_DOCUMENT).await?.is_some() {
            return Ok(());
        }
        let mut settings = SearchSettings::default();
        for subtype in ctx.subtypes.list(&Identifier::new(crate::CONTENT)?).await? {
            if subtype.field("body").is_some_and(|field| {
                corlith_search::settings::TEXT_TYPES.contains(&field.field_type.as_str())
            }) {
                settings.fields.insert(
                    corlith_search::settings::subtype_key(crate::CONTENT, subtype.name.as_str()),
                    vec![Identifier::new("body")?],
                );
            }
        }
        ctx.config
            .set(
                SETTINGS_DOCUMENT,
                &serde_json::to_value(&settings).map_err(Error::internal)?,
            )
            .await
    }
}

/// The module's permissions.
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::new(
            SEARCH_MODULE,
            SEARCH_ADMINISTER,
            msg!("kernel-search-permission"),
        )
        .description(msg!("kernel-search-permission-description"))
        .restricted(),
    ]
}

// ---------------------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------------------

/// The index of this site and the search budgets of this process.
#[derive(Debug, Clone)]
pub struct SearchService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    index: Arc<dyn SearchIndex>,
    producer: Arc<OnceLock<Producer>>,
    jobs: OnceLock<Jobs>,
    clients: Buckets<ClientKey>,
    accounts: Buckets<Uuid>,
    /// Anonymous searches whose decisions run access hooks ([`HOOKED_ANONYMOUS_SEARCHES_PER_MINUTE`]).
    hooked: Buckets<()>,
    /// The part of that share one client, and one network, may take.
    hooked_clients: Buckets<ClientKey>,
    hooked_networks: Buckets<ClientKey>,
}

impl SearchService {
    /// The service over `db` with the index that fits it ([`index::choose`]).
    pub(crate) async fn new(db: Db, producer: Arc<OnceLock<Producer>>) -> Result<Self> {
        let index = index::choose(&db).await?;
        Ok(Self::with_index(producer, index))
    }

    pub(crate) fn with_index(
        producer: Arc<OnceLock<Producer>>,
        index: Arc<dyn SearchIndex>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                index,
                producer,
                jobs: OnceLock::new(),
                clients: Buckets::per_minute(SEARCHES_PER_MINUTE),
                accounts: Buckets::per_minute(ACCOUNT_SEARCHES_PER_MINUTE),
                hooked: Buckets::per_minute(HOOKED_ANONYMOUS_SEARCHES_PER_MINUTE),
                hooked_clients: Buckets::per_minute(HOOKED_SEARCHES_PER_CLIENT),
                hooked_networks: Buckets::per_minute(HOOKED_SEARCHES_PER_NETWORK),
            }),
        }
    }

    /// The jobs system the save and delete notifications enqueue on.
    pub(crate) fn attach_jobs(&self, jobs: Jobs) {
        let _ = self.inner.jobs.set(jobs);
    }

    /// The index in use (its name for operators).
    pub fn index(&self) -> &Arc<dyn SearchIndex> {
        &self.inner.index
    }

    /// Take one search from the budget of `principal` (an account's own when signed in,
    /// else the client address's — unknown addresses share one); when it is spent, how long
    /// until one is back.
    ///
    /// A visitor who is not signed in also takes from the site's share of anonymous searches
    /// while access hooks decide what the searched types show
    /// ([`HOOKED_ANONYMOUS_SEARCHES_PER_MINUTE`]), of which one client and its network take
    /// only a part ([`HOOKED_SEARCHES_PER_CLIENT`], [`HOOKED_SEARCHES_PER_NETWORK`]).
    pub fn admit(
        &self,
        ctx: &AppContext,
        principal: &Principal,
        client: Option<IpAddr>,
    ) -> std::result::Result<(), Duration> {
        let now = ctx.clock.monotonic();
        match principal.user_id() {
            Some(account) => self.inner.accounts.admit(&account, now),
            None => {
                let key = ClientKey::from(client);
                self.inner.clients.admit(&key, now)?;
                let hooked = SEARCHED_TYPES.iter().any(|entity_type| {
                    Identifier::new(*entity_type)
                        .is_ok_and(|entity_type| ctx.entity_access.access_hooked(&entity_type))
                });
                if hooked {
                    self.inner.hooked_clients.admit(&key, now)?;
                    if let Some(network) = key.network() {
                        self.inner.hooked_networks.admit(&network, now)?;
                    }
                    self.inner.hooked.admit(&(), now)?;
                }
                Ok(())
            }
        }
    }

    /// Queue the index update of row `id` (a failure is logged: a rebuild catches up). Every
    /// save queues its own (no unique key: a save made while an update runs must not be
    /// folded into it), and an update indexes again when the row changed while it ran
    /// ([`index_item`]).
    async fn enqueue_index(&self, id: Uuid) {
        let (Some(jobs), Some(producer)) = (self.inner.jobs.get(), self.inner.producer.get())
        else {
            tracing::warn!(%id, "the search index cannot be updated: no jobs system yet");
            return;
        };
        let job = IndexItem { id };
        let queued = match NewJob::new(producer, &job) {
            Ok(new) => jobs.enqueue(new).await.map(drop),
            Err(error) => Err(error),
        };
        if let Err(error) = queued {
            tracing::warn!(%error, %id, "could not queue a search index update; a rebuild catches up");
        }
    }

    /// Queue an update of the index after every save and delete of a searched item.
    pub(crate) fn register_hooks(&self, hooks: &HookBus) -> Result<()> {
        for entity_type in SEARCHED_TYPES {
            let entity_type = Identifier::new(entity_type)?;
            for event in [EntityHook::Saved, EntityHook::Deleted] {
                let service = self.clone();
                hooks.register(
                    event.for_type(&entity_type),
                    SEARCH_MODULE,
                    HookBus::DEFAULT_PRIORITY,
                    handler_fn(move |payload: Value| {
                        let service = service.clone();
                        async move {
                            if let Some(id) = payload
                                .get("id")
                                .and_then(Value::as_str)
                                .and_then(|id| Uuid::parse_str(id).ok())
                            {
                                service.enqueue_index(id).await;
                            }
                            Ok(Value::Null)
                        }
                    }),
                );
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------

/// The configuration schema of `search.settings`: the document alone.
#[derive(Debug, Clone, Copy, Default)]
pub struct SettingsSchema;

impl ConfigSchema for SettingsSchema {
    fn prefix(&self) -> &str {
        SETTINGS_DOCUMENT
    }

    /// The searched fields and the excluded subtypes, keyed `<entity type>.<subtype>`.
    fn rename_subtype(
        &self,
        name: &str,
        data: &Value,
        rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        let mut data = data.clone();
        let mut changed = false;
        if let Some(Value::Object(fields)) = data.get_mut("fields") {
            let renamed: serde_json::Map<String, Value> = std::mem::take(fields)
                .into_iter()
                .map(|(key, value)| match rename.in_key(&key) {
                    Some(new) => {
                        changed = true;
                        (new, value)
                    }
                    None => (key, value),
                })
                .collect();
            *fields = renamed;
        }
        if let Some(Value::Array(excluded)) = data.get_mut("excluded") {
            for key in excluded.iter_mut() {
                if let Some(new) = key.as_str().and_then(|key| rename.in_key(key)) {
                    *key = Value::String(new);
                    changed = true;
                }
            }
        }
        changed.then(|| (name.to_owned(), data))
    }

    /// The search settings name fields and subtypes: no text to translate.
    fn translatable(&self, _name: &str, _data: &Value) -> Vec<corlith_entity::TranslatableText> {
        Vec::new()
    }

    fn validate(&self, _name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        match serde_json::from_value::<SearchSettings>(data.clone()) {
            Ok(settings) => settings.problems(),
            Err(error) => {
                let mut errors = ValidationErrors::new();
                errors.add(
                    "",
                    msg!("kernel-search-not-settings", error = error.to_string()),
                );
                errors
            }
        }
    }
}

/// The search settings as stored (the defaults without a document, or when it does not
/// parse: logged), cached until a change passes the authority gate.
pub async fn settings(ctx: &AppContext) -> Result<SearchSettings> {
    let load = || async {
        Ok::<_, Error>(match ctx.config.get(SETTINGS_DOCUMENT).await? {
            None => SearchSettings::default(),
            Some(data) => serde_json::from_value(data).unwrap_or_else(|error| {
                tracing::error!(%error, "the search settings are malformed; searching titles only");
                SearchSettings::default()
            }),
        })
    };
    let cached = ctx
        .pages
        .kernel_bin()
        .get_or_compute_json("search.settings", || async {
            Ok(Computed::value(
                load().await?,
                vec![
                    Tag::config(SETTINGS_DOCUMENT)?,
                    crate::pages::authority_tag()?,
                ],
            ))
        })
        .await;
    match cached {
        Ok(Some(settings)) => Ok(settings),
        Ok(None) => load().await,
        Err(error) => {
            tracing::warn!(%error, "the cache failed; reading the search settings directly");
            load().await
        }
    }
}

/// The subtypes of the searched types as the checks need them.
async fn subtype_fields(ctx: &AppContext) -> Result<Vec<SubtypeFields>> {
    let mut out = Vec::new();
    for entity_type in SEARCHED_TYPES {
        for subtype in ctx.subtypes.list(&Identifier::new(entity_type)?).await? {
            out.push(fields_of(&subtype));
        }
    }
    Ok(out)
}

fn fields_of(subtype: &Subtype) -> SubtypeFields {
    SubtypeFields {
        entity_type: subtype.entity_type.to_string(),
        subtype: subtype.name.to_string(),
        fields: subtype
            .fields
            .iter()
            .map(|field| (field.name.to_string(), field.field_type.to_string()))
            .collect(),
    }
}

/// Store `settings` as `actor` (`search.administer`), checked against the site's subtypes,
/// audited [`SETTINGS_UPDATE`] with before and after; the index is rebuilt afterwards.
pub async fn save_settings(
    ctx: &AppContext,
    actor: &Actor,
    settings: SearchSettings,
) -> Result<SearchSettings> {
    settings
        .problems_against(&subtype_fields(ctx).await?)
        .into_result()?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, SEARCH_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = config.get(SETTINGS_DOCUMENT).await?;
    config
        .set(
            SETTINGS_DOCUMENT,
            &serde_json::to_value(&settings).map_err(Error::internal)?,
        )
        .await?;
    drop(config);
    lock.record(
        actor,
        SETTINGS_UPDATE,
        AuditTarget::config(SETTINGS_DOCUMENT),
        json!({ "before": before, "after": settings }),
    )
    .await?;
    lock.release().await?;
    if let Ok(tag) = Tag::config(SETTINGS_DOCUMENT)
        && let Err(error) = ctx.cache.invalidate_tags(&[tag]).await
    {
        tracing::warn!(%error, "the cache invalidation after a search settings change failed; it stays pending");
    }
    queue_rebuild(ctx).await?;
    Ok(settings)
}

/// A configuration import's search settings, checked against the subtypes they name (the
/// imported version when the import has one, else the stored one); content types the site does
/// not have are left out of the check (they are not searched).
pub(crate) fn check_import(
    documents: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
) -> Result<()> {
    let Some(data) = documents.get(SETTINGS_DOCUMENT) else {
        return Ok(());
    };
    // A malformed document is refused by the schema with its own message.
    let Ok(settings) = serde_json::from_value::<SearchSettings>(data.clone()) else {
        return Ok(());
    };
    let mut subtypes: BTreeMap<String, SubtypeFields> = BTreeMap::new();
    for (name, data) in stored.iter().chain(documents.iter()) {
        if !name.starts_with("subtype.") {
            continue;
        }
        if let Ok(subtype) = serde_json::from_value::<Subtype>(data.clone())
            && SEARCHED_TYPES.contains(&subtype.entity_type.as_str())
        {
            subtypes.insert(name.clone(), fields_of(&subtype));
        }
    }
    let subtypes: Vec<SubtypeFields> = subtypes.into_values().collect();
    // A content type the settings name but the site does not have (deleted by this import, or
    // renamed) is simply not searched, as at run time; the fields of those it has must hold text.
    let mut settings = settings;
    let known = |key: &String| {
        subtypes.iter().any(|subtype| {
            corlith_search::settings::subtype_key(&subtype.entity_type, &subtype.subtype) == *key
        })
    };
    settings.fields.retain(|key, _| known(key));
    settings.excluded.retain(known);
    let mut errors = ValidationErrors::new();
    for (key, messages) in settings.problems_against(&subtypes).iter() {
        for message in messages {
            errors.add(
                SETTINGS_DOCUMENT,
                msg!("kernel-problem-at", key = key, problem = message.current()),
            );
        }
    }
    errors
        .into_result()
        .map_err(crate::config_transfer::on_archive)
}

// ---------------------------------------------------------------------------------------
// Documents
// ---------------------------------------------------------------------------------------

/// Whether a handler may hide something of `subtype`'s items from some viewer: field access
/// (`view_fields`) or `load` handlers at any scope (a closed bus counts as yes). Such a subtype
/// is indexed and matched by its title only.
pub fn guarded(ctx: &AppContext, subtype: &Subtype) -> bool {
    if ctx.display.field_access_hooked(subtype) {
        return true;
    }
    let names = [
        EntityHook::Load.name().to_owned(),
        EntityHook::Load.for_type(&subtype.entity_type),
        EntityHook::Load.for_subtype(&subtype.entity_type, &subtype.name),
    ];
    !matches!(ctx.hooks.idle(names.iter().map(String::as_str)), Ok(true))
}

/// The plain text of the words of a composition value.
fn composition_text(value: &Value) -> String {
    use corlith_composition::Composition;
    let Some(composition) = Composition::from_value(value) else {
        return String::new();
    };
    let mut out: Vec<String> = Vec::new();
    for (part, _) in composition.walk() {
        for runs in part.inline() {
            out.push(runs.iter().map(|run| run.text.as_str()).collect());
        }
        out.extend(words_of(part).into_iter().map(str::to_owned));
    }
    out.join("\n")
}

/// The words a visitor reads (or hears) of `part` that are not inline text, in the order they are
/// shown; what is inside it has its own. Names for the page's authors and settings are no words.
fn words_of(part: &corlith_composition::model::Part) -> Vec<&str> {
    use corlith_composition::model::Part;
    fn both<'a>(first: &'a str, second: &'a Option<String>) -> Vec<&'a str> {
        std::iter::once(first).chain(second.as_deref()).collect()
    }
    match part {
        Part::Code { text, .. } | Part::ShapeText { text, .. } | Part::Hint { text, .. } => {
            vec![text]
        }
        Part::Image { alt, .. } => vec![alt],
        Part::Quote { citation, .. } => citation.as_deref().into_iter().collect(),
        Part::File { description, .. } => description.as_deref().into_iter().collect(),
        Part::Group { label, .. } | Part::Rating { label, .. } => {
            label.as_deref().into_iter().collect()
        }
        Part::Separator { text, .. } => text.as_deref().into_iter().collect(),
        Part::Icon { alt, .. } => alt.as_deref().into_iter().collect(),
        Part::Button {
            text, second_text, ..
        } => both(text, second_text),
        Part::Video { title, .. } | Part::Audio { title, .. } => vec![title],
        Part::Notice { title, .. } => title.as_deref().into_iter().collect(),
        Part::Tabs { label, items, .. } | Part::Slides { label, items, .. } => {
            std::iter::once(label.as_str())
                .chain(items.iter().map(|item| item.title.as_str()))
                .collect()
        }
        Part::Accordion { items, .. } => items.iter().map(|item| item.title.as_str()).collect(),
        Part::Flip { items, .. } => items.iter().map(|item| item.title.as_str()).collect(),
        Part::SidePanel { button, label, .. } => vec![button, label],
        Part::Counter {
            before,
            after,
            label,
            ..
        } => [before, after, label]
            .into_iter()
            .filter_map(|text| text.as_deref())
            .collect(),
        Part::Progress { label, .. } => vec![label],
        Part::Chart { title, rows, .. } => std::iter::once(title.as_str())
            .chain(rows.iter().map(|row| row.label.as_str()))
            .collect(),
        Part::Gallery { items, .. } => items
            .iter()
            .flat_map(|item| {
                std::iter::once(item.alt.as_str())
                    .chain(item.groups.iter().flatten().map(String::as_str))
            })
            .collect(),
        Part::Compare { before, after, .. } => {
            vec![&before.alt, &before.label, &after.alt, &after.label]
        }
        Part::Map { places, .. } => places
            .iter()
            .flat_map(|place| both(&place.name, &place.text))
            .collect(),
        Part::ChangingText {
            before,
            words,
            after,
            ..
        } => before
            .iter()
            .chain(words)
            .chain(after)
            .map(String::as_str)
            .collect(),
        // Their words are other items' or the site's, or a package's settings.
        Part::Listing { .. }
        | Part::Menu { .. }
        | Part::Terms { .. }
        | Part::Search { .. }
        | Part::Trail { .. }
        | Part::Site { .. }
        | Part::Item { .. }
        | Part::Piece { .. }
        | Part::Embed { .. } => Vec::new(),
        // Inline text only, or none.
        Part::Paragraph { .. }
        | Part::Heading { .. }
        | Part::List { .. }
        | Part::Table { .. }
        | Part::IconList { .. }
        | Part::Columns { .. }
        | Part::Box { .. }
        | Part::Spacer { .. }
        | Part::Countdown { .. } => Vec::new(),
    }
}

/// The plain text of `values` for `fields` of `subtype` (fields of other types, and missing
/// values, give nothing): text as written, formatted text rendered by its format and reduced
/// to plain text, compositions to their words.
pub async fn text_of(
    ctx: &AppContext,
    subtype: &Subtype,
    values: &serde_json::Map<String, Value>,
    fields: &[Identifier],
) -> String {
    let mut out: Vec<String> = Vec::new();
    for name in fields {
        let (Some(definition), Some(value)) =
            (subtype.field(name.as_str()), values.get(name.as_str()))
        else {
            continue;
        };
        let items: Vec<&Value> = match value {
            Value::Array(items) => items.iter().collect(),
            other => vec![other],
        };
        for item in items {
            match definition.field_type.as_str() {
                "text" | "long_text" => {
                    if let Some(text) = item.as_str() {
                        out.push(text.to_owned());
                    }
                }
                "formatted_text" => {
                    if let Some(text) = FormattedText::from_value(item) {
                        match ctx.text.render(&text).await.plain_text() {
                            Ok(plain) => out.push(plain),
                            Err(error) => {
                                tracing::warn!(%error, field = %name, "formatted text could not be read as plain text; not indexed");
                            }
                        }
                    }
                }
                "composition" => out.push(composition_text(item)),
                _ => {}
            }
        }
    }
    out.join("\n\n")
}

/// The document of `row` (as stored) under `settings`, as the site sees it: `None` when its
/// subtype is not searched or gone. A translation takes its original's shared values.
pub async fn document_for(
    ctx: &AppContext,
    settings: &SearchSettings,
    row: &Entity,
) -> Result<Option<Document>> {
    if !settings.searches(row.entity_type.as_str(), row.subtype.as_str()) {
        return Ok(None);
    }
    let subtype = match ctx.subtypes.get(&row.entity_type, &row.subtype).await {
        Ok(subtype) => subtype,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let (mut values, source_revision) = match row.translation_of {
        None => (row.fields.clone(), None),
        Some(original_id) => {
            let original = match ctx.entities.get_raw(original_id).await {
                Ok(original) => original,
                Err(Error::NotFound(_)) => return Ok(None),
                Err(error) => return Err(error),
            };
            let mut values = row.fields.clone();
            for field in subtype.fields.iter().filter(|field| !field.per_language) {
                match original.fields.get(field.name.as_str()) {
                    Some(value) => {
                        values.insert(field.name.to_string(), value.clone());
                    }
                    None => {
                        values.remove(field.name.as_str());
                    }
                }
            }
            (values, Some(original.revision_id))
        }
    };
    let fields: Vec<Identifier> = if guarded(ctx, &subtype) {
        Vec::new()
    } else {
        settings
            .fields_of(row.entity_type.as_str(), row.subtype.as_str())
            .to_vec()
    };
    // What a design keeps back is never indexed: it can neither find, move nor quote a result.
    crate::design::render::withhold(&ctx.entities, &subtype, row.item_id(), &mut values).await?;
    let body = text_of(ctx, &subtype, &values, &fields).await;
    Ok(Some(Document::new(
        Source {
            entity_id: row.id,
            item_id: row.item_id(),
            entity_type: row.entity_type.clone(),
            subtype: row.subtype.clone(),
            language: row.language.clone(),
            revision_id: row.revision_id,
            source_revision,
            fields,
        },
        &row.title,
        &body,
    )))
}

/// Write `row`'s document (or forget it when its subtype is not searched).
async fn index_row(ctx: &AppContext, settings: &SearchSettings, row: &Entity) -> Result<()> {
    let index = ctx.search.index();
    match document_for(ctx, settings, row).await? {
        Some(document) => index.store(&ctx.db, &document).await,
        None => index.remove(&ctx.db, &[row.id]).await,
    }
}

/// The tag of everything cached from the index (the search pages): the index's own job
/// changes the index after the write that queued it, so what was cached in between — a search
/// page rendered before the item was indexed again — is invalidated once the index changed
/// (twenty-ninth review V6, found by the cache harness: a page cached before the job ran kept
/// its old results until the next unrelated change).
pub const INDEX_TAG: &str = "search:index";

/// The job: index row `id` as stored now (an original with its translations), again while it
/// changes meanwhile (at most [`MAX_REINDEX`] times); forget it when it is gone. What was cached
/// from the index is invalidated after ([`INDEX_TAG`]).
pub async fn index_item(ctx: &AppContext, id: Uuid) -> Result<()> {
    let indexed = index_item_now(ctx, id).await;
    index_changed(ctx).await;
    indexed
}

/// Invalidate what was cached from the index ([`INDEX_TAG`]); a failure stays pending (reads
/// miss until it lands).
async fn index_changed(ctx: &AppContext) {
    let invalidated = match Tag::new(INDEX_TAG) {
        Ok(tag) => ctx.cache.invalidate_tags(&[tag]).await,
        Err(error) => Err(error),
    };
    if let Err(error) = invalidated {
        tracing::warn!(%error, "could not invalidate what was cached from the search index");
    }
}

async fn index_item_now(ctx: &AppContext, id: Uuid) -> Result<()> {
    let settings = settings(ctx).await?;
    for _ in 0..MAX_REINDEX {
        let row = match ctx.entities.get_raw(id).await {
            Ok(row) => row,
            Err(Error::NotFound(_)) => return ctx.search.index().remove(&ctx.db, &[id]).await,
            Err(error) => return Err(error),
        };
        index_row(ctx, &settings, &row).await?;
        if !row.is_translation() {
            for translation in crate::language::translation::translations_of(ctx, &row).await? {
                index_row(ctx, &settings, &translation).await?;
            }
        }
        match ctx.entities.get_raw(id).await {
            Ok(now) if now.revision_id == row.revision_id => return Ok(()),
            Ok(_) => continue,
            Err(Error::NotFound(_)) => return ctx.search.index().remove(&ctx.db, &[id]).await,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Rebuilding
// ---------------------------------------------------------------------------------------

async fn set_progress(ctx: &AppContext, progress: &Value) {
    let saved = match Identifier::new(PROGRESS.0) {
        Ok(namespace) => ctx.kv.namespace(namespace).set(PROGRESS.1, progress).await,
        Err(error) => Err(error),
    };
    if let Err(error) = saved {
        tracing::warn!(%error, "could not record the progress of the search rebuild");
    }
}

/// The progress of the last rebuild (`SearchRebuild` of docs/PAGES.md), if any.
pub async fn rebuild_status(ctx: &AppContext) -> Result<Option<Value>> {
    ctx.kv
        .namespace(Identifier::new(PROGRESS.0)?)
        .get(PROGRESS.1)
        .await
}

async fn queue_rebuild(ctx: &AppContext) -> Result<()> {
    let producer = ctx
        .search
        .inner
        .producer
        .get()
        .ok_or_else(|| Error::internal("the search module has no job producer"))?
        .clone();
    ctx.jobs
        .jobs()
        .enqueue(NewJob::new(&producer, &Rebuild::default())?.unique_key(REBUILD.name()))
        .await?;
    set_progress(
        ctx,
        &json!({
            "state": "queued", "total": 0, "done": 0,
            "started_at": null, "finished_at": null, "error": null,
        }),
    )
    .await;
    Ok(())
}

/// Queue a rebuild as `actor` (`search.administer`), audited [`REBUILD`]. One runs at a time.
pub async fn enqueue_rebuild(ctx: &AppContext, actor: &Actor) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    lock.require(actor, SEARCH_ADMINISTER).await?;
    lock.record(
        actor,
        REBUILD,
        AuditTarget::config(SETTINGS_DOCUMENT),
        json!({}),
    )
    .await?;
    lock.release().await?;
    queue_rebuild(ctx).await
}

/// Rebuild now, in this process, as `actor` (`search.administer`; the command line's operator
/// holds every permission), audited [`REBUILD`]. Returns the rows indexed.
pub async fn rebuild_as(ctx: &AppContext, actor: &Actor) -> Result<u64> {
    let lock = ctx.governance.lock().await?;
    lock.require(actor, SEARCH_ADMINISTER).await?;
    lock.record(
        actor,
        REBUILD,
        AuditTarget::config(SETTINGS_DOCUMENT),
        json!({ "inline": true }),
    )
    .await?;
    lock.release().await?;
    rebuild(ctx, None).await
}

/// Index every row of the searched types, then forget the documents this run did not write
/// (rows deleted or no longer searched). Progress is recorded as it goes. Returns the rows
/// indexed.
pub async fn rebuild(ctx: &AppContext, context: Option<&JobContext>) -> Result<u64> {
    let started = Utc::now();
    let since = Timestamp::now();
    let progress = |state: &str, total: u64, done: u64, error: Option<&str>| {
        json!({
            "state": state, "total": total, "done": done, "started_at": started,
            "finished_at": (state == "done" || state == "failed").then(Utc::now),
            "error": error,
        })
    };
    let outcome = async {
        let settings = settings(ctx).await?;
        let mut done = 0u64;
        let mut total = 0u64;
        for entity_type in SEARCHED_TYPES {
            let query = EntityQuery::new(Identifier::new(entity_type)?)
                .every_row()
                .sort(SortKey::CreatedAt, Direction::Asc)
                .limit(corlith_entity::MAX_LIMIT);
            let mut offset = 0u64;
            loop {
                let page = ctx
                    .entities
                    .storage()
                    .query(&query.clone().offset(offset))
                    .await?;
                if offset == 0 {
                    total += page.total;
                }
                if page.items.is_empty() {
                    break;
                }
                for row in &page.items {
                    if context.is_some_and(JobContext::is_cancelled) {
                        return Err(Error::conflict("the rebuild was cancelled"));
                    }
                    index_row(ctx, &settings, row).await?;
                    done += 1;
                }
                offset += page.items.len() as u64;
                set_progress(ctx, &progress("running", total, done, None)).await;
            }
        }
        loop {
            let old = index::written_before(&ctx.db, since, 500).await?;
            if old.is_empty() {
                break;
            }
            ctx.search.index().remove(&ctx.db, &old).await?;
        }
        Ok::<_, Error>((total, done))
    }
    .await;
    index_changed(ctx).await;
    match outcome {
        Ok((total, done)) => {
            set_progress(ctx, &progress("done", total.max(done), done, None)).await;
            Ok(done)
        }
        Err(error) => {
            set_progress(
                ctx,
                &progress("failed", 0, 0, Some(&error.public_message())),
            )
            .await;
            Err(error)
        }
    }
}

// ---------------------------------------------------------------------------------------
// Searching
// ---------------------------------------------------------------------------------------

/// Which languages a search looks in.
#[derive(Debug, Clone, Copy)]
pub enum Languages<'a> {
    /// The versions shown in one language (originals written in it — and those written before
    /// languages when it is the site language — and translations into it).
    One(&'a str),
    /// Every row the searcher may view, whatever its language (the admin).
    Every,
}

/// What a search is asked for.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// What the searcher typed (read by `Terms::parse`: bounded).
    pub text: &'a str,
    /// The page, from 0 (at most [`MAX_PAGES`]` - 1`).
    pub page: u64,
    /// Results per page (the settings' when `None`), at most 50.
    pub page_size: Option<u32>,
    pub languages: Languages<'a>,
    /// Only items of this entity type.
    pub entity_type: Option<&'a str>,
    /// Only items of this subtype.
    pub subtype: Option<&'a str>,
    /// Only published (`true`) or unpublished (`false`) rows.
    pub status: Option<bool>,
    /// A further restriction of the rows, applied in the database with the others (the
    /// admin content list's review stage).
    pub restriction: Option<&'a Restriction>,
}

/// One result.
#[derive(Debug, Clone)]
pub struct Hit {
    /// The item (its original's id).
    pub item_id: Uuid,
    /// The row found (an original or a translation), as stored.
    pub row: Entity,
    /// The title as the searcher sees it, the words holding a term marked.
    pub title: Vec<Segment>,
    /// Text around the first hit, from what the searcher may see.
    pub snippet: Vec<Segment>,
    pub score: u32,
}

/// One page of results.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// Results in all (of the rows examined: see [`MAX_SCANNED`]).
    pub total: u64,
    /// The page shown, from 0.
    pub page: u64,
    pub page_size: u32,
    pub more: bool,
    pub terms: Terms,
}

impl Found {
    /// How many pages there are, at most [`MAX_PAGES`].
    pub fn pages(&self) -> u64 {
        last_page(self.total, self.page_size) + 1
    }
}

/// The last page (from 0) of `total` results in pages of `size`, at most [`MAX_PAGES`]` - 1`.
pub fn last_page(total: u64, size: u32) -> u64 {
    (total.saturating_sub(1) / u64::from(size.max(1))).min(MAX_PAGES - 1)
}

/// The subtypes a search covers, per entity type: matched on title and body, or title only.
#[derive(Debug, Default)]
struct Plan {
    open: Vec<String>,
    title_only: Vec<String>,
    subtypes: BTreeMap<String, Subtype>,
}

async fn plan(
    ctx: &AppContext,
    settings: &SearchSettings,
    entity_type: &str,
    only: Option<&str>,
) -> Result<Plan> {
    let mut plan = Plan::default();
    for subtype in ctx.subtypes.list(&Identifier::new(entity_type)?).await? {
        if !settings.searches(entity_type, subtype.name.as_str())
            || only.is_some_and(|only| only != subtype.name.as_str())
        {
            continue;
        }
        if guarded(ctx, &subtype) {
            plan.title_only.push(subtype.name.to_string());
        } else {
            plan.open.push(subtype.name.to_string());
        }
        plan.subtypes.insert(subtype.name.to_string(), subtype);
    }
    Ok(plan)
}

/// A candidate decided: its score and what is shown.
struct Decided {
    hit: Hit,
    updated_at: DateTime<Utc>,
}

/// Search for `principal` (see the module documentation).
pub async fn run(ctx: &AppContext, principal: &Principal, request: &Request<'_>) -> Result<Found> {
    let settings = settings(ctx).await?;
    let terms = Terms::parse(request.text);
    let page_size = request
        .page_size
        .unwrap_or(settings.page_size)
        .clamp(1, corlith_search::settings::MAX_PAGE_SIZE);
    let page = request.page.min(MAX_PAGES - 1);
    let mut found = Found {
        page,
        page_size,
        terms: terms.clone(),
        ..Found::default()
    };
    if terms.is_empty() {
        return Ok(found);
    }
    let languages = ctx.languages.settings().await?;
    let langs: Option<Vec<String>> = match request.languages {
        Languages::Every => None,
        Languages::One(code) => {
            let mut codes = vec![code.to_owned()];
            if code == languages.default {
                codes.push(corlith_paths::schema::NO_LANGUAGE.to_owned());
            }
            Some(codes)
        }
    };
    let language_enabled = match request.languages {
        Languages::Every => true,
        Languages::One(code) => languages
            .language(code)
            .is_some_and(|language| language.enabled),
    };
    let mut decided: Vec<Decided> = Vec::new();
    let mut items: HashSet<Uuid> = HashSet::new();
    // One budget of rows (of view decisions) for the whole search, not one per type.
    let mut scanned = 0usize;
    for entity_type in SEARCHED_TYPES {
        if request
            .entity_type
            .is_some_and(|wanted| wanted != entity_type)
        {
            continue;
        }
        let plan = plan(ctx, &settings, entity_type, request.subtype).await?;
        if plan.subtypes.is_empty() {
            continue;
        }
        let scope = Scope {
            entity_type,
            languages: langs.as_deref(),
            open: &plan.open,
            title_only: &plan.title_only,
        };
        let mut query = EntityQuery::new(Identifier::new(entity_type)?)
            .every_row()
            .subtypes(
                plan.subtypes
                    .keys()
                    .filter_map(|name| Identifier::new(name.as_str()).ok()),
            )
            .sort(SortKey::UpdatedAt, Direction::Desc);
        if let Some(codes) = &langs {
            query = query.languages(codes.iter().cloned());
        }
        if let Some(status) = request.status {
            query = query.status(status);
        }
        if let Some(restriction) = request.restriction {
            query = query.restrict(restriction.clone());
        }
        let mut revisions: Option<BTreeMap<Uuid, Uuid>> = None;
        query = match ctx
            .search
            .index()
            .candidates(&ctx.db, &terms, &scope)
            .await?
        {
            Candidates::Rows(statement) => query.rows_at(*statement),
            Candidates::Pairs(mut pairs) => {
                pairs.truncate(index::MAX_PAIRS);
                revisions = Some(pairs.iter().copied().collect());
                query.restrict(Restriction::Ids(pairs.iter().map(|(id, _)| *id).collect()))
            }
        };
        let mut position = 0u64;
        while scanned < MAX_SCANNED {
            let batch =
                u32::try_from((MAX_SCANNED - scanned).min(corlith_entity::MAX_LIMIT as usize))
                    .unwrap_or(corlith_entity::MAX_LIMIT);
            let rows = ctx
                .entity_access
                .query(principal, query.clone().limit(batch).offset(position))
                .await;
            let rows = match rows {
                // The database could not read what the words were made into (sixteenth review
                // G17): nothing is found. A database that does not answer stays an error.
                Err(error) if corlith_db::is_refused_text(&error) => {
                    tracing::error!(%error, "a search was read as finding nothing");
                    break;
                }
                rows => rows?,
            };
            if rows.items.is_empty() {
                break;
            }
            scanned += rows.items.len();
            position += rows.items.len() as u64;
            let mut stored = ctx
                .entities
                .get_many_raw(&rows.items.iter().map(|row| row.id).collect::<Vec<_>>())
                .await?;
            // As the query ordered them.
            let order: BTreeMap<Uuid, usize> = rows
                .items
                .iter()
                .enumerate()
                .map(|(at, row)| (row.id, at))
                .collect();
            stored.sort_by_key(|row| order.get(&row.id).copied().unwrap_or(usize::MAX));
            if let Some(revisions) = &revisions {
                stored.retain(|row| revisions.get(&row.id) == Some(&row.revision_id));
            }
            decide_rows(
                ctx,
                principal,
                &settings,
                &plan,
                &terms,
                &stored,
                language_enabled,
                &mut items,
                &mut decided,
            )
            .await?;
            if position >= rows.total {
                break;
            }
        }
    }
    decided.sort_by(|a, b| {
        b.hit
            .score
            .cmp(&a.hit.score)
            .then(b.updated_at.cmp(&a.updated_at))
            .then(a.hit.item_id.cmp(&b.hit.item_id))
    });
    found.total = decided.len() as u64;
    found.page = page.min(last_page(found.total, page_size));
    let start = usize::try_from(found.page * u64::from(page_size)).unwrap_or(usize::MAX);
    let end = start.saturating_add(page_size as usize).min(decided.len());
    found.more = end < decided.len() && found.page + 1 < MAX_PAGES;
    found.hits = decided
        .into_iter()
        .skip(start)
        .take(end.saturating_sub(start))
        .map(|decided| decided.hit)
        .collect();
    Ok(found)
}

/// Decide `rows` (restricted in the database already, as stored, in order): the item's own
/// view decision, one result per item, the check on visible text.
#[allow(clippy::too_many_arguments)]
async fn decide_rows(
    ctx: &AppContext,
    principal: &Principal,
    settings: &SearchSettings,
    plan: &Plan,
    terms: &Terms,
    rows: &[Entity],
    language_enabled: bool,
    items: &mut HashSet<Uuid>,
    decided: &mut Vec<Decided>,
) -> Result<()> {
    let documents: BTreeMap<Uuid, index::Stored> =
        index::documents(&ctx.db, &rows.iter().map(|row| row.id).collect::<Vec<_>>())
            .await?
            .into_iter()
            .map(|document| (document.entity_id, document))
            .collect();
    // Decided for all the rows at once: a search costs the same however many rows match.
    let asked: Vec<Entity> = rows
        .iter()
        .filter(|row| {
            !items.contains(&row.item_id())
                && plan.subtypes.contains_key(row.subtype.as_str())
                // A translation into a language that is not shown is never the version shown.
                && (language_enabled || !row.is_translation())
        })
        .cloned()
        .collect();
    let viewable = ctx.entity_access.viewable_ids(principal, &asked).await?;
    for row in &asked {
        if items.contains(&row.item_id()) || !viewable.contains(&row.id) {
            continue;
        }
        let Some(subtype) = plan.subtypes.get(row.subtype.as_str()) else {
            continue;
        };
        let open = plan.open.iter().any(|name| name == row.subtype.as_str());
        let shown = if open {
            open_text(ctx, settings, row, documents.get(&row.id)).await?
        } else {
            guarded_text(ctx, principal, settings, subtype, row).await?
        };
        let Some((title, body, reach)) = shown else {
            continue;
        };
        let (title_terms, body_terms) = corlith_search::document::terms_of(&title, &body);
        let Some(score) = rank::score(terms, &title_terms, &body_terms, reach) else {
            continue;
        };
        items.insert(row.item_id());
        decided.push(Decided {
            updated_at: row.updated_at,
            hit: Hit {
                item_id: row.item_id(),
                row: row.clone(),
                title: rank::title_segments(&title, terms),
                snippet: rank::snippet(&body, terms),
                score: score.0,
            },
        });
    }
    Ok(())
}

/// The title and body of `row` of an open subtype (every field visible to whoever may view
/// it): its stored document when that was written for its current revision, settings and
/// (for a translation) its original's current revision; else built now.
async fn open_text(
    ctx: &AppContext,
    settings: &SearchSettings,
    row: &Entity,
    stored: Option<&index::Stored>,
) -> Result<Option<(String, String, Reach)>> {
    let expected = corlith_search::document::field_list(
        settings.fields_of(row.entity_type.as_str(), row.subtype.as_str()),
    );
    let mut fresh = stored
        .filter(|document| document.revision_id == row.revision_id && document.fields == expected);
    if let (Some(document), Some(original_id)) = (fresh, row.translation_of) {
        let original = ctx.entities.get_raw(original_id).await?;
        if document.source_revision != Some(original.revision_id) {
            fresh = None;
        }
    }
    if let Some(document) = fresh {
        return Ok(Some((
            document.title.clone(),
            document.body.clone(),
            Reach::TitleAndBody,
        )));
    }
    Ok(document_for(ctx, settings, row)
        .await?
        .map(|document| (document.title, document.body, Reach::TitleAndBody)))
}

/// The title and body of `row` of a guarded subtype as `principal` sees it: through the load
/// hooks and field access (a translation completed with what they may see of its original),
/// matched on the title only.
async fn guarded_text(
    ctx: &AppContext,
    principal: &Principal,
    settings: &SearchSettings,
    subtype: &Subtype,
    row: &Entity,
) -> Result<Option<(String, String, Reach)>> {
    let loaded = ctx.entities.get(row.id).await?;
    let mut version = if row.is_translation() {
        match crate::language::translation::completed(ctx, principal, row, &loaded).await? {
            Some(version) => version,
            None => return Ok(None),
        }
    } else {
        let visible: BTreeSet<String> = ctx.display.visible_fields(principal, row, subtype).await?;
        let mut version = loaded;
        version.fields.retain(|name, _| visible.contains(name));
        version
    };
    crate::design::render::withhold(&ctx.entities, subtype, row.item_id(), &mut version.fields)
        .await?;
    let body = text_of(
        ctx,
        subtype,
        &version.fields,
        settings.fields_of(row.entity_type.as_str(), row.subtype.as_str()),
    )
    .await;
    let body = corlith_search::document::Document::new(
        Source {
            entity_id: row.id,
            item_id: row.item_id(),
            entity_type: row.entity_type.clone(),
            subtype: row.subtype.clone(),
            language: row.language.clone(),
            revision_id: row.revision_id,
            source_revision: None,
            fields: Vec::new(),
        },
        &version.title,
        &body,
    );
    Ok(Some((body.title, body.body, Reach::TitleOnly)))
}

/// The tags of a search page: the settings, every searched type's lists and the authority tag
/// (what decides who sees what); the page is keyed by the decision epoch too.
pub fn tags(hits: &[Hit]) -> Result<Vec<Tag>> {
    let mut tags = vec![
        Tag::config(SETTINGS_DOCUMENT)?,
        crate::pages::authority_tag()?,
        Tag::new(INDEX_TAG)?,
    ];
    for entity_type in SEARCHED_TYPES {
        tags.push(Tag::entity_list(&Identifier::new(entity_type)?));
    }
    for hit in hits {
        tags.push(Tag::entity(&hit.row.entity_type, hit.item_id));
    }
    Ok(tags)
}

/// The results of `found` as the search page and the web API describe them, each with its
/// address in language `code` for `principal` (`SearchResult` of docs/PAGES.md).
pub async fn describe(
    ctx: &AppContext,
    principal: &Principal,
    found: &Found,
    code: &str,
) -> Result<Vec<Value>> {
    let mut hrefs = serde_json::Map::new();
    for entity_type in SEARCHED_TYPES {
        let ids: Vec<Uuid> = found
            .hits
            .iter()
            .filter(|hit| hit.row.entity_type.as_str() == entity_type)
            .map(|hit| hit.item_id)
            .collect();
        if !ids.is_empty() {
            hrefs
                .extend(crate::listings::addresses(ctx, principal, entity_type, &ids, code).await?);
        }
    }
    Ok(found
        .hits
        .iter()
        .map(|hit| {
            json!({
                "id": hit.item_id,
                "entity_type": hit.row.entity_type,
                "subtype": hit.row.subtype,
                "language": hit.row.language,
                "title": hit.title,
                "snippet": hit.snippet,
                "href": hrefs.get(&hit.item_id.hyphenated().to_string()),
            })
        })
        .collect())
}

/// The status operators see: the index in use, documents stored, the last rebuild.
pub async fn status(ctx: &AppContext) -> Result<Value> {
    Ok(json!({
        "index": ctx.search.index().name(),
        "documents": index::count(&ctx.db).await?,
        "rebuild": rebuild_status(ctx).await?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_bounded() {
        assert_eq!(last_page(0, 10), 0);
        assert_eq!(last_page(10, 10), 0);
        assert_eq!(last_page(11, 10), 1);
        assert_eq!(last_page(u64::MAX, 1), MAX_PAGES - 1);
        let found = Found {
            total: 25,
            page_size: 10,
            ..Found::default()
        };
        assert_eq!(found.pages(), 3);
    }

    #[test]
    fn compositions_give_their_words() {
        let value = json!({ "parts": [
            { "kind": "heading", "id": "h1", "level": 2, "text": [{ "text": "Hello" }] },
            { "kind": "paragraph", "id": "p1", "text": [{ "text": "Read " }, { "text": "this" }] },
            { "kind": "code", "id": "c1", "text": "let x = 1;" },
            { "kind": "group", "id": "g1", "label": "Box", "parts": [
                { "kind": "quote", "id": "q1", "text": [{ "text": "Quoted" }], "citation": "Someone" }
            ] }
        ] });
        let text = composition_text(&value);
        for word in [
            "Hello",
            "Read this",
            "let x = 1;",
            "Box",
            "Quoted",
            "Someone",
        ] {
            assert!(text.contains(word), "{word} in {text}");
        }
        assert_eq!(composition_text(&json!({ "nonsense": true })), "");
    }

    /// The words of the kinds only a designed field has are found; names and settings are not.
    #[test]
    fn the_words_of_designed_parts_are_searched() {
        let file = "018f0000-0000-7000-8000-000000000001";
        let text = composition_text(&json!({
            "design": { "version": 1, "parts": { "b": { "name": "notaword" } } },
            "parts": [
                { "kind": "button", "id": "b", "text": "wordbutton", "second_text": "wordsecond" },
                { "kind": "tabs", "id": "t", "label": "wordtabs", "items": [
                    { "id": "i1", "title": "wordtab", "parts": [
                        { "kind": "notice", "id": "n", "tone": "success", "title": "wordnotice", "text": [{ "text": "wordsaid" }] } ] } ] },
                { "kind": "accordion", "id": "a", "level": null, "items": [{ "id": "i2", "title": "wordpanel", "parts": [] }] },
                { "kind": "side_panel", "id": "s", "button": "wordopens", "side": "end", "label": "wordside", "parts": [] },
                { "kind": "hint", "id": "h", "text": "wordhint", "parts": [] },
                { "kind": "counter", "id": "c", "from": 0, "to": 5, "before": "wordbefore", "label": "wordcount" },
                { "kind": "chart", "id": "ch", "form": "pie", "title": "wordchart", "rows": [{ "label": "wordrow", "value": 1 }] },
                { "kind": "gallery", "id": "g", "items": [{ "id": "i3", "file": file, "alt": "wordpicture", "caption": [{ "text": "wordcaption" }] }] },
                { "kind": "compare", "id": "co", "before": { "file": file, "alt": "wordold", "label": "wordwas" }, "after": { "file": file, "alt": "wordnew", "label": "wordis" } },
                { "kind": "map", "id": "m", "zoom": 3, "places": [{ "name": "wordplace", "latitude": 0, "longitude": 0, "text": "wordthere" }] },
                { "kind": "changing_text", "id": "w", "before": "wordfirst", "words": ["wordone", "wordtwo"], "how": "faded" },
                { "kind": "countdown", "id": "cd", "until": "2030-01-01T00:00:00Z", "units": ["days"], "then": { "text": [{ "text": "wordover" }] } },
            ],
        }));
        for word in [
            "wordbutton",
            "wordsecond",
            "wordtabs",
            "wordtab",
            "wordnotice",
            "wordsaid",
            "wordpanel",
            "wordopens",
            "wordside",
            "wordhint",
            "wordbefore",
            "wordcount",
            "wordchart",
            "wordrow",
            "wordpicture",
            "wordcaption",
            "wordold",
            "wordwas",
            "wordnew",
            "wordis",
            "wordplace",
            "wordthere",
            "wordfirst",
            "wordone",
            "wordtwo",
            "wordover",
        ] {
            assert!(text.contains(word), "{word}: {text}");
        }
        for not in ["notaword", "success", "faded", file] {
            assert!(!text.contains(not), "{not}: {text}");
        }
    }

    #[test]
    fn settings_documents_are_checked_alone() {
        let schema = SettingsSchema;
        assert_eq!(schema.prefix(), SETTINGS_DOCUMENT);
        assert!(
            schema
                .validate(SETTINGS_DOCUMENT, &json!({}), None)
                .is_empty()
        );
        assert!(
            !schema
                .validate(SETTINGS_DOCUMENT, &json!({ "page_size": 0 }), None)
                .is_empty()
        );
        assert!(
            !schema
                .validate(SETTINGS_DOCUMENT, &json!({ "unknown": 1 }), None)
                .is_empty()
        );
        let permissions = permissions();
        assert_eq!(permissions.len(), 1);
        assert!(permissions[0].restricted);
    }
}
