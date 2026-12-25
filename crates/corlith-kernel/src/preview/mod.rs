//! **Preview environments** (ARCHITECTURE "Preview environments"): a copy of the site to try
//! changes on, what differs between the two, and the way of chosen changes back.
//!
//! * What a preview does not do, held here and not left to its settings: no mail leaves
//!   ([`crate::mail`] gives it the transport that only logs), no request to another server
//!   ([`Closed`]), no page to the render service, no schedule but housekeeping ([`fires`]), no
//!   search engine ([`guard`], `robots.txt`). `corlith preview` makes and serves it.
//! * A preview's database says that it is one, and no other site opens it ([`refuse_marked`]).
//! * [`state`]: what a site holds, as digests of its parts.
//! * [`compare`]: what changed in the preview, on the live site, or on both since the preview was
//!   made.
//! * [`promote`]: bringing changes to the live site, through the services that make them by hand.
//! * [`kept`]: the previews as they are kept, and what the running site tells of them.

pub mod compare;
pub mod kept;
pub mod promote;
pub mod state;

use std::net::IpAddr;
use std::path::Path;

use async_trait::async_trait;
use axum::extract::{Request, State};
use axum::http::header::HOST;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use corlith_core::settings::PreviewSettings;
use corlith_core::{Error, Result};
use corlith_jobs::Job;
use corlith_plugin::{HostName, OutboundRequest, OutboundResponse};
use serde::{Deserialize, Serialize};

use crate::access::Target;
use crate::context::AppContext;
use crate::governance::Actor;
use crate::plugin_outside::Outbound;
use crate::tools::Invoker;

/// The header every answer of a preview has.
const ROBOTS: HeaderName = HeaderName::from_static("x-robots-tag");

/// `robots.txt` of a preview, whatever the site's says.
pub(crate) const ROBOTS_TXT: &str = "User-agent: *\nDisallow: /\n";

/// The schedules a preview runs: they tidy up after the preview itself. Any other one is not
/// registered there, one added later among them: it may publish, take down, send or ask another
/// server for something.
const HOUSEKEEPING: &[&str] = &[
    crate::jobs::SessionCleanup::TYPE,
    crate::jobs::CachePrune::TYPE,
    crate::jobs::JobsPrune::TYPE,
    crate::jobs::MailPrune::TYPE,
    "events.prune",
    "editorial.prune_working_copies",
    "media.collect_garbage",
    "paths.follow_ups",
    "approvals.sweep",
    "site_assistant.sweep",
];

/// Whether the schedule of `job_type` runs on a site with `settings`.
pub(crate) fn fires(settings: &PreviewSettings, job_type: &str) -> bool {
    !settings.is_on() || HOUSEKEEPING.contains(&job_type)
}

/// The way out of a preview: there is none. Packages, the catalogue and the check of links all
/// ask through it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Closed;

fn closed() -> Error {
    Error::access_denied("this site is a preview: it sends nothing to other servers")
}

#[async_trait]
impl Outbound for Closed {
    async fn resolve(&self, _: &HostName) -> Result<Vec<IpAddr>> {
        Err(closed())
    }

    async fn fetch(&self, _: OutboundRequest) -> Result<OutboundResponse> {
        Err(closed())
    }
}

/// The host a preview answers to: that of `app.base_url`, with its port when it names one.
#[derive(Debug, Clone)]
pub(crate) struct Answers(String);

impl Answers {
    pub fn at(base_url: &str) -> Result<Self> {
        let host = base_url
            .split_once("://")
            .map(|(_, rest)| rest.split('/').next().unwrap_or_default())
            .filter(|host| !host.is_empty())
            .ok_or_else(|| Error::config("app.base_url names no host"))?;
        Ok(Self(host.to_ascii_lowercase()))
    }
}

/// Around everything a preview answers. A request for another host is refused before a cookie of
/// it is read or written: a browser sends the cookies of a host to every port of it, so the live
/// site's session on `localhost` would come here, and be taken for one that has ended. The health
/// check comes under any name. No answer is for a search engine.
pub(crate) async fn guard(
    State(answers): State<Answers>,
    request: Request,
    next: Next,
) -> Response {
    let asked = request
        .uri()
        .authority()
        .map(|authority| authority.as_str().to_owned())
        .or_else(|| Some(request.headers().get(HOST)?.to_str().ok()?.to_owned()))
        .unwrap_or_default();
    let health = request.uri().path() == crate::HEALTH_PATH;
    let mut response = if health || asked.eq_ignore_ascii_case(&answers.0) {
        next.run(request).await
    } else {
        let text = format!("This preview answers at {} only.\n", answers.0);
        (StatusCode::MISDIRECTED_REQUEST, text).into_response()
    };
    response
        .headers_mut()
        .insert(ROBOTS, HeaderValue::from_static("noindex, nofollow"));
    response
}

