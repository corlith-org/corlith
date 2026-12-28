//! `Admin/Menus/*`: the site's menus (list, create, delete) and the menu editor, which saves
//! a whole link tree at once (links to content items, terms, paths and other sites). Gated by `menus.administer`; every change goes through the
//! authority gate and is audited (`corlith_kernel::paths`).

use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_core::{Identifier, msg};
use corlith_entity::{EntityQuery, Restriction};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::paths::{self, MENUS_ADMINISTER};
use corlith_kernel::terms::TERM;
use corlith_kernel::{AppContext, CONTENT, Input, LargeInput, Principal, keys};
use corlith_paths::menu::{BUILT_IN, MAX_DEPTH, MAX_LINKS, MenuLink};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::{admin, done, parse_name};

const INDEX: &str = "/admin/menus";

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, MENUS_ADMINISTER)?;
    let menus: Vec<Value> = ctx
        .paths
        .menus()
        .await?
        .iter()
        .map(|menu| {
            json!({
                "name": menu.name,
                "label": menu.label,
                "links": menu.flatten().len(),
                "built_in": BUILT_IN.iter().any(|(name, _)| *name == menu.name.as_str()),
            })
        })
        .collect();
    inertia
        .render("Admin/Menus/Index", Props::new().value("menus", menus))
        .await
}

#[derive(Debug, Deserialize)]
struct NewMenu {
    #[serde(default)]
    name: String,
    #[serde(default)]
    label: String,
}

pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, MENUS_ADMINISTER)?;
    let input: NewMenu = input.parse()?;
    let menu = paths::create_menu(&ctx, &principal.actor(), &input.name, &input.label).await?;
    done(
        &inertia,
        &session,
        msg!("admin-menus-created", label = menu.label),
        &format!("{INDEX}/{}", menu.name),
    )
    .await
}

pub async fn form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, MENUS_ADMINISTER)?;
    let menu = ctx.paths.menu(parse_name(&name)?.as_str()).await?;
    // Labels of the items and terms the menu links to, as far as the user may see them, by what
    // the link says: an id (unique across both), or a key after its entity type
    // (`content/key:<type>/<key>`: one type name may be in both).
    let mut items = BTreeMap::new();
    let named = keys::seen_by(&ctx, &principal, &paths::references(&menu)).await?;
    for (entity_type, ids) in [(CONTENT, menu.items()), (TERM, menu.terms())] {
        let of_type = named.iter().filter(|((of, _), _)| *of == entity_type);
        let of_type: Vec<_> = of_type.collect();
        let found: Vec<Uuid> = of_type.iter().map(|(_, item)| item.id).collect();
        let addresses = paths::addresses(&ctx, entity_type, &found).await?;
        for ((_, name), item) in of_type {
            items.insert(
                format!("{entity_type}/{name}"),
                json!({
                    "entity_type": entity_type,
                    "title": item.title,
                    "path": addresses.get(&item.id),
                    "published": item.status,
                }),
            );
        }
        if ids.is_empty() {
            continue;
        }
        let page = ctx
            .entity_access
            .query(
                &principal,
                EntityQuery::new(Identifier::new(entity_type)?)
                    .restrict(Restriction::Ids(ids))
                    .limit(corlith_entity::MAX_LIMIT),
            )
            .await?;
        let found: Vec<Uuid> = page.items.iter().map(|item| item.id).collect();
        let addresses = paths::addresses(&ctx, entity_type, &found).await?;
        for item in page.items {
            items.insert(
                item.id.hyphenated().to_string(),
                json!({
                    "entity_type": entity_type,
                    "title": item.title,
                    "path": addresses.get(&item.id),
                    "published": item.status,
                }),
            );
        }
    }
    inertia
        .render(
            "Admin/Menus/Form",
            Props::new()
                .value("menu_definition", &menu)
                .value(
                    "limits",
                    json!({ "max_depth": MAX_DEPTH, "max_links": MAX_LINKS }),
                )
                .value("items", items),
        )
        .await
}

#[derive(Debug, Deserialize)]
struct MenuInput {
    #[serde(default)]
    label: String,
    #[serde(default)]
    links: Vec<MenuLink>,
}

pub async fn save(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    admin(&principal, MENUS_ADMINISTER)?;
    let name = parse_name(&name)?;
    let input: MenuInput = input.parse()?;
    let menu = paths::save_menu(
        &ctx,
        &principal.actor(),
        name.as_str(),
        &input.label,
        input.links,
    )
    .await?;
    done(
        &inertia,
        &session,
        msg!("admin-menus-saved", label = menu.label),
        &format!("{INDEX}/{}", menu.name),
    )
    .await
}

pub async fn delete(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, MENUS_ADMINISTER)?;
    let name = parse_name(&name)?;
    paths::delete_menu(&ctx, &principal.actor(), name.as_str()).await?;
    done(&inertia, &session, msg!("admin-menus-deleted"), INDEX).await
}
