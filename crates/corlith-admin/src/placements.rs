//! `Admin/Placements/Index`: which pieces the public pages show in which zones, in what order
//! and on which pages (`corlith_kernel::themes::placements`).

use axum::extract::State;
use axum::response::Response;
use corlith_core::{Identifier, msg};
use corlith_entity::{Direction, Entity, EntityQuery, SortKey};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::themes::BUILT_IN_ZONES;
use corlith_kernel::themes::placements::{self, BLOCK, PLACEMENTS_ADMINISTER};
use corlith_kernel::{AppContext, Input, Principal};
use corlith_theme::placements::{MAX_CONDITIONS, MAX_LISTING_ITEMS, MAX_PLACEMENTS};
use corlith_theme::{PageKind, Placements, Zone};
use serde_json::{Value, json};

use crate::support::{admin, done};

/// The placements page.
pub const INDEX: &str = "/admin/placements";
/// Most custom content pieces offered.
const MAX_BLOCKS: u32 = 200;

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, PLACEMENTS_ADMINISTER)?;
    let stored = placements::stored(&ctx).await?;
    // Which zones the site's theme has (the built-in look's when it uses none or cannot).
    let site = ctx.themes.site_theme().await?;
    let theme_zones: Vec<Zone> = match &site.active {
        Some(id) => match ctx.themes.compiled(id).await {
            Ok(theme) => theme.spec.zones.clone(),
            Err(_) => BUILT_IN_ZONES.to_vec(),
        },
        None => BUILT_IN_ZONES.to_vec(),
    };
    let zones: Vec<Value> = Zone::ALL
        .iter()
        .map(|zone| json!({ "name": zone.name(), "label": zone.label(), "in_theme": theme_zones.contains(zone) }))
        .collect();
    let menus: Vec<Value> = ctx
        .paths
        .menus()
        .await?
        .into_iter()
        .map(|menu| json!({ "name": menu.name, "label": menu.label }))
        .collect();
    let term_sets: Vec<Value> = ctx
        .subtypes
        .list(&Identifier::new(corlith_kernel::terms::TERM)?)
        .await?
        .into_iter()
        .map(|subtype| json!({ "name": subtype.name, "label": subtype.label }))
        .collect();
    let content_types: Vec<Value> = ctx
        .subtypes
        .list(&Identifier::new(corlith_kernel::CONTENT)?)
        .await?
        .into_iter()
        .map(|subtype| json!({ "name": subtype.name, "label": subtype.label }))
        .collect();
    let mut offered: Vec<(String, Entity)> = ctx
        .entity_access
        .query(
            &principal,
            EntityQuery::new(Identifier::new(BLOCK)?)
                .sort(SortKey::Title, Direction::Asc)
                .limit(MAX_BLOCKS),
        )
        .await?
        .items
        .into_iter()
        .map(|item| (item.id.to_string(), item))
        .collect();
    // What a piece names already is offered under what it says (its key, or an id past the first
    // so many); what is left out names nothing the person may view, and the page says so.
    for (named, item) in placements::placed_blocks(&ctx, &principal, &stored).await? {
        if offered.iter().all(|(id, _)| *id != named) {
            offered.push((named, item));
        }
    }
    let blocks: Vec<Value> = offered
        .into_iter()
        .map(|(id, item)| json!({ "id": id, "title": item.title, "published": item.status }))
        .collect();
    let roles: Vec<Value> = ctx
        .roles
        .list()
        .await?
        .into_iter()
        .map(|role| json!({ "name": role.name, "label": role.label }))
        .collect();
    // The site's languages, for the language condition (one of these, enabled or not).
    let languages: Vec<Value> = ctx
        .languages
        .settings()
        .await?
        .languages
        .into_iter()
        .map(|language| json!({ "name": language.code, "label": language.name }))
        .collect();
    let plugin_pieces = corlith_kernel::plugin_public::pieces::choices(&ctx).await?;
    let listings: Vec<Value> = corlith_kernel::listings::stored(&ctx)
        .await?
        .into_iter()
        .map(|listing| json!({ "name": listing.name, "label": listing.label }))
        .collect();
    inertia
        .render(
            "Admin/Placements/Index",
            Props::new()
                .value("placements", stored.placements)
                .value("zones", zones)
                .value("site_theme", site.active)
                .value("menus", menus)
                .value("term_sets", term_sets)
                .value("content_types", content_types)
                .value("blocks", blocks)
                .value("roles", roles)
                .value("languages", languages)
                .value("plugin_pieces", plugin_pieces)
                .value("listings", listings)
                .value(
                    "page_kinds",
                    PageKind::ALL
                        .iter()
                        .map(|kind| kind.name())
                        .collect::<Vec<_>>(),
                )
                .value(
                    "limits",
                    json!({
                        "max_placements": MAX_PLACEMENTS,
                        "max_conditions": MAX_CONDITIONS,
                        "max_listing_items": MAX_LISTING_ITEMS,
                    }),
                ),
        )
        .await
}

/// `PUT /admin/placements { placements }`: every placement, in order.
pub async fn save(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLACEMENTS_ADMINISTER)?;
    let placements: Placements = input.parse()?;
    placements::save(&ctx, &principal.actor(), placements).await?;
    done(&inertia, &session, msg!("admin-placements-saved"), INDEX).await
}
