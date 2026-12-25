//! Films of outside services played on this site's pages, after the visitor asked for it.
//!
//! * **Nothing by default.** A `video` node with the address of a film elsewhere is a link.
//!   Whoever holds `media.administer` allows a service ([`DOCUMENT`]); then the node has a button
//!   that says which service is contacted, and nothing is asked of it before the press.
//! * **What is framed is a page of this site** ([`PATH`]), and that page alone may frame the
//!   service: its policy is `default-src 'none'` and the one host. The policy of the pages with
//!   the button never names another host, so nothing on them can frame one, whatever a plugin or
//!   an editor writes.
//! * **What the page takes** is a service that is allowed now and a film whose id has the
//!   service's form, signed by this site: nobody makes this site show a film of their choice by
//!   writing an address. It is not kept in any cache, so a service that is no longer allowed is
//!   gone at once.
//! * The services are asked in the mode that sets no cookies before play, where they have one.
//!   They learn the visitor's address and which site the film is on (they refuse without), not
//!   which page.

use std::collections::BTreeSet;

use axum::body::Body;
use axum::extract::{Path as UrlPath, RawQuery, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, HeaderValue, REFERRER_POLICY,
};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use corlith_core::{Error, Result, ValidationErrors, msg};
use corlith_entity::ConfigSchema;
use corlith_http::HttpError;
use corlith_http::security::FramedByThisSite;
use corlith_media::{Signature, UrlSigner};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::context::AppContext;
use crate::governance::{Actor, Target, actions};
use crate::media::MEDIA_ADMINISTER;

/// The document of the allowed services.
pub const DOCUMENT: &str = "media.films";
/// Where films are framed: `/files/films/<service>/<film>?<signature>`.
pub const PATH: &str = "/files/films";
const PURPOSE: &str = "film";
/// All the framed page says of its look; its policy names this text's digest.
const STYLE: &str = "html,body{height:100%;margin:0;background:#000}\
    iframe{display:block;width:100%;height:100%;border:0}";

/// A service whose films can be played here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    Youtube,
    Vimeo,
}

impl Service {
    pub const ALL: [Self; 2] = [Self::Youtube, Self::Vimeo];

    pub fn id(self) -> &'static str {
        match self {
            Self::Youtube => "youtube",
            Self::Vimeo => "vimeo",
        }
    }

    /// Its name, the same in every language.
    pub fn name(self) -> &'static str {
        match self {
            Self::Youtube => "YouTube",
            Self::Vimeo => "Vimeo",
        }
    }

    fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|service| service.id() == id)
    }

    /// The only host its films are framed from.
    pub fn host(self) -> &'static str {
        match self {
            Self::Youtube => "www.youtube-nocookie.com",
            Self::Vimeo => "player.vimeo.com",
        }
    }

    /// Whether `film` has the form of the service's ids: letters, digits, `-` and `_` only.
    fn is_film(self, film: &str) -> bool {
        match self {
            Self::Youtube => {
                film.len() == 11
                    && film
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            }
            // An unlisted film has a second part.
            Self::Vimeo => {
                let (number, key) = film.split_once('-').unwrap_or((film, "0"));
                (1..=12).contains(&number.len())
                    && number.bytes().all(|b| b.is_ascii_digit())
                    && (1..=32).contains(&key.len())
                    && key.bytes().all(|b| b.is_ascii_alphanumeric())
            }
        }
    }

    /// The address of `film`'s player.
    fn player(self, film: &str) -> String {
        let host = self.host();
        match self {
            Self::Youtube => format!("https://{host}/embed/{film}?autoplay=1&rel=0"),
            Self::Vimeo => {
                let (number, key) = film.split_once('-').unwrap_or((film, ""));
                let key = if key.is_empty() {
                    String::new()
                } else {
                    format!("&h={key}")
                };
                format!("https://{host}/video/{number}?autoplay=1&dnt=1{key}")
            }
        }
    }
}

