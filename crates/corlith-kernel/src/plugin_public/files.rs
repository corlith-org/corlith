//! Pictures, sound and films plugins answer with: what they count towards, and how a browser
//! keeps them.
//!
//! One page of a gallery asks for a hundred pictures, so they have a limit of their own
//! ([`FILES_PER_MINUTE`]) and take nothing from what a visitor may look at
//! ([`super::VIEWS_PER_MINUTE`]). What a route answers is known only once the plugin has run, and
//! neither the plugin nor the browser is asked beforehand: either could claim it. So:
//!
//! * A route's first request counts as a page. Once it answered with a file ([`is_file`]), the page
//!   is given back, a file is counted, and the route's later requests count as files *before* the
//!   plugin runs.
//! * Whatever such a route answers that is no file (a page, an error, "not found") is counted as a
//!   page after all, and withheld when none is left. After a page the route is asked as a page again.
//! * Such answers have a small limit of their own ([`MISSES_PER_MINUTE`]), asked before the plugin
//!   runs: whoever keeps asking for what is not there stops costing anything.
//! * A request the host refused because the plugin was busy, over its budget or paused
//!   ([`NeverRan`]) is neither: a large gallery asks for more at once than may wait. It stays
//!   counted as a file. One that ran out of time did run, and counts.
//!
//! So nobody sees more pages than [`super::VIEWS_PER_MINUTE`] whatever a plugin mixes on one route,
//! and nobody makes plugins run more often than these limits together allow; the time that takes is
//! bounded by the plugin's own budget (`corlith_plugin::admission`).

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, IF_RANGE,
    RANGE,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use corlith_api::limits::Buckets;
use corlith_core::Identifier;
use corlith_media::ClientKey;
use corlith_plugin::response::PluginResponse;
use sha2::{Digest, Sha256};

/// Pictures and other files of plugins one client may ask for in a minute: ten for each page.
pub const FILES_PER_MINUTE: u32 = 1200;

/// Answers of a route of files that were no files, for one client in a minute: as many as pages.
const MISSES_PER_MINUTE: u32 = super::VIEWS_PER_MINUTE;

/// A public route: its plugin and its path in the manifest.
pub(super) type RouteKey = (Identifier, String);

#[derive(Debug)]
pub(super) struct Files {
    asked: Buckets<ClientKey>,
    /// Taken before the plugin runs and given back when it answered with a file or never ran.
    misses: Buckets<ClientKey>,
    /// The routes whose last answer but errors was a file. As many as manifests have routes.
    known: Mutex<HashSet<RouteKey>>,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            asked: Buckets::per_minute(FILES_PER_MINUTE),
            misses: Buckets::per_minute(MISSES_PER_MINUTE),
            known: Mutex::default(),
        }
    }
}

impl Files {
    fn known(&self) -> std::sync::MutexGuard<'_, HashSet<RouteKey>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn serves(&self, route: &RouteKey) -> bool {
        self.known().contains(route)
    }

    pub(super) fn admit(&self, client: &ClientKey, now: Duration) -> Result<(), Duration> {
        self.asked.admit(client, now)
    }

    /// A request of a route that serves files, before the plugin runs ([`Self::hit`]).
    pub(super) fn attempt(&self, client: &ClientKey, now: Duration) -> Result<(), Duration> {
        self.misses.admit(client, now)?;
        self.asked
            .admit(client, now)
            .inspect_err(|_| self.hit(client))
    }

    /// The attempt was answered with a file, or the plugin never ran for it.
    pub(super) fn hit(&self, client: &ClientKey) {
        self.misses.give_back(client);
    }

    /// `route` answered with a file.
    pub(super) fn learn(&self, route: RouteKey) {
        self.known().insert(route);
    }

    /// `route` answered with something to look at.
    pub(super) fn forget(&self, route: &RouteKey) {
        self.known().remove(route);
    }
}

/// Marks the host's own answer in place of a plugin that was not started.
#[derive(Debug, Clone, Copy)]
pub(super) struct NeverRan;

pub(super) fn never_ran(response: &Response) -> bool {
    response.extensions().get::<NeverRan>().is_some()
}

fn is_kind_of_file(headers: &HeaderMap) -> bool {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let kind = text(CONTENT_TYPE).unwrap_or_default();
    let is_shown = ["image/", "audio/", "video/", "font/"]
        .iter()
        .any(|family| kind.starts_with(family));
    // What a browser may not keep is made anew each time, like a page.
    is_shown && !text(CACHE_CONTROL).is_some_and(|value| value.contains("no-store"))
}

/// Whether `response` is a picture, sound, film or font that a browser may keep, or says that the
/// one it kept is still good.
pub(super) fn is_file(response: &Response) -> bool {
    matches!(
        response.status(),
        StatusCode::OK | StatusCode::PARTIAL_CONTENT | StatusCode::NOT_MODIFIED
    ) && is_kind_of_file(response.headers())
}

/// What a browser says of the copy it holds, and which part it wants: all the media library hears
/// of a request.
pub(super) fn conditions(asked: &HeaderMap) -> HeaderMap {
    [IF_NONE_MATCH, IF_MODIFIED_SINCE, IF_RANGE, RANGE]
        .into_iter()
        .filter_map(|name| Some((name.clone(), asked.get(name)?.clone())))
        .collect()
}

/// A plugin's own bytes ([`super::raw`]). A file gets a tag made from them, unless the plugin gave
/// it one, and is not sent again to a browser that has it. How long it is kept without asking is
/// for the plugin to say: only it knows whether the address may show something else tomorrow.
pub(super) fn raw(reply: PluginResponse, asked: &HeaderMap) -> Response {
    let tag = format!("\"{}\"", hex::encode(&Sha256::digest(&reply.body)[..16]));
    let mut response = super::raw(reply);
    if response.status() != StatusCode::OK || !is_kind_of_file(response.headers()) {
        return response;
    }
    if !response.headers().contains_key(ETAG)
        && let Ok(tag) = HeaderValue::from_str(&tag)
    {
        response.headers_mut().insert(ETAG, tag);
    }
    let has_it = {
        let tag = response
            .headers()
            .get(ETAG)
            .and_then(|tag| tag.to_str().ok());
        let held = asked
            .get_all(IF_NONE_MATCH)
            .iter()
            .filter_map(|held| held.to_str().ok());
        tag.is_some_and(|tag| {
            held.into_iter()
                .any(|held| corlith_media::etag_matches(held, tag))
        })
    };
    if has_it {
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        *response.body_mut() = Body::empty();
        response.headers_mut().remove(CONTENT_LENGTH);
    }
    response
}
