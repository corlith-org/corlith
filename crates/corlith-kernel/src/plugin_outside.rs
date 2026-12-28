//! Mail and other services as interface 0.3 extends them (`corlith:plugin/outside`): messages
//! to accounts and roles with files, the tokens of `[[connections]]`, pictures and the results
//! of the link checks.
//!
//! [`OutsideService`] says what the broker has checked before a call arrives. It also makes the
//! requests of a connection, to a configured host and for an imported picture itself: no
//! redirect is followed, and the addresses a name leads to are checked and connected to as
//! checked. Here:
//!
//! * messages and what became of them ([`mail`]);
//! * the addresses they may be from ([`senders`]);
//! * the site's accounts at other services ([`connections`]);
//! * the core's own link check ([`links`]);
//! * the one way the core itself asks another server for something ([`Outbound`], [`ask`]).

pub mod connections;
pub mod links;
pub mod mail;
pub mod senders;

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result};
use corlith_db::Db;
use corlith_db::schema::{Migration, Step};
use corlith_media::rendition::Operation;
use corlith_plugin::content::ItemRef;
use corlith_plugin::outside::{
    Connection, ConnectionState, Delivery, LinkPage, LinkQuery, MAX_PICTURE_BYTES,
};
use corlith_plugin::services::ServiceError;
use corlith_plugin::{
    HostName, MediaReach, OutboundRequest, OutboundResponse, OutsideService, ServiceResult, net,
};
use tokio::io::AsyncReadExt;

use crate::context::AppContext;
use crate::host::Site;
use crate::plugin_services::PLUGIN_SERVICES_MODULE;

pub(crate) const MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0011_outside",
    &[
        Step::CreateTable(mail::TABLE),
        Step::CreateIndex(mail::BY_DELIVERY),
        Step::CreateTable(connections::TOKENS_TABLE),
        Step::CreateTable(connections::ATTEMPTS_TABLE),
        Step::CreateTable(links::LINKS_TABLE),
        Step::CreateIndex(links::BY_DUE),
        Step::CreateTable(links::USES_TABLE),
        Step::CreateIndex(links::BY_ITEM),
    ],
);

/// Requests that leave the site. The addresses are looked up here and checked by the caller,
/// who then has the request made to exactly those.
#[async_trait]
pub trait Outbound: std::fmt::Debug + Send + Sync + 'static {
    async fn resolve(&self, host: &HostName) -> Result<Vec<IpAddr>>;
    /// To `request.addresses` only, following no redirect.
    async fn fetch(&self, request: OutboundRequest) -> Result<OutboundResponse>;
}

/// The network.
#[derive(Debug, Clone, Copy, Default)]
pub struct Network;

#[async_trait]
impl Outbound for Network {
    async fn resolve(&self, host: &HostName) -> Result<Vec<IpAddr>> {
        let found = tokio::net::lookup_host((host.as_str(), 443)).await;
        let found =
            found.map_err(|error| Error::plugin(format!("could not resolve {host}: {error}")))?;
        Ok(found.map(|address| address.ip()).collect())
    }

    async fn fetch(&self, request: OutboundRequest) -> Result<OutboundResponse> {
        corlith_plugin::fetch::fetch_pinned(&request).await
    }
}

/// Ask `url`, which must be `https` at a public address, for something in the core's own name.
/// The answer may be a redirect: it is not followed.
pub(crate) async fn ask(
    ctx: &AppContext,
    method: &str,
    url: &str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    most: usize,
    wait: Duration,
) -> Result<OutboundResponse> {
    send(ctx, false, method, url, headers, body, most, wait).await
}

/// [`ask`] for a page anybody may ask for, also by plain `http`.
pub(crate) async fn ask_web(
    ctx: &AppContext,
    method: &str,
    url: &str,
    headers: Vec<(String, String)>,
    most: usize,
    wait: Duration,
) -> Result<OutboundResponse> {
    send(ctx, true, method, url, headers, Vec::new(), most, wait).await
}

#[allow(clippy::too_many_arguments)]
async fn send(
    ctx: &AppContext,
    allow_http: bool,
    method: &str,
    url: &str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    most: usize,
    wait: Duration,
) -> Result<OutboundResponse> {
    let refused = |why: net::Denied| Error::access_denied(why.0);
    let host = reqwest::Url::parse(url)
        .ok()
        .and_then(|url| HostName::new(url.host_str()?).ok())
        .ok_or_else(|| Error::access_denied("not the address of a public host"))?;
    let destination = net::check_url(url, &BTreeSet::from([host]), allow_http).map_err(refused)?;
    let found = ctx.outbound.resolve(&destination.host).await?;
    net::check_resolved(&found).map_err(refused)?;
    let port = destination.port;
    let request = OutboundRequest {
        method: method.to_owned(),
        url: destination.url.to_string(),
        host: destination.host,
        addresses: found
            .into_iter()
            .map(|ip| SocketAddr::new(ip, port))
            .collect(),
        headers,
        body,
        max_response_bytes: most,
        timeout: wait,
        allow_http,
    };
    ctx.outbound.fetch(request).await
}

