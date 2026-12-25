//! The imports of `corlith:plugin/outside`: messages, accounts at other services, hosts an
//! administrator typed, remote pictures and what is known of links.

use std::collections::BTreeSet;

use corlith_core::Identifier;

use super::{
    GuestResult, Service, ServiceCheck, check_item_id, codes, fetch, fetch_host, service_type,
};
use crate::bindings::corlith::plugin::{outside, types};
use crate::capability::{Capability, HostName};
use crate::content::ItemRef;
use crate::outside::{Attachment, Connection, Delivery, LinkQuery, MAX_PICTURE_BYTES, is_picture};
use crate::runtime::CallState;
use crate::services::{NewMedia, ServiceError};

/// What the shared fetch of the broker answers, as an error of a service.
fn failed(error: types::PluginError) -> ServiceError {
    ServiceError {
        code: [
            codes::CAPABILITY_DENIED,
            codes::INVALID,
            codes::TOO_LARGE,
            codes::NOT_FOUND,
        ]
        .into_iter()
        .find(|code| *code == error.code)
        .unwrap_or(codes::UNAVAILABLE),
        message: error.message,
    }
}

/// Whether `response` gives `token` back, in a header or the body.
fn echoes(response: &types::HttpResponse, token: &str) -> bool {
    let token = token.as_bytes();
    let within = |bytes: &[u8]| bytes.windows(token.len()).any(|part| part == token);
    response
        .headers
        .iter()
        .any(|(name, value)| within(name.as_bytes()) || within(value.as_bytes()))
        || within(&response.body)
}

impl Service {
    fn connection(&self, name: &str) -> ServiceCheck<&Connection> {
        let mut connections = self.declared.connections.iter();
        connections
            .find(|connection| connection.name == name)
            .ok_or_else(|| ServiceError::invalid("the manifest declares no such `[[connections]]`"))
    }

    async fn fetch(
        &self,
        hosts: &BTreeSet<HostName>,
        request: types::HttpRequest,
        token: Option<&str>,
    ) -> ServiceCheck<types::HttpResponse> {
        let host = std::sync::Arc::clone(&self.host);
        let plugin = self.plugin.clone();
        fetch(
            host,
            plugin,
            self.limits,
            self.deadline,
            hosts,
            request,
            token,
        )
        .await
        .map_err(failed)
    }

    /// A request with the connection's token, which the package never holds: it cannot set the
    /// header itself, reach another host with it, or read it out of the answer.
    async fn connection_fetch(
        &self,
        name: &str,
        request: types::HttpRequest,
    ) -> ServiceCheck<types::HttpResponse> {
        let connection = self.connection(name)?;
        let hosts: BTreeSet<HostName> = connection
            .hosts
            .iter()
            .filter_map(|host| HostName::new(host.as_str()).ok())
            .collect();
        let host = fetch_host(&request.url).map_err(failed)?;
        if !hosts.contains(&host) {
            return Err(ServiceError::denied("not one of the connection's `hosts`"));
        }
        let own = |(name, _): &(String, String)| {
            let name = name.to_ascii_lowercase();
            name == "authorization" || name == "cookie"
        };
        if request.headers.iter().any(own) {
            return Err(ServiceError::invalid(
                "the host adds the authorization itself",
            ));
        }
        // `TRACE` is no method a plugin has, and the URL is the package's own text: a token in
        // it cannot be, for the package has none.
        let token = self
            .services
            .outside
            .token(&self.plugin, connection)
            .await?;
        let usable = token.len() >= 8 && token.bytes().all(|b| b.is_ascii_graphic());
        if !usable {
            return Err(ServiceError::unavailable(
                "the connection has no usable token",
            ));
        }
        let response = self.fetch(&hosts, request, Some(&token)).await?;
        if echoes(&response, &token) {
            tracing::warn!(plugin = %self.plugin, connection = %name, "answer repeats the token; withheld");
            return Err(ServiceError::unavailable("the answer cannot be passed on"));
        }
        Ok(response)
    }

    /// The host an administrator typed into `setting`.
    async fn configured_host(&self, setting: &str) -> ServiceCheck<HostName> {
        if !self.declared.hosts.contains(setting) {
            return Err(ServiceError::invalid(
                "not a `host` setting of the manifest",
            ));
        }
        let typed = self.host.config_get(&self.plugin, setting).await;
        let typed = typed.map_err(|_| ServiceError::unavailable("the settings cannot be read"))?;
        typed
            .as_ref()
            .and_then(|host| host.as_str())
            .and_then(|host| HostName::new(host).ok())
            .ok_or_else(|| ServiceError::unavailable("no host is set"))
    }
}

