//! `Admin/Paths/*`: URL aliases (list, search, change, delete, regenerate in the background),
//! the alias and page-title patterns of content types, and the path settings (transliteration,
//! case policy, sitemap, `robots.txt`). Gated by `paths.administer`; every change goes through
//! the authority gate and is audited (`corlith_kernel::paths`).

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_core::MachineName;
use corlith_entity::{EntityQuery, Restriction};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::paths::{self, PATHS_ADMINISTER};
use corlith_kernel::{AppContext, CONTENT, Input, Principal};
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

/// The titles of the items `ids` the principal may view.
async fn titles(
    ctx: &AppContext,
    principal: &Principal,
    ids: Vec<Uuid>,
) -> corlith_core::Result<HashMap<Uuid, String>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let page = ctx
        .entity_access
        .query(
            principal,
            EntityQuery::new(MachineName::new(CONTENT)?)
                .restrict(Restriction::Ids(ids))
                .limit(corlith_entity::MAX_LIMIT),
        )
        .await?;
    Ok(page
        .items
        .into_iter()
        .map(|item| (item.id, item.title))
        .collect())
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
    let titles = titles(
        &ctx,
        &principal,
        listing.items.iter().map(|alias| alias.entity_id).collect(),
    )
    .await?;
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
    let mut bundles = Vec::new();
    for bundle in ctx.bundles.list(&MachineName::new(CONTENT)?).await? {
        let has_pattern = ctx
            .paths
            .patterns(CONTENT, bundle.name.as_str())
            .await?
            .is_some_and(|patterns| !patterns.alias.is_empty());
        bundles.push(
            json!({ "name": bundle.name, "label": bundle.label, "has_pattern": has_pattern }),
        );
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
                .value("bundles", bundles)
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
        format!("The alias is now {}.", corlith_paths::encode(&path)),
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
    done(
        &inertia,
        &session,
        "The alias was deleted; its address now redirects to the page.",
        INDEX,
    )
    .await
}

#[derive(Debug, Default, Deserialize)]
struct RegenerateInput {
    #[serde(default)]
    bundle: String,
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
    paths::enqueue_regenerate(&ctx, &principal.actor(), &input.bundle).await?;
    done(
        &inertia,
        &session,
        "Regenerating the aliases in the background; the progress is shown below.",
        INDEX,
    )
    .await
}

pub async fn patterns(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let mut bundles = Vec::new();
    for bundle in ctx.bundles.list(&MachineName::new(CONTENT)?).await? {
        let patterns = ctx.paths.patterns(CONTENT, bundle.name.as_str()).await?;
        let source = |pick: fn(&corlith_paths::BundlePatterns) -> &corlith_paths::Pattern| {
            patterns
                .as_ref()
                .map(|patterns| pick(patterns).as_str().to_owned())
                .unwrap_or_default()
        };
        bundles.push(json!({
            "name": bundle.name,
            "label": bundle.label,
            "alias": source(|p| &p.alias),
            "title": source(|p| &p.title),
            "description": source(|p| &p.description),
        }));
    }
    let tokens: Vec<Value> = Token::ALL
        .iter()
        .map(|(_, name, description)| json!({ "name": name, "description": description }))
        .collect();
    inertia
        .render(
            "Admin/Paths/Patterns",
            Props::new()
                .value("bundles", bundles)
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
    Path(bundle): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let bundle = parse_name(&bundle)?;
    let input: PatternInput = input.parse()?;
    paths::save_pattern(
        &ctx,
        &principal.actor(),
        bundle.as_str(),
        &input.alias,
        &input.title,
        &input.description,
    )
    .await?;
    done(
        &inertia,
        &session,
        format!("Saved the patterns of \u{201c}{bundle}\u{201d}."),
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
    done(&inertia, &session, "Saved the path settings.", SETTINGS).await
}