/// The service behind `corlith:plugin/outside`.
pub(crate) fn service(site: Site) -> Arc<dyn OutsideService> {
    Arc::new(Outside { site })
}

struct Outside {
    site: Site,
}

/// Forget what is kept for `plugin`: its messages' ends and its connections with their tokens.
pub(crate) async fn forget(db: &Db, plugin: &Identifier) -> Result<u64> {
    Ok(mail::forget(db, plugin).await? + connections::forget(db, plugin).await?)
}

#[async_trait]
impl OutsideService for Outside {
    async fn deliver(&self, plugin: &Identifier, delivery: Delivery) -> ServiceResult<String> {
        let ctx = self.site.context()?;
        mail::deliver(&ctx, &self.site, plugin, delivery).await
    }

    async fn senders(&self, _plugin: &Identifier) -> ServiceResult<Vec<String>> {
        Ok(senders::usable(&self.site.context()?).await?)
    }

    async fn connection_state(
        &self,
        plugin: &Identifier,
        connection: &Connection,
    ) -> ServiceResult<ConnectionState> {
        Ok(connections::state(&self.site.context()?, plugin, connection).await?)
    }

    async fn token(&self, plugin: &Identifier, connection: &Connection) -> ServiceResult<String> {
        connections::token(&self.site.context()?, plugin, connection).await
    }

    async fn picture(
        &self,
        plugin: &Identifier,
        id: &str,
        width: u32,
        reach: MediaReach,
    ) -> ServiceResult<Vec<u8>> {
        picture(&self.site.context()?, plugin, id, width, reach).await
    }

    async fn links(&self, plugin: &Identifier, query: LinkQuery) -> ServiceResult<LinkPage> {
        links::query(&self.site.context()?, plugin, query).await
    }

    async fn recheck(&self, _plugin: &Identifier, item: ItemRef) -> ServiceResult<()> {
        links::recheck(&self.site.context()?, &item).await
    }
}

/// How long a package's call waits for its turn to have a picture scaled.
const PICTURE_PATIENCE: Duration = Duration::from_secs(2);

/// How wide `operations` can make a picture at most.
fn widest(operations: &[Operation]) -> Option<u32> {
    operations
        .iter()
        .rev()
        .find_map(|operation| match operation {
            Operation::Scale { width, .. } => *width,
            Operation::Resize { width, .. }
            | Operation::ScaleAndCrop { width, .. }
            | Operation::Crop { width, .. } => Some(*width),
        })
}

/// The picture itself if it is no wider than `width`, else the widest of the site's renditions
/// that is not. While the site is busy making others, a narrower one that is ready already: a
/// package told that there is none would show the original.
async fn picture(
    ctx: &AppContext,
    plugin: &Identifier,
    id: &str,
    width: u32,
    reach: MediaReach,
) -> ServiceResult<Vec<u8>> {
    let missing = || ServiceError::not_found("no such picture");
    let file = crate::plugin_media::seen(ctx, plugin, id, reach)
        .await?
        .filter(|file| file.mime.starts_with("image/"))
        .ok_or_else(missing)?;
    let media = ctx.media.media();
    let (backend, key) = if file.width.is_some_and(|own| own <= width) {
        (file.backend.clone(), file.storage_key.clone())
    } else {
        let renditions = ctx
            .media
            .renditions()
            .await
            .map_err(|_| ServiceError::unavailable("the renditions cannot be read"))?;
        let mut fitting: Vec<_> = renditions
            .iter()
            .filter_map(|rendition| Some((widest(&rendition.operations)?, rendition.name.as_str())))
            .filter(|(wide, _)| *wide <= width)
            .collect();
        fitting.sort_by_key(|(wide, _)| std::cmp::Reverse(*wide));
        let Some(((_, first), narrower)) = fitting.split_first() else {
            return Err(ServiceError::unavailable(
                "the site has no rendition that narrow",
            ));
        };
        let derivatives = &media.derivatives;
        let made = derivatives.generate_in_turn(first, &file, PICTURE_PATIENCE);
        let made = match made.await {
            Err(busy @ (Error::Conflict(_) | Error::Storage(_))) => {
                let mut ready = None;
                for (_, name) in narrower {
                    ready = derivatives.ready(name, &file).await?;
                    if ready.is_some() {
                        break;
                    }
                }
                ready.ok_or(busy)?
            }
            made => made?,
        };
        (made.backend, made.storage_key)
    };
    let storage = media.service.storages().get(&backend)?;
    read(storage.get(&key, None).await?, MAX_PICTURE_BYTES).await
}

/// All of `source`, refused past `most` bytes.
pub(crate) async fn read(
    source: impl tokio::io::AsyncRead + Unpin,
    most: usize,
) -> ServiceResult<Vec<u8>> {
    let mut bytes = Vec::new();
    let limit = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
    let mut source = source.take(limit);
    source
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| Error::storage(error.to_string()))?;
    if bytes.len() > most {
        return Err(ServiceError::too_large("the file is too large"));
    }
    Ok(bytes)
}
