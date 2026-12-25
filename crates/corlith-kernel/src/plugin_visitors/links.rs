//! Short links of packages (`links:short`): a path of this site that leads where an administrator
//! typed.
//!
//! **Only what is missing.** [`instead`] is asked after the site's pages, addresses, redirects
//! and mounted pages, so no link takes the place of anything the site answers: sign-in, the
//! administration and the health check are routes, and are answered long before. A path below one
//! of the site's own first segments ([`corlith_paths::Reserved`]) is never led anywhere either, so
//! that a mistyped address of the administration stays a plain 404. The answer to a hidden item's
//! address is the same as to one that does not exist.
//!
//! The package whose link was followed is told so, without who followed it (`link.followed`,
//! [`crate::plugin_events`]).

use axum::http::header::LOCATION;
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use corlith_core::{Error, Identifier, Result};
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Func, Order, Query};
use corlith_paths::canonical;
use corlith_plugin::services::ServiceError;
use corlith_plugin::visitors::ShortLink;
use corlith_plugin::{Capability, ServiceResult};

use super::schema::LINKS;
use super::{LOCK_WAIT, digest_of, now};
use crate::context::AppContext;
use crate::plugin_services::{Fault, transact};

/// Most short links one package has at once.
pub const MAX_LINKS: u64 = 5_000;
/// How many followed links of one client are told to their packages each minute.
pub(super) const TOLD_PER_MINUTE: u32 = 60;

/// A target that is a page of this site and not `path` itself.
fn usable(target: &str, path: &str) -> bool {
    !target.starts_with("//") && canonical::canonicalise(target).is_some_and(|to| to != path)
}

/// `target` as a path of this site with its query and fragment, if that is where it leads, however
/// its origin is written.
pub(super) fn local(ctx: &AppContext, target: &str) -> Option<String> {
    let site = corlith_http::BaseUrl::parse(&ctx.settings.app.base_url).ok()?;
    let (page, fragment) = match target.find('#') {
        Some(at) => target.split_at(at),
        None => (target, ""),
    };
    Some(site.local_target(page)? + fragment)
}

pub(super) async fn set_link(
    ctx: &AppContext,
    plugin: &Identifier,
    link: ShortLink,
) -> ServiceResult<()> {
    let taken = || ServiceError::conflict("the path is somebody else's");
    let path = canonical::canonicalise(&link.path)
        .ok_or_else(|| ServiceError::invalid("the path is not one an address can have"))?;
    if ctx.paths.reserved().is_reserved(&path)
        || crate::listings::route(ctx, &path).await?.is_some()
        || crate::plugin_public::addresses::current(ctx)
            .await?
            .addresses
            .at(&path)
            .is_some()
    {
        return Err(taken());
    }
    let languages = ctx.languages.settings().await?;
    let slots = languages.enabled().map(|language| language.code.clone());
    for code in slots.chain([corlith_paths::NO_LANGUAGE.to_owned()]) {
        let store = ctx.paths.store();
        if store.alias_at(&code, &path).await?.is_some()
            || store.redirect_at(&code, &path).await?.is_some()
        {
            return Err(taken());
        }
    }
    let digest = digest_of(&path);
    transact(&ctx.db, || async {
        let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
        let held: Option<(String,)> = tx
            .fetch_optional(
                &Query::select()
                    .column("plugin")
                    .from(LINKS)
                    .and_where(Expr::col("digest").eq(digest.as_str()))
                    .to_owned(),
            )
            .await?;
        if held.is_some_and(|(holder,)| holder != plugin.as_str()) {
            return Err(Fault::Refused(taken()));
        }
        tx.execute(
            &Query::delete()
                .from_table(LINKS)
                .and_where(Expr::col("digest").eq(digest.as_str()))
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned(),
        )
        .await?;
        // Counted without the one it may replace. On SQLite no other is added meanwhile; elsewhere
        // links set at the same moment may pass the limit by a few, which harms nothing.
        let (count,): (i64,) = tx
            .fetch_one(
                &Query::select()
                    .expr(Func::count(Expr::val(1)))
                    .from(LINKS)
                    .and_where(Expr::col("plugin").eq(plugin.as_str()))
                    .to_owned(),
            )
            .await?;
        if u64::try_from(count).unwrap_or(u64::MAX) >= MAX_LINKS {
            return Err(Fault::Refused(ServiceError::limit(
                "the package has 5,000 short links, the most one may have",
            )));
        }
        let insert = Query::insert()
            .into_table(LINKS)
            .columns([
                "digest",
                "plugin",
                "path",
                "target",
                "status",
                "sponsored",
                "set_at",
            ])
            .values([
                digest.as_str().into(),
                plugin.as_str().into(),
                path.as_str().into(),
                link.target.as_str().into(),
                i64::from(link.status).into(),
                link.sponsored.into(),
                now(ctx).into(),
            ])
            .map_err(Error::internal)?
            .to_owned();
        match tx.execute(&insert).await {
            Ok(_) => {}
            Err(error) if corlith_db::unique_violation(&error).is_some() => {
                return Err(Fault::Refused(taken()));
            }
            Err(error) => return Err(error.into()),
        }
        tx.commit().await?;
        Ok(())
    })
    .await
}

