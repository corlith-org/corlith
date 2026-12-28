//! `Admin/Paths/*`: URL aliases (list, search, change, delete, regenerate in the background),
//! the alias and page-title patterns of content types and term sets, and the path settings (transliteration,
//! case policy, sitemap, `robots.txt`). Gated by `paths.administer`; every change goes through
//! the authority gate and is audited (`corlith_kernel::paths`).

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_core::{Identifier, msg};
use corlith_entity::{EntityQuery, Restriction};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::language::{LanguageSettings, translation};
use corlith_kernel::paths::{self, PATHS_ADMINISTER, REDIRECTS_ADMINISTER};
use corlith_kernel::{AppContext, Input, Principal};
use corlith_paths::PathSettings;
use corlith_paths::pattern::Token;
use corlith_paths::schema::NO_LANGUAGE;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::{Params, admin, done, offset, parse_id, parse_name, text};
use crate::view::Paginated;

const INDEX: &str = "/admin/paths";
const PATTERNS: &str = "/admin/paths/patterns";
const SETTINGS: &str = "/admin/paths/settings";
/// Aliases listed per page.
pub const PAGE_SIZE: u32 = 50;

/// One row of the alias list (`AliasRow` of docs/PAGES.md).
#[derive(Debug, Serialize)]
struct AliasRow {
    id: Uuid,
    path: String,
    entity_type: String,
    entity_id: Uuid,
    /// The language of the translation this is the address of; `None`: the item's own.
    language: Option<LanguageRef>,
    /// `None`: the item (or translation) is gone, or the user may not view it.
    title: Option<String>,
    manual: bool,
    updated_at: chrono::DateTime<chrono::Utc>,
    edit_url: Option<String>,
}

/// The language of an address in a language's slot (`LanguageRef` of docs/PAGES.md).
#[derive(Debug, Serialize)]
struct LanguageRef {
    code: String,
    name: String,
    dir: &'static str,
}

/// One address naming more than one item (`CollisionRow` of docs/PAGES.md).
#[derive(Debug, Serialize)]
struct CollisionRow {
    path: String,
    held: Vec<HeldRow>,
}

/// One of the things at such an address: an item's alias, or a redirect made by hand.
#[derive(Debug, Serialize)]
struct HeldRow {
    /// `None`: a redirect.
    entity_type: Option<String>,
    language: Option<LanguageRef>,
    /// `None`: a redirect, or an item the user may not view (or gone).
    title: Option<String>,
    edit_url: Option<String>,
}

/// What the user may see of the item (or translation) at an address.
#[derive(Debug, Clone)]
struct Seen {
    title: String,
    edit_url: String,
}

fn edit_url(entity_type: &str, id: Uuid) -> String {
    format!("/admin/content/{entity_type}/{id}/edit")
}

/// An item an address names: its type, its id and the slot (a language's code, or the item's own).
type Named<'a> = (&'a str, Uuid, &'a str);

