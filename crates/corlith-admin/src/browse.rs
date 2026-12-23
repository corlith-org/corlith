//! `Admin/Plugins/Browse` and `Admin/Plugins/BrowsePlugin`: finding a plugin in the site's
//! catalogue ([`corlith_kernel::browse`]), reading about it, and fetching it. What it asks for is
//! granted on the plugins page, on the same screen as for an uploaded file.
//!
//! A `GET` asks nobody for the list; only [`look`] does, and [`picture`] for a listed picture.

use axum::extract::{Path, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use corlith_core::{Error, msg};
use corlith_http::session::{self as flash, Flash, Session};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::browse::{self, Here, News, Shelf, Sort, State as Stands, Withdrawn};
use corlith_kernel::governance::browse as decide;
use corlith_kernel::plugins::{key_fingerprint, parse_version};
use corlith_kernel::{AppContext, Input, Principal};
use corlith_plugin::catalogue::{Catalogue, Entry, Release};
use corlith_plugin::{Capability, Weight};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::permissions::PLUGIN_ADMINISTER;
use crate::support::{Params, admin, done, offset, parse_name, text};

pub const INDEX: &str = "/admin/browse-plugins";
/// Plugins on one page.
const PAGE_SIZE: usize = 24;
/// Versions named on a plugin's page.
const VERSIONS: usize = 10;

fn time(seconds: u64) -> Option<String> {
    crate::plugins::rfc3339(seconds)
}

/// What every page of Browse says of the list itself.
fn shelf_view(shelf: &Shelf) -> Value {
    json!({
        "enabled": shelf.enabled,
        "from": shelf.from,
        "remote": shelf.remote,
        "opened": shelf.opened,
        "daily": shelf.daily,
        "may_look_daily": shelf.may_look_daily,
        "looked_at": shelf.looked_at,
        "issued_at": shelf.catalogue.as_ref().and_then(|catalogue| time(catalogue.issued_at)),
        "problem": shelf.problem,
        "old": shelf.old,
        "no_keys": shelf.no_keys,
        "has_list": shelf.catalogue.is_some(),
    })
}

/// Why plugins cannot be installed or do not run for want of the ledger's key: `missing` (lost),
/// `unset` (somebody has to set one); `None` when all is well.
pub(crate) fn ledger_key(ctx: &AppContext) -> Option<&'static str> {
    if ctx.plugins.ledger_key_missing() {
        Some("missing")
    } else if corlith_kernel::governance::plugins::wants_a_ledger_key(ctx) {
        Some("unset")
    } else {
        None
    }
}

#[derive(Debug, Serialize)]
struct Card<'a> {
    id: &'a str,
    name: &'a str,
    summary: &'a str,
    categories: &'a [String],
    /// The address of its emblem, if it has one.
    emblem: Option<String>,
    state: Stands,
    /// Why the installed version is no longer to be used.
    withdrawn: Option<Withdrawn>,
}

pub(crate) fn emblem_url(entry: &Entry) -> Option<String> {
    let (bytes, _) = entry.emblem.as_ref()?.picture()?;
    let digest = corlith_plugin::catalogue::sha256(&bytes);
    let version = digest.get(..12).unwrap_or_default();
    Some(format!("{INDEX}/{}/emblem?v={version}", entry.id))
}

fn card<'a>(here: &Here, catalogue: &Catalogue, entry: &'a Entry) -> Card<'a> {
    Card {
        id: entry.id.as_str(),
        name: &entry.name,
        summary: &entry.summary,
        categories: &entry.categories,
        emblem: emblem_url(entry),
        state: here.state(catalogue, entry),
        withdrawn: here.withdrawn(catalogue, &entry.id),
    }
}

