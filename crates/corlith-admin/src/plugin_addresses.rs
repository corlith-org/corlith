//! `Admin/Paths/Plugins`: where the public pages of plugins answer on the site. A manifest
//! proposes an address; whoever holds `paths.administer` may choose another, or none
//! (`corlith_kernel::plugin_public::addresses`).

use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_core::msg;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::paths::PATHS_ADMINISTER;
use corlith_kernel::plugin_public::addresses;
use corlith_kernel::{AppContext, Input, Principal};
use corlith_plugin::manifest::mount_for;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::support::{admin, done, parse_name};

const PLUGINS: &str = "/admin/paths/plugins";

/// One page of a plugin (`PluginAddress` of docs/PAGES.md).
#[derive(Debug, Serialize)]
struct Page {
    /// The path of the route, which names the page when its address is saved.
    route: String,
    /// Where it is reached whatever is chosen.
    own: String,
    /// What the plugin proposes; empty when it proposes none.
    proposed: String,
    /// What was chosen, else what is proposed; empty: at its own address only.
    address: String,
    /// Whether it answers at `address` now. (Another plugin's page, or one of the site, may have
    /// the address.)
    in_use: bool,
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let chosen = addresses::chosen(&ctx).await?;
    let in_use = addresses::current(&ctx).await?;
    let mut plugins: Vec<Value> = Vec::new();
    for plugin in ctx.plugins.list().await?.iter().filter(|p| p.active) {
        let choices = chosen.plugins.get(&plugin.id);
        let mut pages: Vec<Page> = addresses::pages(&plugin.manifest)
            .map(|route| {
                let proposed = route.mount.clone().unwrap_or_default();
                let address = choices
                    .and_then(|choices| choices.get(&route.path))
                    .unwrap_or(&proposed)
                    .clone();
                Page {
                    in_use: in_use.addresses.mounted().iter().any(|page| {
                        page.plugin == plugin.id
                            && page.route.path == route.path
                            && page.mount == address
                    }),
                    own: format!("{}{}", mount_for(&plugin.id), route.path),
                    route: route.path.clone(),
                    proposed,
                    address,
                }
            })
            .collect();
        for page in pages.iter_mut().filter(|page| page.in_use) {
            page.in_use = ctx.paths.alias_at(&page.address).await?.is_none();
        }
        if !pages.is_empty() {
            plugins.push(json!({
                "id": plugin.id,
                "name": plugin.manifest.name,
                "pages": pages,
            }));
        }
    }
    inertia
        .render(
            "Admin/Paths/Plugins",
            Props::new().value("plugins", plugins),
        )
        .await
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    /// By route path; empty: at the plugin's own address only.
    addresses: BTreeMap<String, String>,
}

pub async fn save(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PATHS_ADMINISTER)?;
    let id = parse_name(&id)?;
    let save: Save = input.parse()?;
    addresses::save(&ctx, &principal.actor(), &id, &save.addresses).await?;
    done(
        &inertia,
        &session,
        msg!("admin-paths-plugins-saved"),
        PLUGINS,
    )
    .await
}
