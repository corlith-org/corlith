//! Public pages of packages in the sitemap (`sitemap:pages`).
//!
//! A package names its pages by the paths of its own routes, so it can name no page of anybody
//! else's. [`pages`] lists of them only what a visitor who is not signed in may open: a `GET` route
//! for everyone of a package that runs and still has the right, at the address the page has on the
//! site now, and closed by no rule ([`super::gate`]). Whether the page then has anything to show is
//! for the package to say, by leaving out what it no longer shows.

use chrono::{DateTime, Utc};
use corlith_auth::Principal;
use corlith_core::{Identifier, Result};
use corlith_paths::{canonical, sitemap::Entry};
use corlith_plugin::manifest::{Method, mount_for};
use corlith_plugin::visitors::SitemapPage;
use corlith_plugin::{Capability, ServiceResult};

use super::{gate, holds, site};
use crate::context::AppContext;
use crate::plugin_public::addresses;

const KIND: &str = "sitemap";

pub(super) async fn set(
    ctx: &AppContext,
    plugin: &Identifier,
    pages: Vec<SitemapPage>,
) -> ServiceResult<()> {
    site::set(ctx, plugin, KIND, &pages).await
}

/// The pages of every package that `anonymous` may open, by package and in its order, with
/// addresses of the site's own language.
pub(crate) async fn pages(ctx: &AppContext, anonymous: &Principal) -> Result<Vec<Entry>> {
    if !super::any(ctx, &Capability::SitemapPages) {
        return Ok(Vec::new());
    }
    let named: Vec<(Identifier, Vec<SitemapPage>)> = site::all(&ctx.db, KIND).await?;
    let in_use = addresses::current(ctx).await?;
    let mut found = Vec::new();
    for (plugin, pages) in named {
        if !holds(ctx, &plugin, &Capability::SitemapPages) {
            continue;
        }
        let Some(manifest) = ctx.plugins.manager().running_manifest(&plugin) else {
            continue;
        };
        for page in pages {
            let is_open = addresses::pages(&manifest).any(|route| {
                !route.signed_in
                    && route.permission.is_empty()
                    && route.matches(Method::Get, &page.path)
            });
            if !is_open {
                continue;
            }
            let own = format!("{}{}", mount_for(&plugin), page.path);
            let address = in_use.addresses.address(&plugin, &page.path);
            let addresses: Vec<String> = [address, Some(own)].into_iter().flatten().collect();
            let changed = page
                .changed
                .and_then(|time| DateTime::parse_from_rfc3339(&time).ok())
                .map(|time| time.with_timezone(&Utc));
            found.push((addresses, changed));
        }
    }
    let open = gate::open_addresses(ctx, anonymous, found).await?;
    let languages = ctx.languages.settings().await?;
    Ok(open
        .into_iter()
        .filter_map(|(addresses, last_modified)| {
            let path = canonical::encode(addresses.first()?);
            Some(Entry {
                loc: ctx
                    .paths
                    .absolute(&languages.localized_path(&languages.default, &path)),
                last_modified,
            })
        })
        .collect())
}
