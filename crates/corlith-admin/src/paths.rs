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
use corlith_kernel::paths::{self, PATHS_ADMINISTER};
use corlith_kernel::{AppContext, Input, Principal};
use corlith_paths::PathSettings;
use corlith_paths::pattern::Token;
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
    /// `None`: the item is gone, or the user may not view it.
    title: Option<String>,
    manual: bool,
    updated_at: chrono::DateTime<chrono::Utc>,
    edit_url: Option<String>,
}

/// The titles of the items `aliases` name (of every type with public pages) that the
/// principal may view.
async fn titles(
    ctx: &AppContext,
    principal: &Principal,
    aliases: &[corlith_paths::Alias],
) -> corlith_core::Result<HashMap<Uuid, String>> {
    let mut found = HashMap::new();
    for routed in ctx.paths.routed().iter() {
        let ids: Vec<Uuid> = aliases
            .iter()
            .filter(|alias| alias.entity_type == routed.entity_type)
            .map(|alias| alias.entity_id)
            .collect();
        if ids.is_empty() {
            continue;
        }
        let page = ctx
            .entity_access
            .query(
                principal,
                EntityQuery::new(Identifier::new(routed.entity_type)?)
                    .restrict(Restriction::Ids(ids))
                    .limit(corlith_entity::MAX_LIMIT),
            )
            .await?;
        found.extend(page.items.into_iter().map(|item| (item.id, item.title)));
    }
    Ok(found)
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
    let titles = titles(&ctx, &principal, &listing.items).await?;
    let rows: Vec<AliasRow> = listing
        .items
        .into_iter()
        .map(|alias| {
            let title = titles.get(&alias.entity_id).cloned();
            AliasRow {
                edit_url: title.as_ref().map(|_| {
                    format!(
                        "/admin/content/{}/{}/edit",
                        alias.entity_type, alias.entity_id
                    )
                }),
                id: alias.id,
                path: alias.path,
                entity_type: alias.entity_type,
                entity_id: alias.entity_id,
                title,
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
