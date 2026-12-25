//! The imports of `corlith:plugin/content`: whose name a call works in, and what of it needs a
//! capability of its own.

use std::collections::BTreeSet;
use std::sync::Arc;

use corlith_core::Identifier;

use super::{GuestResult, Service, ServiceCheck, check_item_id, entity_capability, service_type};
use crate::bindings::corlith::plugin::content;
use crate::capability::Capability;
use crate::content::{
    ItemOptions, ItemQuery, ItemRef, ItemSave, MAX_PREVIEW_DAYS, Order, Translation, check_items,
    check_until,
};
use crate::host_services::AskedItem;
use crate::runtime::CallState;
use crate::scope::Acting;
use crate::services::{NewMedia, ServiceError};

/// Seconds since 1970, for what must lie ahead.
pub(super) fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
    })
}

impl Service {
    pub(super) fn needs(&self, capability: Capability) -> ServiceCheck<()> {
        if self.granted.contains(&capability) {
            Ok(())
        } else {
            Err(ServiceError::denied(format!(
                "requires the `{capability}` capability"
            )))
        }
    }

    /// The person signed in, whose request this is.
    pub(super) fn person(&self, change: bool) -> ServiceCheck<Acting> {
        let scope = if change {
            self.changing_visitor()?
        } else {
            self.visitor()?
        };
        match &scope.account {
            Some(account) => Ok(Acting::Person {
                account: account.clone(),
                scope: Arc::clone(scope),
            }),
            None => Err(ServiceError::denied("nobody is signed in")),
        }
    }

    fn acting(&self, as_visitor: bool, change: bool) -> ServiceCheck<Acting> {
        if as_visitor {
            self.person(change)
        } else {
            Ok(Acting::Package)
        }
    }

    /// In whose name items of `kind` are read: with `content:visible` the visitor's, always
    /// unless the package may read every item of the type and did not ask for the visitor's.
    fn reading(&self, kind: &Identifier, as_visitor: bool) -> ServiceCheck<Acting> {
        let everything = Capability::EntityRead(kind.clone());
        let visible =
            shown_to_visitors(kind.as_str()) && self.granted.contains(&Capability::ContentVisible);
        if !visible || (!as_visitor && self.granted.contains(&everything)) {
            return self.acting(as_visitor, false);
        }
        if self.origin.entity_hook {
            return Err(ServiceError::denied(
                "not from a hook on entities: what a visitor may see is decided there",
            ));
        }
        let scope = self.origin.scope.as_ref();
        Ok(Acting::Visitor {
            account: scope.and_then(|scope| scope.account.clone()),
        })
    }
}

/// The entity types `content:visible` is about.
fn shown_to_visitors(entity_type: &str) -> bool {
    matches!(entity_type, "content" | "term")
}

/// What reading items of `entity_type` needs of a package that holds `granted`.
fn read_capability(granted: &BTreeSet<Capability>, entity_type: &str) -> GuestResult<Capability> {
    let everything = entity_capability(true, entity_type)?;
    let visible = Capability::ContentVisible;
    let by_visitor = !granted.contains(&everything)
        && shown_to_visitors(entity_type)
        && granted.contains(&visible);
    Ok(if by_visitor { visible } else { everything })
}

/// An import on items of one entity type: the capability is on the type.
macro_rules! on_type {
    ($state:expr, $import:literal, read = true, $entity_type:expr, |$service:ident, $kind:ident| $body:expr) => {
        on_type!(
            $state,
            $import,
            read_capability(&$state.broker.granted, &$entity_type),
            $entity_type,
            |$service, $kind| $body
        )
    };
    ($state:expr, $import:literal, read = false, $entity_type:expr, |$service:ident, $kind:ident| $body:expr) => {
        on_type!(
            $state,
            $import,
            entity_capability(false, &$entity_type),
            $entity_type,
            |$service, $kind| $body
        )
    };
    ($state:expr, $import:literal, $needs:expr, $entity_type:expr, |$service:ident, $kind:ident| $body:expr) => {
        match $needs {
            Err(error) => Ok(Err(error)),
            Ok(capability) => {
                $state
                    .broker
                    .service($import, capability, move |$service| async move {
                        let $kind: Identifier = service_type(&$entity_type)?;
                        $body
                    })
                    .await
            }
        }
    };
}