/// The film at `address`, as people copy it from the service: only the forms known here.
pub fn film_at(address: &str) -> Option<(Service, String)> {
    let rest = address.strip_prefix("https://")?;
    let rest = rest.split('#').next().unwrap_or(rest);
    let (place, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, path) = place.split_once('/')?;
    let path = path.trim_end_matches('/');
    let asked = |name: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find_map(|(key, value)| (key == name).then_some(value))
    };
    let (service, film) = match host.trim_start_matches("www.") {
        "youtube.com" | "m.youtube.com" | "youtube-nocookie.com" => {
            let film = if path == "watch" {
                asked("v")?
            } else {
                path.strip_prefix("embed/")
                    .or_else(|| path.strip_prefix("shorts/"))
                    .or_else(|| path.strip_prefix("live/"))?
            };
            (Service::Youtube, film.to_owned())
        }
        "youtu.be" => (Service::Youtube, path.to_owned()),
        "vimeo.com" => (Service::Vimeo, path.replacen('/', "-", 1)),
        "player.vimeo.com" => {
            let number = path.strip_prefix("video/")?;
            let film = asked("h").map_or(number.to_owned(), |key| format!("{number}-{key}"));
            (Service::Vimeo, film)
        }
        _ => return None,
    };
    service.is_film(&film).then_some((service, film))
}

/// The services films may be played from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Films {
    #[serde(default)]
    pub services: BTreeSet<Service>,
}

/// The configuration schema of [`DOCUMENT`].
#[derive(Debug, Clone, Copy, Default)]
pub struct FilmsSchema;

impl ConfigSchema for FilmsSchema {
    fn prefix(&self) -> &str {
        DOCUMENT
    }

    fn validate(&self, _name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if let Err(error) = serde_json::from_value::<Films>(data.clone()) {
            errors.add(
                "",
                msg!("kernel-films-not-settings", error = error.to_string()),
            );
        }
        errors
    }

    fn rename_subtype(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        None
    }

    fn translatable(&self, _name: &str, _data: &Value) -> Vec<corlith_entity::TranslatableText> {
        Vec::new()
    }
}

/// The allowed services: none without the document or when it is malformed (logged).
pub async fn allowed(ctx: &AppContext) -> Result<Films> {
    Ok(ctx
        .config
        .get(DOCUMENT)
        .await?
        .map(serde_json::from_value)
        .transpose()
        .unwrap_or_else(|error| {
            tracing::error!(%error, document = DOCUMENT, "malformed; no service is allowed");
            None
        })
        .unwrap_or_default())
}

/// Allow the services of `films` and no others, as `actor` (`media.administer`), audited.
pub async fn save(ctx: &AppContext, actor: &Actor, films: &Films) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    lock.require(actor, MEDIA_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = config.get(DOCUMENT).await?;
    let after = serde_json::to_value(films).map_err(Error::internal)?;
    config.set(DOCUMENT, &after).await?;
    drop(config);
    lock.record(
        actor,
        actions::MEDIA_FILMS_UPDATE,
        Target::config(DOCUMENT),
        json!({ "before": before, "after": after }),
    )
    .await?;
    lock.release().await
}

async fn signer(ctx: &AppContext) -> Result<UrlSigner> {
    let key = crate::plugin_public::tickets::key(ctx).await?;
    UrlSigner::new(key.to_hex().as_bytes())
}

fn resource(service: Service, film: &str) -> String {
    format!("{}/{film}", service.id())
}

/// What a page needs to play the film at `address`: the service's name and the address to frame.
/// `None` where it stays a link.
pub(crate) async fn shown(ctx: &AppContext, address: &str) -> Result<Option<Value>> {
    let Some((service, film)) = film_at(address) else {
        return Ok(None);
    };
    if !allowed(ctx).await?.services.contains(&service) {
        return Ok(None);
    }
    let resource = resource(service, &film);
    let signature = signer(ctx)
        .await?
        .sign_at(PURPOSE, &resource, None, ctx.clock.now())?;
    Ok(Some(json!({
        "service": service.name(),
        "src": format!("{PATH}/{resource}?{}", signature.query()),
    })))
}

/// `GET /files/films/{service}/{film}`: the page that frames the player.
pub(crate) async fn serve(
    State(ctx): State<AppContext>,
    UrlPath((service, film)): UrlPath<(String, String)>,
    RawQuery(query): RawQuery,
) -> std::result::Result<Response<Body>, HttpError> {
    Ok(page(&ctx, &service, &film, query.as_deref()).await?)
}

