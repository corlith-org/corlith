//! The way to a signed-in person's own area of the site, and the pages of packages in it
//! (`[[account_pages]]`).

use corlith_auth::Principal;
use corlith_core::{Identifier, Message, Result, Text};
use corlith_plugin::InstalledPlugin;
use corlith_plugin::manifest::Method;
use serde::Serialize;

use super::addresses;
use crate::context::AppContext;

/// Where a signed-in person finds the pages packages have for them.
pub const PATH: &str = "/account";

/// An `[[account_pages]]` entry of a running package.
#[derive(Debug)]
pub struct Declared {
    plugin: Identifier,
    package: String,
    title: Text,
    route: String,
    /// What the route asks for besides signing in, if anything.
    permission: String,
}

/// A page of a package for the person who asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountPage {
    pub title: String,
    /// Its address on the site, in the language of the request.
    pub href: String,
}

/// What the package `plugin` declares, in its order. A title is translated by the package's
/// catalogues where they have `pkg-<id>-account-<route>`.
pub(super) fn declared(plugin: &InstalledPlugin) -> Vec<Declared> {
    let manifest = &plugin.manifest;
    let entries = manifest.account_pages.iter().filter_map(|page| {
        let mut routes = manifest.routes.iter();
        // The manifest's rules say there is one.
        let route = routes.find(|route| {
            route.path == page.route
                && route.method == Method::Get
                && route.signed_in
                && !route.audience.is_admin()
        })?;
        let id = manifest.message_id("account", &page.route.replace('/', "-"));
        Some(Declared {
            plugin: plugin.id.clone(),
            package: manifest.name.clone(),
            title: Text::translatable(Message::new(id), &page.title),
            route: route.path.clone(),
            permission: route.permission.clone(),
        })
    });
    entries.collect()
}

/// The pages running packages have for `principal`, who is signed in: those they may open now,
/// with the passes they have, by package. None for anybody else.
pub async fn pages(ctx: &AppContext, principal: &Principal) -> Result<Vec<AccountPage>> {
    if !principal.is_authenticated() {
        return Ok(Vec::new());
    }
    let in_use = addresses::current(ctx).await?;
    if in_use.account_pages.is_empty() {
        return Ok(Vec::new());
    }
    let (language, languages) = crate::language::translation::now(ctx).await?;
    let mut found: Vec<(&Declared, AccountPage)> = Vec::new();
    for page in &in_use.account_pages {
        if !page.permission.is_empty() && !principal.can(&page.permission) {
            continue;
        }
        let address = in_use.addresses.href(&page.plugin, &page.route);
        if !crate::plugin_visitors::gate::admits_visitor(ctx, principal, &address).await? {
            continue;
        }
        let shown = AccountPage {
            title: page.title.current(),
            href: languages.localized_path(&language, &address),
        };
        found.push((page, shown));
    }
    // Two of the same name are told apart by whose they are.
    let titles: Vec<String> = found.iter().map(|(_, page)| page.title.clone()).collect();
    let named = |(declared, mut page): (&Declared, AccountPage)| {
        if titles.iter().filter(|title| **title == page.title).count() > 1 {
            page.title = format!("{} ({})", page.title, declared.package);
        }
        page
    };
    Ok(found.into_iter().map(named).collect())
}

/// [`PATH`] in the language of the request, if there is anything there for `principal`: pages of
/// packages, or their own address, wherever the site sends mail to confirm it.
pub(crate) async fn way(ctx: &AppContext, principal: &Principal) -> Result<Option<String>> {
    let address = principal.is_authenticated() && ctx.mail.is_configured();
    if !address && pages(ctx, principal).await?.is_empty() {
        return Ok(None);
    }
    let (language, languages) = crate::language::translation::now(ctx).await?;
    Ok(Some(languages.localized_path(&language, PATH)))
}