impl content::Host for CallState {
    async fn site_info(&mut self) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service("site-info", None, move |service| async move {
                let content = &service.services.content;
                service.write(&content.site_info(&service.plugin).await?)
            })
            .await
    }

    async fn content_get(
        &mut self,
        entity_type: String,
        id: String,
        options: String,
    ) -> wasmtime::Result<GuestResult<Option<String>>> {
        on_type!(
            self,
            "content-get",
            read = true,
            entity_type,
            |service, kind| {
                check_item_id(&id)?;
                let options: ItemOptions = service.read("the options", &options)?;
                let acting = service.reading(&kind, options.as_visitor)?;
                let content = &service.services.content;
                let item = content.get(&service.plugin, &acting, &kind, &id).await?;
                item.map(|item| service.write(&item)).transpose()
            }
        )
    }

    async fn content_at(
        &mut self,
        entity_type: String,
        path: String,
        options: String,
    ) -> wasmtime::Result<GuestResult<Option<String>>> {
        on_type!(
            self,
            "content-at",
            read = true,
            entity_type,
            |service, kind| {
                crate::content::check_item_path(&path)?;
                let options: ItemOptions = service.read("the options", &options)?;
                let acting = service.reading(&kind, options.as_visitor)?;
                let content = &service.services.content;
                // Where nothing is and where something hidden is: the answer is the same.
                let found = content.locate(&service.plugin, &acting, &kind, &path);
                let Some(id) = found.await? else {
                    return Ok(None);
                };
                let item = content.get(&service.plugin, &acting, &kind, &id).await?;
                item.map(|item| service.write(&item)).transpose()
            }
        )
    }

    async fn content_query(
        &mut self,
        entity_type: String,
        query: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        on_type!(
            self,
            "content-query",
            read = true,
            entity_type,
            |service, kind| {
                let query: ItemQuery = service.read("the query", &query)?;
                query.check()?;
                let acting = service.reading(&kind, query.as_visitor)?;
                let content = &service.services.content;
                service.write(
                    &content
                        .query(&service.plugin, &acting, &kind, query)
                        .await?,
                )
            }
        )
    }

    async fn content_save(
        &mut self,
        entity_type: String,
        item: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        on_type!(
            self,
            "content-save",
            read = false,
            entity_type,
            |service, kind| {
                let item: ItemSave = service.read("the item", &item)?;
                item.check()?;
                if item.sets_dates() {
                    service.needs(Capability::ContentDates)?;
                }
                let acting = service.acting(item.as_visitor, true)?;
                let content = &service.services.content;
                service.write(&content.save(&service.plugin, &acting, &kind, item).await?)
            }
        )
    }

    async fn content_delete(
        &mut self,
        entity_type: String,
        id: String,
        options: String,
    ) -> wasmtime::Result<GuestResult<()>> {
        on_type!(
            self,
            "content-delete",
            read = false,
            entity_type,
            |service, kind| {
                check_item_id(&id)?;
                let options: ItemOptions = service.read("the options", &options)?;
                let acting = service.acting(options.as_visitor, true)?;
                let content = &service.services.content;
                content.delete(&service.plugin, &acting, &kind, &id).await
            }
        )
    }

    async fn translation_save(
        &mut self,
        entity_type: String,
        id: String,
        translation: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        on_type!(
            self,
            "translation-save",
            read = false,
            entity_type,
            |service, kind| {
                check_item_id(&id)?;
                let translation: Translation = service.read("the translation", &translation)?;
                translation.check()?;
                if translation.publish {
                    service.needs(Capability::TranslationsPublish)?;
                }
                let acting = service.acting(translation.as_visitor, true)?;
                let content = &service.services.content;
                let written = content
                    .translate(&service.plugin, &acting, &kind, &id, translation)
                    .await?;
                service.write(&written)
            }
        )
    }

    async fn order_set(
        &mut self,
        entity_type: String,
        order: String,
    ) -> wasmtime::Result<GuestResult<()>> {
        on_type!(
            self,
            "order-set",
            read = false,
            entity_type,
            |service, kind| {
                let order: Order = service.read("the order", &order)?;
                order.check()?;
                let acting = service.acting(order.as_visitor, true)?;
                let content = &service.services.content;
                content
                    .set_order(&service.plugin, &acting, &kind, order)
                    .await
            }
        )
    }

    async fn preview_link(
        &mut self,
        entity_type: String,
        id: String,
        until: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "preview-link",
                Capability::ContentPreview,
                move |service| async move {
                    let kind = service_type(&entity_type)?;
                    check_item_id(&id)?;
                    check_until("the end", &until, now(), MAX_PREVIEW_DAYS)?;
                    let content = &service.services.content;
                    let link = content
                        .preview_link(&service.plugin, &kind, &id, &until)
                        .await?;
                    service.write(&link)
                },
            )
            .await
    }

    async fn preview_withdraw(&mut self, id: String) -> wasmtime::Result<GuestResult<bool>> {
        self.broker
            .service(
                "preview-withdraw",
                Capability::ContentPreview,
                move |service| async move {
                    check_item_id(&id)?;
                    let content = &service.services.content;
                    content.withdraw_preview(&service.plugin, &id).await
                },
            )
            .await
    }

    async fn can_view(&mut self, items: String) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service("can-view", None, move |service| async move {
                let scope = service.visitor()?;
                let items: Vec<ItemRef> = service.read("the items", &items)?;
                check_items(&items)?;
                for item in &items {
                    service_type(&item.entity_type)?;
                }
                let asked = items.len();
                let content = &service.services.content;
                let may = content.can_view(&service.plugin, scope, items).await?;
                if may.len() != asked {
                    return Err(ServiceError::unavailable("not one answer per item"));
                }
                service.write(&may)
            })
            .await
    }

    async fn account_sees(
        &mut self,
        account: String,
        items: String,
        latest: bool,
    ) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "account-sees",
                Capability::AccountsAsk,
                move |service| async move {
                    if !service.origin.job {
                        return Err(ServiceError::denied(
                            "only from a job: no visitor learns what somebody else may see",
                        ));
                    }
                    check_item_id(&account)?;
                    let items: Vec<ItemRef> = service.read("the items", &items)?;
                    check_items(&items)?;
                    // Nothing is told of an item the package could not read itself.
                    let mut asked = Vec::with_capacity(items.len());
                    for item in items {
                        let kind = service_type(&item.entity_type)?;
                        let everything = Capability::EntityRead(kind);
                        let published = !service.granted.contains(&everything);
                        if published && (latest || !shown_to_visitors(&item.entity_type)) {
                            service.needs(everything)?;
                        } else if published {
                            service.needs(Capability::ContentVisible)?;
                        }
                        asked.push(AskedItem { item, published });
                    }
                    let number = asked.len();
                    let content = &service.services.content;
                    let may = content
                        .account_sees(&service.plugin, &account, asked, latest)
                        .await?;
                    if may.len() != number {
                        return Err(ServiceError::unavailable("not one answer per item"));
                    }
                    service.write(&may)
                },
            )
            .await
    }

    async fn visitor_media_save(
        &mut self,
        file: String,
        bytes: Vec<u8>,
    ) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "visitor-media-save",
                Capability::MediaWrite,
                move |service| async move {
                    let file: NewMedia = service.read("the file", &file)?;
                    file.check(&bytes)?;
                    let acting = service.person(true)?;
                    let content = &service.services.content;
                    let saved = content
                        .save_media(&service.plugin, &acting, file, bytes)
                        .await?;
                    service.write(&saved)
                },
            )
            .await
    }

    async fn page_snapshot(
        &mut self,
        entity_type: String,
        id: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service(
                "page-snapshot",
                Capability::PageInspect,
                move |service| async move {
                    if !service.origin.job {
                        return Err(ServiceError::denied("only a job reads finished pages"));
                    }
                    let kind = service_type(&entity_type)?;
                    check_item_id(&id)?;
                    let content = &service.services.content;
                    service.write(&content.snapshot(&service.plugin, &kind, &id).await?)
                },
            )
            .await
    }
}