async fn page(
    ctx: &AppContext,
    service: &str,
    film: &str,
    query: Option<&str>,
) -> Result<Response<Body>> {
    let missing = || Error::not_found("film");
    let service = Service::parse(service)
        .filter(|service| service.is_film(film))
        .ok_or_else(missing)?;
    let signature = Signature::from_query(query.unwrap_or_default()).map_err(|_| missing())?;
    signer(ctx)
        .await?
        .verify(
            PURPOSE,
            &resource(service, film),
            &signature,
            ctx.clock.now(),
        )
        .map_err(|_| missing())?;
    if !allowed(ctx).await?.services.contains(&service) {
        return Err(missing());
    }
    let (name, player) = (service.name(), service.player(film).replace('&', "&amp;"));
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{name}</title>\
         <style>{STYLE}</style></head><body><iframe src=\"{player}\" title=\"{name}\" \
         sandbox=\"allow-scripts allow-same-origin allow-presentation\" \
         allow=\"autoplay; fullscreen; encrypted-media; picture-in-picture\" allowfullscreen \
         referrerpolicy=\"strict-origin\"></iframe></body></html>"
    );
    let style = STANDARD.encode(Sha256::digest(STYLE));
    let policy = format!(
        "default-src 'none'; style-src 'sha256-{style}'; frame-src https://{}; \
         frame-ancestors 'self'; base-uri 'none'; form-action 'none'",
        service.host()
    );
    let mut response = Response::new(Body::from(html));
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("strict-origin"));
    headers.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_str(&policy).map_err(Error::internal)?,
    );
    response.extensions_mut().insert(FramedByThisSite);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn films_are_known_by_the_addresses_people_copy() {
        for (address, service, film) in [
            (
                "https://www.youtube.com/watch?v=aqz-KE-bpKQ&t=10",
                Service::Youtube,
                "aqz-KE-bpKQ",
            ),
            (
                "https://youtu.be/aqz-KE-bpKQ?si=abc",
                Service::Youtube,
                "aqz-KE-bpKQ",
            ),
            (
                "https://www.youtube-nocookie.com/embed/aqz-KE-bpKQ",
                Service::Youtube,
                "aqz-KE-bpKQ",
            ),
            (
                "https://m.youtube.com/shorts/aqz-KE-bpKQ",
                Service::Youtube,
                "aqz-KE-bpKQ",
            ),
            ("https://vimeo.com/76979871", Service::Vimeo, "76979871"),
            (
                "https://vimeo.com/76979871/8272103f6e",
                Service::Vimeo,
                "76979871-8272103f6e",
            ),
            (
                "https://player.vimeo.com/video/76979871?h=8272103f6e",
                Service::Vimeo,
                "76979871-8272103f6e",
            ),
        ] {
            assert_eq!(
                film_at(address),
                Some((service, film.to_owned())),
                "{address}"
            );
        }
        for other in [
            "http://youtu.be/aqz-KE-bpKQ",
            "https://youtu.be/aqz-KE-bpK\"",
            "https://youtu.be/../../evil",
            "https://youtu.be.evil.example/aqz-KE-bpKQ",
            "https://evil.example/https://youtu.be/aqz-KE-bpKQ",
            "https://youtu.be@evil.example/aqz-KE-bpKQ",
            "https://www.youtube.com/playlist?list=aqz-KE-bpKQ",
            "https://vimeo.com/channels/staffpicks",
            "https://vimeo.com/1/2/3",
            "https://video.example/1",
        ] {
            assert_eq!(film_at(other), None, "{other}");
        }
    }

    #[test]
    fn players_are_asked_not_to_remember() {
        let (service, film) = film_at("https://vimeo.com/7/ab1").expect("a film");
        assert_eq!(
            service.player(&film),
            "https://player.vimeo.com/video/7?autoplay=1&dnt=1&h=ab1"
        );
        assert!(
            Service::Youtube
                .player("aqz-KE-bpKQ")
                .starts_with("https://www.youtube-nocookie.com/embed/aqz-KE-bpKQ?")
        );
    }
}