impl outside::Host for CallState {
    async fn mail_deliver(&mut self, delivery: String) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "mail-deliver",
                Capability::MailSend,
                move |service| async move {
                    let delivery: Delivery = service.read("the message", &delivery)?;
                    delivery.check()?;
                    service.check_unsubscribe(&delivery.mail)?;
                    for attachment in &delivery.attachments {
                        service.needs(match attachment {
                            Attachment::Upload { .. } => Capability::Uploads,
                            Attachment::Media { .. } => Capability::MediaRead,
                        })?;
                    }
                    service
                        .services
                        .outside
                        .deliver(&service.plugin, delivery)
                        .await
                },
            )
            .await
    }

    async fn mail_senders(&mut self) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service("mail-senders", Capability::MailSend, |service| async move {
                let outside = &service.services.outside;
                service.write(&outside.senders(&service.plugin).await?)
            })
            .await
    }

    async fn connection_state(&mut self, name: String) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "connection-state",
                Capability::Connections,
                move |service| async move {
                    let connection = service.connection(&name)?;
                    let outside = &service.services.outside;
                    service.write(
                        &outside
                            .connection_state(&service.plugin, connection)
                            .await?,
                    )
                },
            )
            .await
    }

    async fn connection_fetch(
        &mut self,
        name: String,
        request: types::HttpRequest,
    ) -> wasmtime::Result<GuestResult<types::HttpResponse>> {
        self.broker
            .service(
                "connection-fetch",
                Capability::Connections,
                move |service| async move { service.connection_fetch(&name, request).await },
            )
            .await
    }

    async fn configured_fetch(
        &mut self,
        setting: String,
        request: types::HttpRequest,
    ) -> wasmtime::Result<GuestResult<types::HttpResponse>> {
        self.broker
            .service(
                "configured-fetch",
                Capability::HttpFetchConfigured,
                move |service| async move {
                    let hosts = BTreeSet::from([service.configured_host(&setting).await?]);
                    service.fetch(&hosts, request, None).await
                },
            )
            .await
    }

    async fn media_import(
        &mut self,
        url: String,
        file: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        // As for `http-fetch`: the capability is on the host.
        let host = match fetch_host(&url) {
            Ok(host) => host,
            Err(error) => return Ok(Err(error)),
        };
        self.broker
            .service(
                "media-import",
                Capability::HttpFetch(host.clone()),
                move |service| async move {
                    service.needs(Capability::MediaWrite)?;
                    let file: NewMedia = service.read("the file", &file)?;
                    file.check_words()?;
                    let request = types::HttpRequest {
                        method: "GET".to_owned(),
                        url,
                        headers: Vec::new(),
                        body: Vec::new(),
                    };
                    let response = service
                        .fetch(&BTreeSet::from([host]), request, None)
                        .await?;
                    if response.status != 200 {
                        return Err(ServiceError::unavailable(format!(
                            "the other site answered {}",
                            response.status
                        )));
                    }
                    if !is_picture(&response.body) {
                        return Err(ServiceError::invalid("not a picture the library takes"));
                    }
                    file.check(&response.body)?;
                    let data = &service.services.data;
                    service.write(
                        &data
                            .media_save(&service.plugin, file, response.body)
                            .await?,
                    )
                },
            )
            .await
    }

    async fn media_read(
        &mut self,
        id: String,
        width: u32,
    ) -> wasmtime::Result<GuestResult<Vec<u8>>> {
        self.broker
            .service(
                "media-read",
                self.broker.library(),
                move |service| async move {
                    check_item_id(&id)?;
                    if !(16..=2_048).contains(&width) {
                        return Err(ServiceError::invalid("a picture is 16 to 2048 pixels wide"));
                    }
                    let outside = &service.services.outside;
                    let bytes = outside.picture(&service.plugin, &id, width, service.reach());
                    let bytes = bytes.await?;
                    if bytes.len() > MAX_PICTURE_BYTES {
                        return Err(ServiceError::too_large("the picture is over 1 MiB"));
                    }
                    Ok(bytes)
                },
            )
            .await
    }

    async fn links_query(&mut self, query: String) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "links-query",
                Capability::LinksResults,
                move |service| async move {
                    let query: LinkQuery = service.read("the query", &query)?;
                    query.check()?;
                    if let Some(item) = &query.item {
                        service_type(&item.entity_type)?;
                    }
                    let outside = &service.services.outside;
                    service.write(&outside.links(&service.plugin, query).await?)
                },
            )
            .await
    }

    async fn links_recheck(
        &mut self,
        entity_type: String,
        id: String,
    ) -> wasmtime::Result<GuestResult<()>> {
        self.broker
            .service(
                "links-recheck",
                Capability::LinksResults,
                move |service| async move {
                    let entity_type: Identifier = service_type(&entity_type)?;
                    check_item_id(&id)?;
                    let item = ItemRef::new(entity_type.as_str(), id);
                    service
                        .services
                        .outside
                        .recheck(&service.plugin, item)
                        .await
                },
            )
            .await
    }
}