fn sort(params: &Params) -> Sort {
    match text(params, "sort").as_str() {
        "name" => Sort::Name,
        "updated" => Sort::Updated,
        "newest" => Sort::Newest,
        _ => Sort::Best,
    }
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    Query(params): Query<Params>,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let shelf = browse::shelf(&ctx).await?;
    let (words, category) = (text(&params, "q"), text(&params, "category"));
    let sort = sort(&params);
    let only_installed = text(&params, "show") == "installed";
    let props = Props::new()
        .value("shelf", shelf_view(&shelf))
        .value("ledger_key", ledger_key(&ctx))
        .value(
            "query",
            json!({
                "q": words,
                "category": category,
                "sort": sort,
                "show": if only_installed { "installed" } else { "" },
            }),
        )
        .value("limit", PAGE_SIZE);
    let Some(catalogue) = &shelf.catalogue else {
        let nothing = Vec::<Value>::new();
        let props = props
            .value("plugins", &nothing)
            .value("categories", &nothing)
            .value("unlisted", &nothing)
            .value("total", 0)
            .value("offset", 0);
        return inertia.render("Admin/Plugins/Browse", props).await;
    };
    let here = Here::now(&ctx).await?;
    let in_category = Some(category.as_str()).filter(|category| !category.is_empty());
    let mut found = browse::find(catalogue, &words, in_category, sort);
    if only_installed {
        found.retain(|entry| here.installed(&entry.id).is_some());
    }
    let total = found.len();
    let offset = usize::try_from(offset(&params)).unwrap_or(usize::MAX);
    // Past the end is the last page: a link kept from a longer list still shows something.
    let last = total.saturating_sub(1) / PAGE_SIZE * PAGE_SIZE;
    let offset = (offset / PAGE_SIZE * PAGE_SIZE).min(last);
    let cards: Vec<Card<'_>> = found
        .into_iter()
        .skip(offset)
        .take(PAGE_SIZE)
        .map(|entry| card(&here, catalogue, entry))
        .collect();
    let categories: Vec<Value> = browse::categories(catalogue)
        .into_iter()
        .map(|(name, count)| json!({ "name": name, "count": count }))
        .collect();
    let unlisted: Vec<Value> = here
        .unlisted(catalogue)
        .into_iter()
        .map(|plugin| {
            json!({ "id": plugin.id, "name": plugin.manifest.name, "version": plugin.version })
        })
        .collect();
    let props = props
        .value("plugins", cards)
        .value("categories", categories)
        .value("unlisted", unlisted)
        .value("total", total)
        .value("offset", offset);
    inertia.render("Admin/Plugins/Browse", props).await
}

/// What a version asks for, in the words and the order of the consent screen: the weightiest
/// first.
fn asks(release: &Release) -> Vec<Value> {
    let known = |asked: &String| asked.parse::<Capability>().ok();
    let mut asked: Vec<(&String, Option<Capability>)> = release
        .capabilities
        .iter()
        .map(|asked| (asked, known(asked)))
        .collect();
    // One of a newer interface stands among the weightiest: nobody here can say what it is.
    asked.sort_by_key(|(_, capability)| {
        capability.as_ref().map_or(Weight::Data, Capability::weight)
    });
    asked
        .into_iter()
        .map(|(asked, capability)| match capability {
            Some(capability) => json!({
                "id": asked,
                "description": capability.description().current(),
                "weight": capability.weight(),
            }),
            None => json!({ "id": asked, "description": asked, "weight": Weight::Data }),
        })
        .collect()
}

/// The plugins `release` names, with what this site and the catalogue have of each.
fn others(here: &Here, catalogue: &Catalogue, release: &Release) -> Vec<Value> {
    let needs = release.needs.iter().map(|(id, range)| (id, range, true));
    let uses = release.uses.iter().map(|(id, range)| (id, range, false));
    needs
        .chain(uses)
        .map(|(id, range, needed)| {
            let listed = catalogue.find(id);
            let installed = here.installed(id);
            json!({
                "id": id,
                "name": listed.map_or_else(
                    || installed.map_or(id.as_str(), |plugin| plugin.manifest.name.as_str()),
                    |entry| entry.name.as_str(),
                ),
                "range": range.to_string(),
                "needed": needed,
                "installed": installed.map(|plugin| plugin.version.to_string()),
                "fits": installed.is_some_and(|plugin| range.matches(&plugin.version)),
                "listed": listed.is_some(),
            })
        })
        .collect()
}

pub async fn show(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    Path(id): Path<String>,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let id = parse_name(&id)?;
    let shelf = browse::shelf(&ctx).await?;
    let missing = || Error::not_found("page");
    let catalogue = shelf.catalogue.as_ref().ok_or_else(missing)?;
    let entry = catalogue.find(&id).ok_or_else(missing)?;
    let here = Here::now(&ctx).await?;
    // What is read about is what Install brings; without that, the newest there is.
    let shown = here
        .offered(catalogue, entry)
        .or_else(|| entry.versions.first())
        .ok_or_else(missing)?;
    let versions: Vec<Value> = entry
        .versions
        .iter()
        .take(VERSIONS)
        .map(|release| {
            json!({
                "version": release.version,
                "released_at": time(release.released_at),
                "news": release.news,
                "security": release.security,
                "withdrawn": release.withdrawn,
                "misfit": release.misfit(&browse::corlith_version()),
            })
        })
        .collect();
    let pictures: Vec<Value> = entry
        .pictures
        .iter()
        .map(|picture| {
            json!({ "src": format!("{INDEX}/listed-pictures/{}", picture.sha256), "alt": picture.alt })
        })
        .collect();
    let page = shelf
        .remote
        .then_some(entry.page.as_ref())
        .flatten()
        .map(|page| format!("https://{}{page}", shelf.from));
    let plugin = json!({
        "card": card(&here, catalogue, entry),
        "author": entry.author,
        "license": entry.license,
        "page": page,
        "pictures": pictures,
        "texts": entry.texts,
        "shown": {
            "version": shown.version,
            "size": shown.size,
            "released_at": time(shown.released_at),
            "publisher": key_fingerprint(&shown.publisher),
            "asks": asks(shown),
        },
        "others": others(&here, catalogue, shown),
        "versions": versions,
        "more_versions": entry.versions.len().saturating_sub(VERSIONS),
    });
    let props = Props::new()
        .value("shelf", shelf_view(&shelf))
        .value("ledger_key", ledger_key(&ctx))
        .value("plugin", plugin);
    inertia.render("Admin/Plugins/BrowsePlugin", props).await
}

