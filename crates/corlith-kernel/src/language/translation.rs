//! Translations of items.
//!
//! # Storage: one row per language version, no second path
//!
//! A translation is an entity of the same type and bundle whose `translation_of` names the
//! original (`corlith-entity`, migration `0002_translations`; at most one per original and
//! language). It holds its own title, published state and the values of the bundle's
//! **per-language** fields; **shared** fields live on the original only — the entity crate
//! refuses a shared value in a translation — so no translation can carry or change one. Every
//! save of a translation is an ordinary save through the one pipeline: revisions, hooks,
//! access, reference integrity, file usage, compositions and formatted text all hold per
//! language, with the saving principal as the author of the values (the format permission,
//! the media writer rule and `hook_introduced` apply unchanged). Deleting an original deletes
//! its translations with it (each through `predelete`, in the same transaction).
//!
//! # Showing an item in a language
//!
//! [`shown`] picks the version a visitor sees in the request's language: the translation in
//! that language when the visitor may view it, else each fallback language in turn, else the
//! original; never a version the visitor may not view. Viewing a translation needs viewing
//! its original as well (decided in [`crate::EntityAccess`]: a translation is visible,
//! editable and listable only where its original is, for the same principal). A translation
//! is shown *completed* ([`completed`]) with the original's shared values, under the item's
//! identity (the original's id) and in its own language; a value — shared or per-language —
//! only when the viewer may see that field on the translation *and* on the original (field
//! access decides a translation on its original as well: [`crate::display::visible_fields`]).
//! Listings read originals only and replace each by its version ([`localize`]).
//!
//! # State
//!
//! [`TRANSLATIONS`] keeps, per translation, the language it was translated from and whether
//! it is **outdated**: the original's title or per-language values changed since the
//! translation was last saved by a translator.

use std::collections::BTreeMap;