/// Refused unless `actor` is the command line's operator: what is here reads both sites past every
/// view check, and brings changes to one of them.
pub(crate) fn operator_only(actor: &Actor) -> Result<()> {
    if actor.is_operator() {
        Ok(())
    } else {
        Err(Error::access_denied(
            "only the site's operator compares a preview with the site and brings its changes over",
        ))
    }
}

/// What the two sites held when the preview was made, as the file beside the preview keeps it.
/// Bringing changes over moves both on.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Begun {
    pub preview: state::State,
    pub live: state::State,
}

impl Begun {
    /// As [`write`](Self::write) wrote it to `file`.
    pub fn read(file: &Path) -> Result<Self> {
        let failed = |why: String| Error::storage(format!("{}: {why}", file.display()));
        let text = std::fs::read(file).map_err(|error| failed(error.to_string()))?;
        serde_json::from_slice(&text).map_err(|error| failed(error.to_string()))
    }

    /// Write it to `file`, whole or not at all, for its owner alone to read.
    pub fn write(&self, file: &Path) -> Result<()> {
        write_whole(file, self)
    }
}

/// Write `value` to `file` as JSON, whole or not at all, for its owner alone to read.
fn write_whole(file: &Path, value: &impl Serialize) -> Result<()> {
    let dir = file.parent().unwrap_or(Path::new("."));
    let mut to = tempfile::NamedTempFile::new_in(dir).map_err(Error::storage)?;
    serde_json::to_writer(&mut to, value).map_err(Error::internal)?;
    to.as_file().sync_all().map_err(Error::storage)?;
    to.persist(file)
        .map(drop)
        .map_err(|error| Error::storage(error.error))
}

/// How a preview and the live site differ.
#[derive(Debug, Clone)]
pub struct Comparison {
    pub changes: Vec<compare::Change>,
    /// What the preview holds now.
    pub now: state::State,
}

/// Compare the site of `preview`, made when the two held `begun`, with that of `live`. The
/// operator's only.
pub async fn compared(
    [preview, live]: [&AppContext; 2],
    actor: &Actor,
    begun: &Begun,
) -> Result<Comparison> {
    let now = state::of(preview, actor).await?;
    let there = state::of(live, actor).await?;
    let mut changes = compare::compare([&begun.preview, &begun.live], [&now, &there]);
    let documents = state::documents(preview, actor).await?;
    let authority = crate::governance::authority_now(live, actor).await?;
    let documents = crate::config_transfer::Documents::from_values(documents)?;
    let differences = crate::config_transfer::compare(live, &authority, &documents, None).await?;
    for change in &mut changes {
        let compare::What::Document(name) = &change.what else {
            continue;
        };
        // Which values, as the two are now: their names alone.
        if change.how == compare::How::Changed
            && let Some(difference) = differences.iter().find(|one| one.name == *name)
        {
            change.parts = difference
                .values
                .iter()
                .map(|value| value.key.clone())
                .collect();
        }
    }
    Ok(Comparison { changes, now })
}

