//! What an administrator decides about the catalogue of plugins ([`crate::browse`]): that this
//! site may ask for it, how often, and that a package of it is installed.

use corlith_core::{Error, Identifier, Result, msg};
use corlith_plugin::{InstalledPlugin, Package};
use semver::Version;
use serde_json::{Value, json};

use super::plugins::{
    install_from, is_plugin_administrator, lock_with_current_plugins, not_a_plugin_administrator,
    plugin_authority,
};
use super::{Actor, Target, audit::actions, said};
use crate::browse::{Here, package, shelf, store_daily, store_opened};
use crate::context::AppContext;

/// Let this site ask for its catalogue: the first time an administrator opens the page, having
/// been told whom it asks. `plugin.catalogue`.
pub async fn open(ctx: &AppContext, actor: &Actor) -> Result<()> {
    decide(ctx, actor, json!({ "opened": true }), None).await
}

/// Look for new versions once a day, or not. `plugin.catalogue`.
pub async fn look_daily(ctx: &AppContext, actor: &Actor, daily: bool) -> Result<()> {
    if daily && !ctx.settings.plugins.catalogue.daily_look {
        return Err(Error::access_denied(said(msg!("kernel-browse-daily-off"))));
    }
    decide(ctx, actor, json!({ "daily": daily }), Some(daily)).await
}

async fn decide(
    ctx: &AppContext,
    actor: &Actor,
    mut detail: Value,
    daily: Option<bool>,
) -> Result<()> {
    if !ctx.settings.plugins.catalogue.enabled {
        return Err(Error::access_denied(said(msg!("kernel-browse-off"))));
    }
    detail["address"] = json!(ctx.settings.plugins.catalogue.address);
    let lock = lock_with_current_plugins(ctx).await?;
    plugin_authority(&lock, actor).await?;
    match daily {
        Some(daily) => store_daily(ctx, &lock.db(), daily).await?,
        None => store_opened(ctx, &lock.db()).await?,
    }
    let site = Target::of("plugin_catalogue", "site");
    lock.record(actor, actions::PLUGIN_CATALOGUE, site, detail)
        .await?;
    lock.release().await
}

/// Fetch `version` of plugin `id` from the catalogue and install it, or stage it, as an uploaded
/// file: only the version on offer, only if the file is the one the catalogue lists and holds
/// what it says. Errors are keyed `plugin`.
pub async fn install(
    ctx: &AppContext,
    actor: &Actor,
    id: &Identifier,
    version: &Version,
) -> Result<InstalledPlugin> {
    super::require_step_up(actor)?;
    // Nothing is fetched for somebody who could not install it; the lock asks again.
    if !is_plugin_administrator(ctx, actor).await {
        return Err(Error::access_denied(said(not_a_plugin_administrator())));
    }
    let refused = |message| Error::invalid("plugin", message);
    let catalogue = shelf(ctx).await?.catalogue;
    let catalogue = catalogue.ok_or_else(|| refused(msg!("kernel-browse-no-catalogue")))?;
    let here = Here::now(ctx).await?;
    let release = catalogue
        .find(id)
        .and_then(|entry| here.offered(&catalogue, entry))
        // Another version than the one that was read about is not installed instead.
        .filter(|release| &release.version == version)
        .ok_or_else(|| refused(msg!("kernel-browse-not-offered")))?;
    let bytes = package(ctx, release).await?;
    let parsed = Package::from_archive(&bytes)?;
    release.check_package(id, &parsed).map_err(|error| {
        tracing::error!(plugin = %id, %error, "a package is not what the catalogue says of it");
        refused(msg!("kernel-browse-package-differs"))
    })?;
    let from = json!({ "name": catalogue.name, "sequence": catalogue.sequence });
    install_from(ctx, actor, &bytes, Some(from)).await
}