/// `{ open }`: `true` on the first page, which says whom the site is about to ask.
#[derive(Debug, Deserialize)]
pub struct LookInput {
    #[serde(default)]
    open: bool,
}

pub async fn look(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let input: LookInput = input.parse()?;
    if input.open {
        decide::open(&ctx, &principal.actor()).await?;
    }
    // What went wrong stands on the page, for whoever opens it next too.
    if browse::look(&ctx).await?.is_none() && !input.open {
        flash::flash(&session, Flash::success(msg!("admin-browse-looked"))).await?;
    }
    Ok(inertia.redirect(INDEX))
}

#[derive(Debug, Deserialize)]
pub struct DailyInput {
    #[serde(default)]
    daily: bool,
}

pub async fn daily(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let input: DailyInput = input.parse()?;
    decide::look_daily(&ctx, &principal.actor(), input.daily).await?;
    let said = if input.daily {
        msg!("admin-browse-daily-on")
    } else {
        msg!("admin-browse-daily-off")
    };
    done(&inertia, &session, said, INDEX).await
}

/// `{ version }`: the one that was read about.
#[derive(Debug, Deserialize)]
pub struct InstallInput {
    #[serde(default)]
    version: String,
}

/// Install a plugin or fetch its update, then lead to its review on the plugins page.
pub async fn install(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    Path(id): Path<String>,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let input: InstallInput = input.parse()?;
    let id = parse_name(&id)?;
    let version = parse_version(&input.version)?;
    let installed = decide::install(&ctx, &principal.actor(), &id, &version).await?;
    let (name, version) = (&installed.manifest.name, installed.version.to_string());
    let review = format!("/admin/plugins/{id}?review");
    let soaks = installed
        .candidate
        .as_ref()
        .is_some_and(|candidate| candidate.soak_until.is_some());
    let said = if !installed.staged {
        Flash::success(msg!(
            "admin-browse-installed",
            name = name,
            version = version
        ))
    } else if soaks {
        Flash::success(msg!("admin-browse-waits", name = name, version = version))
    } else {
        Flash::warning(msg!(
            "admin-browse-to-review",
            name = name,
            version = version
        ))
    };
    flash::flash(&session, said).await?;
    Ok(inertia.redirect(&review))
}

/// A picture as this server has it: of the type its contents have, never drawn as a page.
fn picture_response(found: Option<(Vec<u8>, &'static str)>) -> Result<Response, HttpError> {
    let (bytes, mime) = found.ok_or_else(|| Error::not_found("page"))?;
    let mut response = (StatusCode::OK, bytes).into_response();
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(mime));
    headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    headers.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    headers.insert(
        axum::http::header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}

pub async fn picture(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(digest): Path<String>,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    picture_response(browse::picture(&ctx, &digest).await?)
}

pub async fn emblem(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
) -> Result<Response, HttpError> {
    admin(&principal, PLUGIN_ADMINISTER)?;
    let id = parse_name(&id)?;
    let catalogue = browse::shelf(&ctx).await?.catalogue;
    let emblem = catalogue
        .as_ref()
        .and_then(|catalogue| catalogue.find(&id)?.emblem.as_ref()?.picture());
    picture_response(emblem)
}

/// The line about updates on the plugins page and the dashboard, for whoever may administer
/// plugins; `None` for everybody else and while there is nothing to say.
pub(crate) async fn news(ctx: &AppContext, principal: &Principal) -> Result<Option<Value>, Error> {
    if admin(principal, PLUGIN_ADMINISTER).is_err() {
        return Ok(None);
    }
    let news: News = browse::news(ctx).await?;
    if news.is_empty() {
        return Ok(None);
    }
    let versions = |some: &[browse::NewVersion]| -> Vec<Value> {
        some.iter()
            .map(|one| {
                json!({
                    "id": one.id,
                    "name": one.name,
                    "installed": one.installed,
                    "version": one.version,
                    "security": one.security,
                    "until": one.until.and_then(time),
                })
            })
            .collect()
    };
    Ok(Some(json!({
        "from": ctx.settings.plugins.catalogue.place(),
        "updates": versions(&news.updates),
        "waiting": versions(&news.waiting),
        "withdrawn": news.withdrawn,
    })))
}