/// What was changed in the preview of `ctx` since it was made, as far as `invoker` may see it now:
/// configuration it administers, items it may view, of each the fields it may see. An item deleted
/// in the preview is not there to decide on, so it is not in the answer. Nothing of the live site
/// is.
pub(crate) async fn changes_seen_by(
    ctx: &AppContext,
    invoker: &Invoker,
) -> Result<Option<(String, Vec<compare::Change>)>> {
    let Some(name) = ctx.settings.preview.name.clone() else {
        return Ok(None);
    };
    let Some(file) = &ctx.settings.preview.made_from else {
        return Err(Error::conflict(
            "nothing says what this preview was made from: `corlith preview` did not make it",
        ));
    };
    let mut begun = Begun::read(file)?.preview;
    let authority = crate::governance::authority_now(ctx, invoker.actor()).await?;
    begun
        .documents
        .retain(|name, _| crate::config_transfer::administers(&authority, name));
    let mut now = state::content(ctx).await?;
    now.documents = state::digests(&state::documents_of(ctx, &authority).await?);
    let mut changes = compare::compare([&begun, &begun], [&now, &begun]);

    let principal = invoker.principal();
    let mut seen = Vec::new();
    for mut change in changes.drain(..) {
        match &change.what {
            compare::What::Document(_) => {}
            compare::What::Item(id) => {
                match ctx.entity_access.viewable(principal, *id).await {
                    Ok(_) => {}
                    Err(Error::NotFound(_) | Error::AccessDenied(_) | Error::Unauthenticated) => {
                        continue;
                    }
                    Err(error) => return Err(error),
                }
                // As stored: what may be seen of it is decided on that.
                let item = ctx.entities.get_raw(*id).await?;
                // That a version waits is told to who works on it.
                if item.latest_revision_id() != item.revision_id
                    && !ctx
                        .entity_access
                        .allows(principal, crate::Operation::Update, &Target::entity(&item))
                        .await?
                {
                    continue;
                }
                let subtype = ctx.subtypes.get(&item.entity_type, &item.subtype).await?;
                let visible = ctx
                    .display
                    .visible_fields(principal, &item, &subtype)
                    .await?;
                change.parts.retain(|part| {
                    part.strip_prefix(state::FIELD)
                        .is_none_or(|field| visible.contains(field))
                });
                if change.parts.is_empty() {
                    continue;
                }
            }
            // A path or a file is told by who may see it only through its item.
            compare::What::Address(_) | compare::What::File(_) => continue,
        }
        seen.push(change);
    }
    Ok(Some((name, seen)))
}

/// The entry of a preview's own database that says which preview it is, for a database that is not
/// in the preview's directory: only one that says so is ever emptied.
pub(crate) const MARKER: &str = "preview";

fn marker(db: &corlith_db::Db) -> Result<corlith_entity::KvNamespace> {
    let namespace = corlith_core::Identifier::new("kernel")?;
    Ok(corlith_entity::KvStore::new(db.clone()).namespace(namespace))
}

/// Say in the database of `ctx` that it is that of preview `id`.
pub async fn mark(ctx: &AppContext, actor: &Actor, id: uuid::Uuid) -> Result<()> {
    crate::governance::require_step_up(actor)?;
    operator_only(actor)?;
    marker(&ctx.db)?.set(MARKER, &serde_json::json!(id)).await
}

/// Take the mark off `db` ([`crate::governance::adopt_preview`]).
pub(crate) async fn unmark_in(db: &corlith_db::Db) -> Result<()> {
    marker(db)?.delete(MARKER).await.map(drop)
}

/// Refused when `db` is a preview's and the site with `settings` is none: the preview's age ends,
/// and its database is emptied then (seventy-eighth review BS1).
pub async fn refuse_marked(settings: &PreviewSettings, db: &corlith_db::Db) -> Result<()> {
    if settings.is_on() || marked_in(db).await?.is_none() {
        return Ok(());
    }
    Err(Error::conflict(
        "this database was made for a preview, and is emptied when that preview is deleted. If it \
         is to be the database of this site from now on, run corlith preview adopt; if not, \
         correct database.url",
    ))
}

/// The preview whose database `db` is, if it says so. Asked of a database nothing else is known
/// of, so without a site around it.
pub async fn marked_in(db: &corlith_db::Db) -> Result<Option<uuid::Uuid>> {
    if !db.table_exists("kv").await? {
        return Ok(None);
    }
    let said = marker(db)?.get(MARKER).await?;
    Ok(said.and_then(|value| serde_json::from_value(value).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_fires_housekeeping_and_nothing_it_does_not_know() {
        let on = PreviewSettings {
            name: Some("spring".to_owned()),
            made_from: None,
        };
        let off = PreviewSettings::default();
        for job in [
            "editorial.publish_due",
            "plugin_services.content_dates",
            "plugin_services.links",
            "plugin_services.look_for_updates",
            "plugin_services.mail_results",
            "kernel.plugin_schedules",
            "content.anchor_heads",
            "kernel.plugins_maintain",
            "made.up_later",
        ] {
            assert!(!fires(&on, job), "{job}");
            assert!(fires(&off, job), "{job}");
        }
        assert!(fires(&on, crate::jobs::SessionCleanup::TYPE));
    }

    #[test]
    fn a_preview_answers_at_the_host_of_its_address() {
        let host = |url: &str| Answers::at(url).map(|answers| answers.0);
        assert_eq!(
            host("http://Spring.localhost:8081").expect("a host"),
            "spring.localhost:8081"
        );
        assert_eq!(host("https://try.example/").expect("a host"), "try.example");
        host("nothing").expect_err("no host");
    }
}
