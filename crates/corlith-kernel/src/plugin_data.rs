//! What plugins read of visits, and the media library, content metadata and accounts as they
//! reach them (interface 0.3).
//!
//! [`DataService`] says what the broker has checked before a call arrives and what an
//! implementation owes: [`crate::plugin_media`], [`crate::plugin_meta`] and, for visits,
//! [`crate::plugin_visits`]. Roles with an end are the authority gate's
//! ([`crate::governance`]). Linking accounts is not offered: that call answers `unavailable`.

use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use corlith_core::Identifier;
use corlith_plugin::services::{
    MediaItem, MediaPage, MediaPatch, MediaQuery, Meta, MetaPatch, NewMedia,
};
use corlith_plugin::{DataService, MediaReach, ServiceResult};

use crate::context::AppContext;
use crate::host::Site;

/// The service behind `media-*`, `meta-*` and `account-*`.
pub(crate) fn service(site: Site) -> Arc<dyn DataService> {
    Arc::new(Data { site })
}

struct Data {
    site: Site,
}

#[async_trait]
impl DataService for Data {
    async fn media_get(
        &self,
        plugin: &Identifier,
        id: &str,
        reach: MediaReach,
    ) -> ServiceResult<Option<MediaItem>> {
        crate::plugin_media::get(&self.site.context()?, plugin, id, reach).await
    }

    async fn media_query(
        &self,
        plugin: &Identifier,
        query: MediaQuery,
        reach: MediaReach,
    ) -> ServiceResult<MediaPage> {
        crate::plugin_media::query(&self.site.context()?, plugin, &query, reach).await
    }

    async fn media_save(
        &self,
        plugin: &Identifier,
        file: NewMedia,
        bytes: Vec<u8>,
    ) -> ServiceResult<MediaItem> {
        crate::plugin_media::save(&self.site.context()?, plugin, file, bytes, None).await
    }

    async fn media_update(
        &self,
        plugin: &Identifier,
        id: &str,
        patch: MediaPatch,
        reach: MediaReach,
    ) -> ServiceResult<MediaItem> {
        crate::plugin_media::update(&self.site.context()?, plugin, id, patch, reach).await
    }

    async fn meta_get(
        &self,
        _plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
    ) -> ServiceResult<Option<Meta>> {
        crate::plugin_meta::get(&self.site.context()?, entity_type, id).await
    }

    async fn meta_set(
        &self,
        plugin: &Identifier,
        entity_type: &Identifier,
        id: &str,
        patch: MetaPatch,
    ) -> ServiceResult<Meta> {
        crate::plugin_meta::set(&self.site.context()?, plugin, entity_type, id, patch).await
    }

    async fn account_grant(
        &self,
        plugin: &Identifier,
        account: &str,
        role: &str,
        until: &str,
    ) -> ServiceResult<()> {
        crate::governance::loans::lend(&self.site.context()?, plugin, account, role, until).await
    }

    async fn account_revoke(
        &self,
        plugin: &Identifier,
        account: &str,
        role: &str,
    ) -> ServiceResult<bool> {
        crate::governance::loans::take_back(&self.site.context()?, plugin, account, role).await
    }
}

/// Sees every request of the site's own routes and its answer, inside the session: where the
/// page views of `page.viewed` are counted ([`crate::plugin_visits`]), and addresses nothing
/// answers ([`crate::plugin_events`]). It changes neither.
pub(crate) async fn observe(
    State(ctx): State<AppContext>,
    request: Request,
    next: Next,
) -> Response {
    crate::plugin_events::observe(ctx, request, next).await
}