pub(super) async fn remove_link(
    ctx: &AppContext,
    plugin: &Identifier,
    path: &str,
) -> ServiceResult<bool> {
    let Some(path) = canonical::canonicalise(path) else {
        return Ok(false);
    };
    Ok(delete(ctx, plugin, &path).await? > 0)
}

/// Delete the link of `plugin` at `path`, as it is stored.
async fn delete(ctx: &AppContext, plugin: &Identifier, path: &str) -> Result<u64> {
    ctx.db
        .execute(
            &Query::delete()
                .from_table(LINKS)
                .and_where(Expr::col("digest").eq(digest_of(path)))
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned(),
        )
        .await
}

type LinkRow = (String, String, String, i64, bool, Timestamp);

/// Every short link, for the administrator: at most `limit`, by path.
pub async fn links(ctx: &AppContext, limit: u64) -> Result<Vec<(Identifier, ShortLink)>> {
    let rows: Vec<LinkRow> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["plugin", "path", "target", "status", "sponsored", "set_at"])
                .from(LINKS)
                .order_by("path", Order::Asc)
                .limit(limit)
                .to_owned(),
        )
        .await?;
    rows.into_iter().map(link_of).collect()
}

fn link_of(
    (plugin, path, target, status, sponsored, _): LinkRow,
) -> Result<(Identifier, ShortLink)> {
    let link = ShortLink {
        path,
        target,
        status: u16::try_from(status).unwrap_or(302),
        sponsored,
    };
    Ok((Identifier::new(plugin)?, link))
}

fn to(status: StatusCode, location: &str) -> Option<Response> {
    let location = HeaderValue::from_str(location).ok()?;
    let mut response = status.into_response();
    response.headers_mut().insert(LOCATION, location);
    Some(response)
}

/// The answer to a `GET` that would be a 404, if a package has another.
pub(crate) async fn instead(ctx: &AppContext, parts: &Parts) -> Result<Option<Response>> {
    found(ctx, parts, true).await
}

/// Look for a short link as [`instead`] does, whose package is told nothing: nobody follows it.
pub(crate) async fn looked_up(ctx: &AppContext, parts: &Parts) -> Result<()> {
    found(ctx, parts, false).await.map(drop)
}

async fn found(ctx: &AppContext, parts: &Parts, follows: bool) -> Result<Option<Response>> {
    if !super::any(ctx, &Capability::LinksShort) {
        return Ok(None);
    }
    let Some(found) = canonical::resolve(parts.uri.path()) else {
        return Ok(None);
    };
    if ctx.paths.reserved().is_reserved(&found.canonical) {
        return Ok(None);
    }
    short(ctx, &found.canonical, parts, follows).await
}

async fn short(
    ctx: &AppContext,
    path: &str,
    parts: &Parts,
    follows: bool,
) -> Result<Option<Response>> {
    let row: Option<LinkRow> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(["plugin", "path", "target", "status", "sponsored", "set_at"])
                .from(LINKS)
                .and_where(Expr::col("digest").eq(digest_of(path)))
                .to_owned(),
        )
        .await?;
    let Some((plugin, link)) = row.map(link_of).transpose()? else {
        return Ok(None);
    };
    if !super::holds(ctx, &plugin, &Capability::LinksShort) {
        return Ok(None);
    }
    // The site's own address in full is a page of it like any other.
    let target = local(ctx, &link.target).unwrap_or_else(|| link.target.clone());
    let elsewhere = !target.starts_with('/');
    if !elsewhere && !usable(target.split(['?', '#']).next().unwrap_or_default(), path) {
        return Ok(None);
    }
    let asked_by_app = corlith_http::inertia::is_inertia(&parts.headers);
    let answer = if elsewhere && asked_by_app {
        // The app cannot follow a redirect to another site; the browser can.
        HeaderValue::from_str(&target).ok().map(|target| {
            let mut response = StatusCode::CONFLICT.into_response();
            response.headers_mut().insert("x-inertia-location", target);
            response
        })
    } else {
        let status = StatusCode::from_u16(link.status).unwrap_or(StatusCode::FOUND);
        to(status, &target)
    };
    // It leads on. A `HEAD` only asks where to.
    if follows && answer.is_some() && parts.method == Method::GET {
        let follows = &ctx.visitors.0.follows;
        let client = super::here().client();
        match crate::principal::resolve(ctx, parts).await {
            // One client does not fill what waits to be told.
            Ok(_) if follows.admit(&client, ctx.clock.monotonic()).is_err() => {}
            Ok(principal) => {
                crate::plugin_events::link_followed(ctx, &plugin, &principal, parts, &link.path);
            }
            // The visitor goes on all the same.
            Err(error) => tracing::warn!(%error, "a followed link was not told"),
        }
    }
    Ok(answer.map(|mut response| {
        let headers = response.headers_mut();
        // An administrator may change or remove it at any time.
        headers.insert(
            axum::http::header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        );
        // Search engines are not to take a paid link for a recommendation.
        if link.sponsored {
            headers.insert(
                "x-robots-tag",
                HeaderValue::from_static("noindex, nofollow"),
            );
        }
        response
    }))
}