/// What the principal may view of each of `named` (of every type with public pages): an item's
/// own title, by the decision of its own page, or — in a language's slot — the title of its
/// translation, never the item's in its place.
async fn seen(
    ctx: &AppContext,
    principal: &Principal,
    named: &[Named<'_>],
) -> corlith_core::Result<HashMap<(Uuid, String), Seen>> {
    let mut found = HashMap::new();
    for routed in ctx.paths.routed().iter() {
        let ids: Vec<Uuid> = named
            .iter()
            .filter(|(kind, _, slot)| *kind == routed.entity_type && *slot == NO_LANGUAGE)
            .map(|(_, id, _)| *id)
            .collect();
        for chunk in ids.chunks(corlith_entity::MAX_LIMIT as usize) {
            let page = ctx
                .entity_access
                .query(
                    principal,
                    EntityQuery::new(Identifier::new(routed.entity_type)?)
                        .restrict(Restriction::Ids(chunk.to_vec()))
                        .limit(corlith_entity::MAX_LIMIT),
                )
                .await?;
            for item in ctx.entity_access.settled(principal, page.items).await? {
                let edit_url = edit_url(routed.entity_type, item.id);
                let shown = Seen {
                    title: item.title,
                    edit_url,
                };
                found.insert((item.id, NO_LANGUAGE.to_owned()), shown);
            }
        }
    }
    for (kind, id, slot) in named {
        if *slot == NO_LANGUAGE || ctx.paths.routed().get(kind).is_none() {
            continue;
        }
        let original = match ctx.entities.get_raw(*id).await {
            Ok(original) => original,
            Err(corlith_core::Error::NotFound(_)) => continue,
            Err(error) => return Err(error),
        };
        if let Some(version) =
            translation::visible_translation_in(ctx, principal, &original, slot).await?
        {
            let shown = Seen {
                title: version.title,
                edit_url: edit_url(kind, version.id),
            };
            found.insert((*id, (*slot).to_owned()), shown);
        }
    }
    Ok(found)
}

fn language_ref(settings: &LanguageSettings, slot: &str) -> Option<LanguageRef> {
    (slot != NO_LANGUAGE).then(|| {
        let language = settings.language(slot);
        LanguageRef {
            code: slot.to_owned(),
            name: language.map_or_else(|| slot.to_owned(), |language| language.name.clone()),
            dir: language.map_or("ltr", |language| language.direction.as_str()),
        }
    })
}

/// The addresses naming more than one item ([`PathStore::collisions`], stored before writes
/// refused them), with what the principal may see of each.
async fn collisions(
    ctx: &AppContext,
    principal: &Principal,
    settings: &LanguageSettings,
) -> corlith_core::Result<Vec<CollisionRow>> {
    let found = ctx.paths.store().collisions().await?;
    let named: Vec<Named<'_>> = found
        .iter()
        .flat_map(|collision| &collision.held)
        .filter_map(|held| {
            Some((
                held.entity_type.as_deref()?,
                held.entity_id?,
                held.language.as_str(),
            ))
        })
        .collect();
    let shown = seen(ctx, principal, &named).await?;
    Ok(found
        .iter()
        .map(|collision| CollisionRow {
            path: collision.path.clone(),
            held: collision
                .held
                .iter()
                .map(|held| {
                    let item = held
                        .entity_id
                        .and_then(|id| shown.get(&(id, held.language.clone())));
                    HeldRow {
                        entity_type: held.entity_type.clone(),
                        language: language_ref(settings, &held.language),
                        title: item.map(|item| item.title.clone()),
                        edit_url: item.map(|item| item.edit_url.clone()),
                    }
                })
                .collect(),
        })
        .collect())
}

/// The subtypes with patterns, of every type with public pages: content types, then term sets.
async fn routed_subtypes(
    ctx: &AppContext,
) -> corlith_core::Result<Vec<(&'static str, corlith_entity::Subtype)>> {
    let mut found = Vec::new();
    for routed in ctx.paths.routed().iter() {
        for subtype in ctx
            .subtypes
            .list(&Identifier::new(routed.entity_type)?)
            .await?
        {
            found.push((routed.entity_type, subtype));
        }
    }
    Ok(found)
}

pub async fn aliases(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let q = text(&params, "q");
    let offset = offset(&params);
    let listing = ctx
        .paths
        .store()
        .list_aliases(&q, offset, u64::from(PAGE_SIZE))
        .await?;
    let settings = ctx.languages.settings().await?;
    let named: Vec<Named<'_>> = listing
        .items
        .iter()
        .map(|alias| {
            (
                alias.entity_type.as_str(),
                alias.entity_id,
                alias.language.as_str(),
            )
        })
        .collect();
    let shown = seen(&ctx, &principal, &named).await?;
    let rows: Vec<AliasRow> = listing
        .items
        .into_iter()
        .map(|alias| {
            let item = shown.get(&(alias.entity_id, alias.language.clone()));
            AliasRow {
                id: alias.id,
                language: language_ref(&settings, &alias.language),
                title: item.map(|item| item.title.clone()),
                edit_url: item.map(|item| item.edit_url.clone()),
                path: alias.path,
                entity_type: alias.entity_type,
                entity_id: alias.entity_id,
                manual: alias.manual,
                updated_at: alias.updated_at,
            }
        })
        .collect();
    let mut subtypes = Vec::new();
    for (entity_type, subtype) in routed_subtypes(&ctx).await? {
        let has_pattern = ctx
            .paths
            .patterns(entity_type, subtype.name.as_str())
            .await?
            .is_some_and(|patterns| !patterns.alias.is_empty());
        subtypes.push(json!({
            "entity_type": entity_type,
            "name": subtype.name,
            "label": subtype.label,
            "has_pattern": has_pattern,
        }));
    }
    inertia
        .render(
            "Admin/Paths/Aliases",
            Props::new()
                .value(
                    "aliases",
                    Paginated::new(rows, listing.total, u64::from(PAGE_SIZE), offset),
                )
                .value("filters", json!({ "q": q }))
                .value("subtypes", subtypes)
                .value("collisions", collisions(&ctx, &principal, &settings).await?)
                .value("can_redirect", principal.can(REDIRECTS_ADMINISTER))
                .value("regenerate", paths::regenerate_status(&ctx).await?),
        )
        .await
}

#[derive(Debug, Deserialize)]
struct AliasInput {
    #[serde(default)]
    path: String,
}

pub async fn update_alias(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let id = parse_id(&id)?;
    let input: AliasInput = input.parse()?;
    let path = paths::set_alias(&ctx, &principal.actor(), id, &input.path).await?;
    done(
        &inertia,
        &session,
        msg!("admin-paths-alias-set", path = corlith_paths::encode(&path)),
        INDEX,
    )
    .await
}

pub async fn delete_alias(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let id = parse_id(&id)?;
    paths::delete_alias(&ctx, &principal.actor(), id).await?;
    done(&inertia, &session, msg!("admin-paths-alias-deleted"), INDEX).await
}

#[derive(Debug, Default, Deserialize)]
struct RegenerateInput {
    #[serde(default)]
    entity_type: String,
    #[serde(default)]
    subtype: String,
}

pub async fn regenerate(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let input: RegenerateInput = input.parse_or_default()?;
    paths::enqueue_regenerate(&ctx, &principal.actor(), &input.entity_type, &input.subtype).await?;
    done(&inertia, &session, msg!("admin-paths-regenerating"), INDEX).await
}

pub async fn patterns(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let mut subtypes = Vec::new();
    for (entity_type, subtype) in routed_subtypes(&ctx).await? {
        let patterns = ctx
            .paths
            .patterns(entity_type, subtype.name.as_str())
            .await?;
        let source = |pick: fn(&corlith_paths::SubtypePatterns) -> &corlith_paths::Pattern| {
            patterns
                .as_ref()
                .map(|patterns| pick(patterns).as_str().to_owned())
                .unwrap_or_default()
        };
        subtypes.push(json!({
            "entity_type": entity_type,
            "name": subtype.name,
            "label": subtype.label,
            "alias": source(|p| &p.alias),
            "title": source(|p| &p.title),
            "description": source(|p| &p.description),
        }));
    }
    let tokens: Vec<Value> = Token::ALL
        .iter()
        .map(|(token, name)| json!({ "name": name, "description": corlith_core::Text::from(token.description()) }))
        .collect();
    inertia
        .render(
            "Admin/Paths/Patterns",
            Props::new()
                .value("subtypes", subtypes)
                .value("tokens", tokens),
        )
        .await
}

#[derive(Debug, Deserialize)]
struct PatternInput {
    #[serde(default)]
    alias: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
}

pub async fn save_pattern(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((entity_type, subtype)): Path<(String, String)>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let entity_type = parse_name(&entity_type)?;
    let subtype = parse_name(&subtype)?;
    let input: PatternInput = input.parse()?;
    paths::save_pattern(
        &ctx,
        &principal.actor(),
        entity_type.as_str(),
        subtype.as_str(),
        &input.alias,
        &input.title,
        &input.description,
    )
    .await?;
    done(
        &inertia,
        &session,
        msg!("admin-paths-patterns-saved", subtype = subtype.as_str()),
        PATTERNS,
    )
    .await
}

pub async fn settings(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let settings = ctx.paths.settings().await?;
    inertia
        .render(
            "Admin/Paths/Settings",
            Props::new()
                .value("settings", settings)
                .value("default_robots", corlith_paths::robots::DEFAULT)
                .value("sitemap_url", ctx.paths.absolute("/sitemap.xml"))
                .value("robots_url", ctx.paths.absolute("/robots.txt")),
        )
        .await
}

pub async fn save_settings(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let settings: PathSettings = input.parse()?;
    paths::save_settings(&ctx, &principal.actor(), settings).await?;
    done(
        &inertia,
        &session,
        msg!("admin-paths-settings-saved"),
        SETTINGS,
    )
    .await
}