use corlith_auth::Principal;
use corlith_core::{Error, HookBus, MachineName, Result, handler_fn};
use corlith_db::Db;
use corlith_db::Timestamp;
use corlith_db::schema::{Column, Index, Migration, Step, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_entity::{Bundle, BundleStore, Entity, EntityHook, EntityQuery};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use super::{LANGUAGE_MODULE, LanguageSettings, RequestLanguage};
use crate::access::{EntityEdit, Operation, Target};
use crate::context::AppContext;
use crate::module::Registrar;

/// The translation state table.
pub const TRANSLATIONS: &str = "entity_translations";

const STATE_TABLE: Table = Table::new(TRANSLATIONS)
    .columns(&[
        Column::new("translation_id", Type::Uuid),
        Column::new("original_id", Type::Uuid),
        Column::new("langcode", Type::Text { max: Some(12) }),
        // The language it was translated from (the original's, or another translation's).
        Column::new("source_langcode", Type::Text { max: Some(12) }),
        // The original's revision when a translator last saved it.
        Column::new("based_on", Type::Uuid).nullable(),
        Column::new("outdated", Type::Bool),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["translation_id"]);

/// The module's schema.
pub const MIGRATIONS: &[Migration] = &[Migration::new(
    LANGUAGE_MODULE,
    "0001_create_translations",
    &[
        Step::CreateTable(STATE_TABLE),
        Step::CreateIndex(Index::new(
            "entity_translations_original_idx",
            TRANSLATIONS,
            &["original_id"],
        )),
    ],
)];

/// The module's hooks are registered with the application (they need its storage): see
/// [`register_hooks`].
pub(crate) fn register(_registrar: &mut Registrar) {}

tokio::task_local! {
    static CURRENT: RequestLanguage;
}

/// The language of the request this task serves (set by [`super::resolve::resolve`] through
/// [`within`]); `None` outside a request.
pub fn current() -> Option<RequestLanguage> {
    CURRENT.try_with(Clone::clone).ok()
}

/// Run `work` with `language` as the [`current`] language.
pub async fn within<F: std::future::Future>(language: RequestLanguage, work: F) -> F::Output {
    CURRENT.scope(language, work).await
}

/// One translation's state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslationState {
    pub translation_id: Uuid,
    pub original_id: Uuid,
    pub langcode: String,
    pub source_langcode: String,
    pub based_on: Option<Uuid>,
    pub outdated: bool,
}

type StateRow = (Uuid, Uuid, String, String, Option<Uuid>, bool);

/// The states of `original`'s translations.
pub async fn states(db: &Db, original: Uuid) -> Result<Vec<TranslationState>> {
    let rows: Vec<StateRow> = db
        .fetch_all(
            &Query::select()
                .columns([
                    "translation_id",
                    "original_id",
                    "langcode",
                    "source_langcode",
                    "based_on",
                    "outdated",
                ])
                .from(TRANSLATIONS)
                .and_where(Expr::col("original_id").eq(original))
                .order_by("langcode", Order::Asc)
                .to_owned(),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(
            |(translation_id, original_id, langcode, source_langcode, based_on, outdated)| {
                TranslationState {
                    translation_id,
                    original_id,
                    langcode,
                    source_langcode,
                    based_on,
                    outdated,
                }
            },
        )
        .collect())
}

/// Record `translation`'s state after a translator saved it.
async fn record(
    db: &Db,
    translation: &Entity,
    source_langcode: &str,
    based_on: Uuid,
    outdated: bool,
) -> Result<()> {
    let Some(original) = translation.translation_of else {
        return Ok(());
    };
    let statement = Query::insert()
        .into_table(TRANSLATIONS)
        .columns([
            "translation_id",
            "original_id",
            "langcode",
            "source_langcode",
            "based_on",
            "outdated",
            "updated_at",
        ])
        .values([
            translation.id.into(),
            original.into(),
            translation.langcode.clone().into(),
            source_langcode.to_owned().into(),
            based_on.into(),
            outdated.into(),
            Timestamp::now().into(),
        ])
        .map_err(Error::internal)?
        .on_conflict(corlith_db::upsert(
            &["translation_id"],
            &["source_langcode", "based_on", "outdated", "updated_at"],
        ))
        .to_owned();
    db.execute(&statement).await.map(drop)
}

/// Mark every translation of `original` outdated.
async fn mark_outdated(db: &Db, original: Uuid) -> Result<()> {
    db.execute(
        &Query::update()
            .table(TRANSLATIONS)
            .values([
                ("outdated", Expr::val(true)),
                ("updated_at", Expr::val(Timestamp::now())),
            ])
            .and_where(Expr::col("original_id").eq(original))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Forget the state of a deleted entity (a translation, or an original's translations).
async fn forget(db: &Db, id: Uuid) -> Result<()> {
    db.execute(
        &Query::delete()
            .from_table(TRANSLATIONS)
            .and_where(
                Expr::col("translation_id")
                    .eq(id)
                    .or(Expr::col("original_id").eq(id)),
            )
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Whether `before` and `after` (an original before and after a save) differ in what a
/// translation translates: the title or a per-language field.
fn translated_part_changed(before: &Entity, after: &Entity, bundle: &Bundle) -> bool {
    before.title != after.title
        || bundle
            .fields
            .iter()
            .filter(|field| field.per_language)
            .any(|field| {
                before.fields.get(field.name.as_str()) != after.fields.get(field.name.as_str())
            })
}

/// The state hooks (provider `language`): an original whose translated part changed marks
/// its translations outdated (`entity.updated`); a deleted entity's state goes with it
/// (`entity.deleted`). Notifications after commit; a failure is logged (the state is a hint
/// for translators, never an access decision).
pub(crate) fn register_hooks(hooks: &HookBus, db: Db, bundles: BundleStore) {
    {
        let db = db.clone();
        hooks.register(
            EntityHook::Updated.name(),
            LANGUAGE_MODULE,
            HookBus::DEFAULT_PRIORITY,
            handler_fn(move |payload: Value| {
                let (db, bundles) = (db.clone(), bundles.clone());
                async move {
                    let after: Option<Entity> = serde_json::from_value(payload.clone()).ok();
                    let before: Option<Entity> = payload
                        .get("original")
                        .and_then(|original| serde_json::from_value(original.clone()).ok());
                    if let (Some(after), Some(before)) = (after, before)
                        && !after.is_translation()
                        && let Ok(bundle) = bundles.get(&after.entity_type, &after.bundle).await
                        && translated_part_changed(&before, &after, &bundle)
                        && let Err(error) = mark_outdated(&db, after.id).await
                    {
                        tracing::warn!(%error, id = %after.id, "could not mark translations outdated");
                    }
                    Ok(Value::Null)
                }
            }),
        );
    }
    hooks.register(
        EntityHook::Deleted.name(),
        LANGUAGE_MODULE,
        HookBus::DEFAULT_PRIORITY,
        handler_fn(move |payload: Value| {
            let db = db.clone();
            async move {
                if let Some(id) = payload
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| Uuid::parse_str(id).ok())
                    && let Err(error) = forget(&db, id).await
                {
                    tracing::warn!(%error, %id, "could not forget a translation's state");
                }
                Ok(Value::Null)
            }
        }),
    );
}

/// The language an original is written in: its code, or the site language for an item
/// written before languages existed (`und`).
pub fn original_language(original: &Entity, settings: &LanguageSettings) -> String {
    if settings.language(&original.langcode).is_some() {
        original.langcode.clone()
    } else {
        settings.default.clone()
    }
}

/// Every stored translation of `original` (as stored, every language).
pub async fn translations_of(ctx: &AppContext, original: &Entity) -> Result<Vec<Entity>> {
    if original.is_translation() {
        return Ok(Vec::new());
    }
    Ok(ctx
        .entities
        .storage()
        .query(
            &EntityQuery::new(original.entity_type.clone())
                .translations_of([original.id])
                .limit(corlith_entity::MAX_LIMIT),
        )
        .await?
        .items)
}

/// `original`'s stored translation into `code`, if any.
pub async fn translation_in(
    ctx: &AppContext,
    original: &Entity,
    code: &str,
) -> Result<Option<Entity>> {
    if original.is_translation() {
        return Ok(None);
    }
    Ok(ctx
        .entities
        .storage()
        .query(
            &EntityQuery::new(original.entity_type.clone())
                .translations_of([original.id])
                .langcodes([code.to_owned()])
                .limit(1),
        )
        .await?
        .items
        .pop())
}

/// `translation` completed for display: the shared fields of `bundle` take `original`'s
/// values, and the item's identity (the original's id and creation time) is kept; the
/// title, published state, language, revision and per-language values are the
/// translation's. No access decision: only [`completed`] calls it.
fn complete(translation: &Entity, original: &Entity, bundle: &Bundle) -> Entity {
    let mut shown = translation.clone();
    for field in bundle.fields.iter().filter(|field| !field.per_language) {
        match original.fields.get(field.name.as_str()) {
            Some(value) => {
                shown.fields.insert(field.name.to_string(), value.clone());
            }
            None => {
                shown.fields.remove(field.name.as_str());
            }
        }
    }
    shown.id = original.id;
    shown.translation_of = None;
    shown.created_at = original.created_at;
    shown
}

/// The language pages are built in now — the current request's, else the site language — and
/// the site's languages.
pub async fn now(ctx: &AppContext) -> Result<(String, LanguageSettings)> {
    wanted(ctx, None).await
}

/// The language `request` asks for, else the current request's, else the site language.
async fn wanted(ctx: &AppContext, language: Option<&str>) -> Result<(String, LanguageSettings)> {
    let settings = ctx.languages.settings().await?;
    let code = match language {
        Some(code) => code.to_owned(),
        None => current().map_or_else(|| settings.default.clone(), |language| language.code),
    };
    Ok((code, settings))
}

/// The version of the item `original` (as stored) that `principal` sees in `language` (the
/// current request's when `None`), after the `load` hooks and completed with the original's
/// shared values (see the module documentation): `None` when no version may be viewed.
pub async fn shown(
    ctx: &AppContext,
    principal: &Principal,
    original: &Entity,
    language: Option<&str>,
) -> Result<Option<Entity>> {
    if original.is_translation() {
        return Ok(None);
    }
    let (code, settings) = wanted(ctx, language).await?;
    let written_in = original_language(original, &settings);
    let mut translations: BTreeMap<String, Entity> = BTreeMap::new();
    if settings.languages.len() > 1 && code != written_in {
        for translation in translations_of(ctx, original).await? {
            translations.insert(translation.langcode.clone(), translation);
        }
    }
    for step in settings.chain(&code) {
        if step == written_in {
            break;
        }
        let Some(translation) = translations.get(&step) else {
            continue;
        };
        if !settings
            .language(&step)
            .is_some_and(|language| language.enabled)
        {
            continue;
        }
        if ctx
            .entity_access
            .allows(principal, Operation::View, &Target::entity(translation))
            .await?
        {
            let loaded = ctx.entities.get(translation.id).await?;
            return completed(ctx, principal, translation, &loaded).await;
        }
    }
    if ctx
        .entity_access
        .allows(principal, Operation::View, &Target::entity(original))
        .await?
    {
        return Ok(Some(ctx.entities.get(original.id).await?));
    }
    Ok(None)
}

/// Translation `stored` (as stored) shown as its item to `principal`: `version` (its values to
/// show — the translation after the `load` hooks, or an unsaved working copy of it) completed
/// with the original's shared values (see the module documentation). `None` when the
/// principal may not view the original: nothing of it is filled in then. Every reader that
/// shows a translation as its item goes through here.
pub async fn completed(
    ctx: &AppContext,
    principal: &Principal,
    stored: &Entity,
    version: &Entity,
) -> Result<Option<Entity>> {
    let Some(original_id) = stored.translation_of else {
        return Ok(Some(version.clone()));
    };
    let original = match ctx.entities.get_raw(original_id).await {
        Ok(original) => original,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    if !ctx
        .entity_access
        .allows(principal, Operation::View, &Target::entity(&original))
        .await?
    {
        return Ok(None);
    }
    let bundle = ctx
        .bundles
        .get(&original.entity_type, &original.bundle)
        .await?;
    let base = ctx.entities.get(original.id).await?;
    // Field access on the translation, which is decided on its original as well (fourteenth
    // review E1: one decision for shared and per-language fields alike).
    let visible = ctx
        .display
        .visible_fields(principal, stored, &bundle)
        .await?;
    let mut shown = complete(version, &base, &bundle);
    shown
        .fields
        .retain(|name, _| bundle.field(name).is_some() && visible.contains(name));
    Ok(Some(shown))
}

/// Item `id`'s page entity for `principal` in the current request's language: the version
/// [`shown`] picks, or not found (so is a translation's own id: its page is its item's, see
/// [`translation_page`]).
pub async fn load_shown(ctx: &AppContext, principal: &Principal, id: Uuid) -> Result<Entity> {
    let stored = ctx.entities.get_raw(id).await?;
    let not_found = || Error::not_found(format!("{} entity", stored.entity_type));
    if stored.is_translation() {
        return Err(not_found());
    }
    shown(ctx, principal, &stored, None)
        .await?
        .ok_or_else(not_found)
}

/// Each of `items` (originals, as a listing read them for `principal`) replaced by the version
/// `principal` sees in the current request's language; an item whose only visible version is
/// the original stays as listed.
pub async fn localize(
    ctx: &AppContext,
    principal: &Principal,
    items: Vec<Entity>,
) -> Result<Vec<Entity>> {
    localize_in(ctx, principal, items, None).await
}

/// [`localize`] in `language` (the current request's when `None`).
pub async fn localize_in(
    ctx: &AppContext,
    principal: &Principal,
    items: Vec<Entity>,
    language: Option<&str>,
) -> Result<Vec<Entity>> {
    let settings = ctx.languages.settings().await?;
    if settings.languages.len() < 2 {
        return Ok(items);
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let stored = ctx.entities.get_raw(item.id).await?;
        match shown(ctx, principal, &stored, language).await? {
            Some(version) if version.langcode != stored.langcode => out.push(version),
            _ => out.push(item),
        }
    }
    Ok(out)
}

/// Whether `principal` may be shown item `id`'s alias in language `code`'s slot: only when the
/// item has a translation into `code` that `principal` may view (fourteenth review E3: a
/// translation's alias, generated from its title, would otherwise name an unpublished or
/// hidden version to everyone). The site-wide slot (`und`) is not a language's.
pub async fn slot_shown(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    code: &str,
) -> Result<bool> {
    if code == corlith_paths::schema::NO_LANGUAGE {
        return Ok(false);
    }
    let original = match ctx.entities.get_raw(id).await {
        Ok(original) => original,
        Err(Error::NotFound(_)) => return Ok(false),
        Err(error) => return Err(error),
    };
    let Some(translation) = translation_in(ctx, &original, code).await? else {
        return Ok(false);
    };
    ctx.entity_access
        .allows(principal, Operation::View, &Target::entity(&translation))
        .await
}

/// The path of item `id` in language `code` for `principal`, decoded and without the
/// language's URL prefix: its alias in that language when `principal` may see that version
/// ([`slot_shown`]), else its site-wide alias, else `/content/<id>`. **Every address of an item
/// in a language is built here** (links, menus, the switcher, `hreflang`, the sitemap,
/// redirects, a page's own path and pieces' conditions).
pub async fn path_for(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    code: &str,
) -> Result<String> {
    Ok(alias_for(ctx, principal, id, code)
        .await?
        .unwrap_or_else(|| format!("/content/{}", id.hyphenated())))
}

/// The alias [`path_for`] answers, if the item has one `principal` may be shown.
pub async fn alias_for(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    code: &str,
) -> Result<Option<String>> {
    if code != corlith_paths::schema::NO_LANGUAGE
        && let Some(alias) = ctx.paths.alias_of_in(id, code).await?
        && slot_shown(ctx, principal, id, code).await?
    {
        return Ok(Some(alias));
    }
    ctx.paths.alias_of(id).await
}

/// The address of each of `ids` in language `code` for `principal`, as [`path_for`], spelled
/// for a link (encoded) and without the language's prefix.
pub async fn addresses_for(
    ctx: &AppContext,
    principal: &Principal,
    ids: &[Uuid],
    code: &str,
) -> Result<std::collections::HashMap<Uuid, String>> {
    let mut found = ctx.paths.addresses(ids).await?;
    if code != corlith_paths::schema::NO_LANGUAGE {
        let translated = ctx
            .paths
            .store()
            .aliases_of(crate::CONTENT, ids, code)
            .await?;
        for (id, path) in translated {
            if slot_shown(ctx, principal, id, code).await? {
                found.insert(id, corlith_paths::encode(&path));
            }
        }
    }
    Ok(found)
}

/// The address of item `id` in language `code` for `principal` ([`path_for`]), with the
/// language's URL prefix — spelled for a link.
pub async fn address(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    code: &str,
) -> Result<String> {
    let settings = ctx.languages.settings().await?;
    let path = corlith_paths::encode(&path_for(ctx, principal, id, code).await?);
    Ok(settings.localized_path(code, &path))
}

/// `/content/<id>` of a translation row: the address of its item in its language, when
/// `principal` may view the translation (anything else answers as the item's page would:
/// not found). `None` when `id` is not a translation.
pub async fn translation_page(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
) -> Result<Option<String>> {
    let stored = match ctx.entities.get_raw(id).await {
        Ok(stored) => stored,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let Some(original) = stored.translation_of else {
        return Ok(None);
    };
    ctx.entity_access
        .authorize(principal, Operation::View, &Target::entity(&stored))
        .await?;
    Ok(Some(
        address(ctx, principal, original, &stored.langcode).await?,
    ))
}

/// What the translation overview shows of one language.
#[derive(Debug, Clone, Serialize)]
pub struct LanguageRow {
    pub code: String,
    pub name: String,
    pub enabled: bool,
    /// The original is written in this language.
    pub original: bool,
    /// The translation into this language, when there is one the principal may see.
    pub translation: Option<TranslationRow>,
    /// The principal may add a translation into this language (there is none yet).
    pub can_add: bool,
}

/// One translation in the overview.
#[derive(Debug, Clone, Serialize)]
pub struct TranslationRow {
    pub id: Uuid,
    pub title: String,
    pub published: bool,
    pub source_langcode: Option<String>,
    pub outdated: bool,
    pub can_edit: bool,
    pub can_delete: bool,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// The translation overview of item `id` for `principal`: one row per configured language.
/// The principal must be able to see the original; translations it may not see are shown as
/// missing only when it could not add them either (no existence is revealed).
pub async fn overview(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
) -> Result<(Entity, Vec<LanguageRow>)> {
    let original = ctx.entities.get_raw(id).await?;
    if original.is_translation() {
        return Err(Error::not_found(format!("{} entity", original.entity_type)));
    }
    ctx.entity_access
        .authorize(principal, Operation::View, &Target::entity(&original))
        .await?;
    let settings = ctx.languages.settings().await?;
    let written_in = original_language(&original, &settings);
    let mut translations: BTreeMap<String, Entity> = translations_of(ctx, &original)
        .await?
        .into_iter()
        .map(|translation| (translation.langcode.clone(), translation))
        .collect();
    let states: BTreeMap<Uuid, TranslationState> = states(&ctx.db, original.id)
        .await?
        .into_iter()
        .map(|state| (state.translation_id, state))
        .collect();
    let grants = crate::access::Grants::of(principal);
    let edits_original = ctx
        .entity_access
        .allows(principal, Operation::Update, &Target::entity(&original))
        .await?;
    let mut rows = Vec::new();
    for language in &settings.languages {
        let is_original = language.code == written_in;
        let may_add = !is_original
            && (edits_original
                || grants.can_translate(
                    &original.entity_type,
                    &original.bundle,
                    original.owner_id,
                    &language.code,
                ));
        let translation = match translations.remove(&language.code) {
            Some(translation)
                if ctx
                    .entity_access
                    .allows(principal, Operation::View, &Target::entity(&translation))
                    .await? =>
            {
                let state = states.get(&translation.id);
                Some(TranslationRow {
                    id: translation.id,
                    title: translation.title.clone(),
                    published: translation.status,
                    source_langcode: state.map(|state| state.source_langcode.clone()),
                    outdated: state.is_some_and(|state| state.outdated),
                    can_edit: ctx
                        .entity_access
                        .allows(principal, Operation::Update, &Target::entity(&translation))
                        .await?,
                    can_delete: ctx
                        .entity_access
                        .allows(principal, Operation::Delete, &Target::entity(&translation))
                        .await?,
                    updated_at: translation.updated_at,
                })
            }
            Some(_) => None,
            None => None,
        };
        rows.push(LanguageRow {
            code: language.code.clone(),
            name: language.name.clone(),
            enabled: language.enabled,
            original: is_original,
            can_add: may_add && translation.is_none(),
            translation,
        });
    }
    Ok((original, rows))
}

/// Add a translation of item `original_id` into `code` as `principal`, translated from
/// `source` (the original's language, or a language the item has a translation in): see
/// [`crate::EntityAccess::create_translation`] for who may and what it holds. `code` must be
/// a configured language other than the original's.
pub async fn add(
    ctx: &AppContext,
    principal: &Principal,
    original_id: Uuid,
    code: &str,
    source: Option<&str>,
    edit: EntityEdit,
) -> Result<Entity> {
    let settings = ctx.languages.settings().await?;
    if settings.language(code).is_none() {
        return Err(Error::invalid(
            "language",
            "is not one of the site's languages",
        ));
    }
    let original = ctx.entities.get_raw(original_id).await?;
    let written_in = original_language(&original, &settings);
    if code == written_in {
        return Err(Error::invalid(
            "language",
            "is the language of the original",
        ));
    }
    // Translated from the original's language or from one the item has a translation in
    // (thirteenth review D21): checked before anything is written.
    let source = source.unwrap_or(&written_in).to_owned();
    if source != written_in
        && (source == code || translation_in(ctx, &original, &source).await?.is_none())
    {
        return Err(Error::invalid(
            "source",
            "is not the language of the original or of one of its translations",
        ));
    }
    let created = ctx
        .entity_access
        .create_translation(principal, original_id, code, edit)
        .await?;
    record(&ctx.db, &created, &source, original.revision_id, false).await?;
    Ok(created)
}

/// Save translation `id` (edited at `expected_revision`) as `principal` through the ordinary
/// update (its access, field access and author rules); the translation is current again
/// unless `keep_outdated`.
pub async fn save(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    expected_revision: Uuid,
    edit: EntityEdit,
    keep_outdated: bool,
) -> Result<Entity> {
    save_moving(
        ctx,
        principal,
        id,
        expected_revision,
        edit,
        keep_outdated,
        None,
    )
    .await
}

/// [`save`], making move `request` too (a content type with review stages).
pub async fn save_moving(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    expected_revision: Uuid,
    edit: EntityEdit,
    keep_outdated: bool,
    request: Option<&crate::stages::items::MoveRequest>,
) -> Result<Entity> {
    let stored = ctx.entities.get_raw(id).await?;
    let Some(original_id) = stored.translation_of else {
        return Err(Error::not_found(format!("{} entity", stored.entity_type)));
    };
    let saved = ctx
        .entity_access
        .update_moving(principal, id, expected_revision, edit, request)
        .await?;
    let original = ctx.entities.get_raw(original_id).await?;
    let settings = ctx.languages.settings().await?;
    let previous = states(&ctx.db, original_id)
        .await?
        .into_iter()
        .find(|state| state.translation_id == id);
    let source = previous.as_ref().map_or_else(
        || original_language(&original, &settings),
        |state| state.source_langcode.clone(),
    );
    let outdated = keep_outdated && previous.is_some_and(|state| state.outdated);
    record(&ctx.db, &saved, &source, original.revision_id, outdated).await?;
    Ok(saved)
}

/// The machine name of `entity_type` (for queries).
pub fn type_name(entity_type: &str) -> Result<MachineName> {
    MachineName::new(entity_type)
}

#[cfg(test)]
mod tests {
    use super::*;
    use corlith_entity::FieldDefinition;
    use serde_json::json;

    fn name(text: &str) -> MachineName {
        MachineName::new(text).expect("valid")
    }

    fn entity(id: Uuid, langcode: &str, fields: Value) -> Entity {
        let Value::Object(fields) = fields else {
            panic!("an object")
        };
        Entity {
            id,
            entity_type: name("content"),
            bundle: name("article"),
            title: format!("title {langcode}"),
            status: true,
            owner_id: None,
            langcode: langcode.into(),
            fields,
            revision_id: Uuid::now_v7(),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            translation_of: None,
            stage: None,
            pending: None,
        }
    }

    fn bundle() -> Bundle {
        Bundle::new(name("content"), name("article"), "Article")
            .with_field(FieldDefinition::new(name("body"), "Body", name("text")).per_language(true))
            .with_field(FieldDefinition::new(name("image"), "Image", name("text")))
            .with_field(FieldDefinition::new(name("note"), "Note", name("text")))
    }

    #[test]
    fn a_translation_is_completed_with_the_shared_values_under_the_items_identity() {
        let original = entity(
            Uuid::now_v7(),
            "en",
            json!({ "body": "Hello", "image": "pic", "note": "n" }),
        );
        let mut translation = entity(
            Uuid::now_v7(),
            "fr",
            json!({ "body": "Bonjour", "note": "x" }),
        );
        translation.translation_of = Some(original.id);
        let shown = complete(&translation, &original, &bundle());
        assert_eq!(shown.id, original.id);
        assert_eq!(shown.translation_of, None);
        assert_eq!(shown.langcode, "fr");
        assert_eq!(shown.title, "title fr");
        assert_eq!(shown.revision_id, translation.revision_id);
        // Per-language from the translation; shared from the original (a stray shared value
        // in the translation never shows).
        assert_eq!(shown.fields["body"], json!("Bonjour"));
        assert_eq!(shown.fields["image"], json!("pic"));
        assert_eq!(shown.fields["note"], json!("n"));
        let mut bare = original.clone();
        bare.fields.remove("image");
        assert!(
            !complete(&translation, &bare, &bundle())
                .fields
                .contains_key("image")
        );
    }

    #[test]
    fn only_the_translated_part_makes_translations_outdated() {
        let before = entity(Uuid::now_v7(), "en", json!({ "body": "a", "image": "p" }));
        let mut after = before.clone();
        after.fields.insert("image".into(), json!("q"));
        assert!(!translated_part_changed(&before, &after, &bundle()));
        after.fields.insert("body".into(), json!("b"));
        assert!(translated_part_changed(&before, &after, &bundle()));
        let mut retitled = before.clone();
        retitled.title = "New".into();
        assert!(translated_part_changed(&before, &retitled, &bundle()));
    }

    #[test]
    fn items_written_before_languages_are_in_the_site_language() {
        let settings = LanguageSettings::default();
        let old = entity(Uuid::now_v7(), "und", json!({}));
        assert_eq!(original_language(&old, &settings), "en");
        let current = entity(Uuid::now_v7(), "en", json!({}));
        assert_eq!(original_language(&current, &settings), "en");
    }

    #[test]
    fn the_schema_renders_everywhere() {
        for dialect in [
            corlith_db::Dialect::Postgres,
            corlith_db::Dialect::MySql,
            corlith_db::Dialect::Sqlite,
        ] {
            assert_eq!(
                corlith_db::schema::render(MIGRATIONS, dialect)
                    .expect("valid")
                    .len(),
                2
            );
        }
        let _ = json!(null);
        assert_eq!(type_name("content").expect("valid").as_str(), "content");
    }
}
