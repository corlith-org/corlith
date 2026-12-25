//! The imports of `corlith:plugin/visitors`: who may be asked about, and when.

use super::content::now;
use super::{GuestResult, Service, ServiceCheck, check_item_id};
use crate::bindings::corlith::plugin::visitors;
use crate::capability::Capability;
use crate::records::is_name;
use crate::runtime::CallState;
use crate::services::{NewMedia, ServiceError};
use crate::visitors::{
    CardFilter, Consent, FileGrant, GateRule, RedirectRule, ShortLink, SitemapPage, check_gate,
    check_part, check_redirects, check_remember, check_short_path, check_site_file, check_sitemap,
};

/// One import: `|service| body`, behind `$capability`.
macro_rules! import {
    ($state:expr, $import:literal, $capability:expr, |$service:ident| $body:expr) => {
        $state
            .broker
            .service($import, $capability, move |$service| async move { $body })
            .await
    };
}

impl Service {
    /// The rules name settings: only a secret one can be a password.
    fn check_passwords(&self, rules: &[GateRule]) -> ServiceCheck<()> {
        let mut settings = rules
            .iter()
            .filter_map(|rule| rule.password_setting.as_ref());
        match settings.find(|setting| !self.declared.secrets.contains(*setting)) {
            Some(setting) => Err(ServiceError::invalid(format!(
                "`{setting}` is not a `secret` setting of the manifest"
            ))),
            None => Ok(()),
        }
    }
}

impl visitors::Host for CallState {
    async fn upload_info(&mut self, id: String) -> wasmtime::Result<GuestResult<String>> {
        import!(self, "upload-info", Capability::Uploads, |service| {
            check_item_id(&id)?;
            let visitors = &service.services.visitors;
            service.write(&visitors.upload_info(&service.plugin, &id).await?)
        })
    }

    async fn upload_read(
        &mut self,
        id: String,
        offset: u64,
        length: u32,
    ) -> wasmtime::Result<GuestResult<Vec<u8>>> {
        import!(self, "upload-read", Capability::Uploads, |service| {
            check_item_id(&id)?;
            check_part(length)?;
            let visitors = &service.services.visitors;
            let part = visitors
                .upload_read(&service.plugin, &id, offset, length)
                .await?;
            if part.len() > length as usize {
                return Err(ServiceError::unavailable("more than was asked for"));
            }
            Ok(part)
        })
    }

    async fn upload_keep(&mut self, id: String) -> wasmtime::Result<GuestResult<()>> {
        import!(self, "upload-keep", Capability::Uploads, |service| {
            check_item_id(&id)?;
            service
                .services
                .visitors
                .upload_keep(&service.plugin, &id)
                .await
        })
    }

    async fn upload_delete(&mut self, id: String) -> wasmtime::Result<GuestResult<bool>> {
        import!(self, "upload-delete", Capability::Uploads, |service| {
            check_item_id(&id)?;
            service
                .services
                .visitors
                .upload_delete(&service.plugin, &id)
                .await
        })
    }

    async fn upload_promote(
        &mut self,
        id: String,
        file: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        import!(self, "upload-promote", Capability::Uploads, |service| {
            service.needs(Capability::MediaWrite)?;
            check_item_id(&id)?;
            let file: NewMedia = service.read("the file", &file)?;
            file.check_words()?;
            let visitors = &service.services.visitors;
            service.write(&visitors.upload_promote(&service.plugin, &id, file).await?)
        })
    }

    async fn client_signals(&mut self) -> wasmtime::Result<GuestResult<String>> {
        import!(
            self,
            "client-signals",
            Capability::ClientSignals,
            |service| {
                let visitors = &service.services.visitors;
                let signals = visitors
                    .client_signals(&service.plugin, service.visitor()?)
                    .await?;
                service.write(&signals)
            }
        )
    }

    async fn client_listed(&mut self, setting: String) -> wasmtime::Result<GuestResult<bool>> {
        import!(
            self,
            "client-listed",
            Capability::ClientSignals,
            |service| {
                // Ranges of the plugin's own choice would tell it the address, halving them.
                if !service.declared.lists.contains(&setting) {
                    return Err(ServiceError::invalid(
                        "not a `list` or `text` setting of the manifest",
                    ));
                }
                let visitors = &service.services.visitors;
                visitors
                    .client_listed(&service.plugin, service.visitor()?, &setting)
                    .await
            }
        )
    }

    async fn client_address(&mut self) -> wasmtime::Result<GuestResult<String>> {
        import!(
            self,
            "client-address",
            Capability::ClientAddress,
            |service| {
                let visitors = &service.services.visitors;
                visitors
                    .client_address(&service.plugin, service.visitor()?)
                    .await
            }
        )
    }

    async fn visitor_contact(&mut self) -> wasmtime::Result<GuestResult<Option<String>>> {
        import!(
            self,
            "visitor-contact",
            Capability::VisitorContact,
            |service| {
                let Some(account) = &service.visitor()?.account else {
                    return Ok(None);
                };
                let visitors = &service.services.visitors;
                let contact = visitors.contact(&service.plugin, account).await?;
                contact.map(|contact| service.write(&contact)).transpose()
            }
        )
    }

    async fn account_name(
        &mut self,
        account: String,
        reader: Option<String>,
    ) -> wasmtime::Result<GuestResult<Option<String>>> {
        import!(self, "account-name", Capability::AccountsAsk, |service| {
            check_item_id(&account)?;
            let reader = match (&service.origin.scope, reader) {
                (Some(scope), None) => scope.account.clone(),
                (None, Some(reader)) if service.origin.job => {
                    check_item_id(&reader)?;
                    Some(reader)
                }
                _ => {
                    return Err(ServiceError::denied(
                        "for the visitor of a request, or in a job for a named reader",
                    ));
                }
            };
            let Some(reader) = reader else {
                return Ok(None);
            };
            let visitors = &service.services.visitors;
            visitors
                .account_name(&service.plugin, &account, &reader)
                .await
        })
    }

    async fn guest_id(&mut self, create: bool) -> wasmtime::Result<GuestResult<Option<String>>> {
        import!(self, "guest-id", Capability::VisitorGuest, |service| {
            let scope = if create {
                service.changing_visitor()?
            } else {
                service.visitor()?
            };
            let whose = service
                .declared
                .guest_scope
                .as_ref()
                .unwrap_or(&service.plugin);
            let visitors = &service.services.visitors;
            visitors.guest(&service.plugin, whose, scope, create).await
        })
    }

    async fn remember(&mut self, key: String, days: u32) -> wasmtime::Result<GuestResult<()>> {
        import!(self, "remember", Capability::VisitorReturning, |service| {
            check_remember(&key, days)?;
            let scope = service.changing_visitor()?;
            let visitors = &service.services.visitors;
            visitors.remember(&service.plugin, scope, &key, days).await
        })
    }

    async fn remembered(&mut self, key: String) -> wasmtime::Result<GuestResult<bool>> {
        import!(
            self,
            "remembered",
            Capability::VisitorReturning,
            |service| {
                if !is_name(&key) {
                    return Err(ServiceError::invalid("what is remembered has a name"));
                }
                let visitors = &service.services.visitors;
                visitors
                    .remembered(&service.plugin, service.visitor()?, &key)
                    .await
            }
        )
    }

    async fn file_grant(&mut self, grant: String) -> wasmtime::Result<GuestResult<String>> {
        import!(self, "file-grant", Capability::FilesGrant, |service| {
            service.needs(Capability::MediaRead)?;
            let grant: FileGrant = service.read("the grant", &grant)?;
            grant.check(now())?;
            let visitors = &service.services.visitors;
            service.write(&visitors.grant_file(&service.plugin, grant).await?)
        })
    }

    async fn file_revoke(&mut self, id: String) -> wasmtime::Result<GuestResult<bool>> {
        import!(self, "file-revoke", Capability::FilesGrant, |service| {
            check_item_id(&id)?;
            service
                .services
                .visitors
                .revoke_file(&service.plugin, &id)
                .await
        })
    }

    async fn consent_get(&mut self) -> wasmtime::Result<GuestResult<String>> {
        import!(self, "consent-get", None, |service| {
            let visitors = &service.services.visitors;
            service.write(
                &visitors
                    .consent(&service.plugin, service.visitor()?)
                    .await?,
            )
        })
    }

    async fn consent_set(&mut self, choices: String) -> wasmtime::Result<GuestResult<()>> {
        import!(self, "consent-set", Capability::Consent, |service| {
            let choices: Consent = service.read("the choices", &choices)?;
            let Some(choices) = choices else {
                return Err(ServiceError::invalid(
                    "a choice says yes or no to something",
                ));
            };
            let scope = service.changing_visitor()?;
            let visitors = &service.services.visitors;
            visitors.set_consent(&service.plugin, scope, choices).await
        })
    }

    async fn gate_set(&mut self, rules: String) -> wasmtime::Result<GuestResult<()>> {
        import!(self, "gate-set", Capability::SiteGate, |service| {
            service.administering()?;
            let rules: Vec<GateRule> = service.read("the rules", &rules)?;
            check_gate(&rules, &crate::manifest::mount_for(&service.plugin))?;
            service.check_passwords(&rules)?;
            service
                .services
                .visitors
                .set_gate(&service.plugin, rules)
                .await
        })
    }

    async fn redirect_rules_set(&mut self, rules: String) -> wasmtime::Result<GuestResult<()>> {
        import!(
            self,
            "redirect-rules-set",
            Capability::RedirectsRules,
            |service| {
                service.administering()?;
                let rules: Vec<RedirectRule> = service.read("the rules", &rules)?;
                check_redirects(&rules)?;
                service
                    .services
                    .visitors
                    .set_redirects(&service.plugin, rules)
                    .await
            }
        )
    }

    async fn short_link_set(&mut self, link: String) -> wasmtime::Result<GuestResult<()>> {
        import!(self, "short-link-set", Capability::LinksShort, |service| {
            service.administrator()?;
            let link: ShortLink = service.read("the link", &link)?;
            link.check()?;
            service
                .services
                .visitors
                .set_short_link(&service.plugin, link)
                .await
        })
    }

    async fn short_link_remove(&mut self, path: String) -> wasmtime::Result<GuestResult<bool>> {
        import!(
            self,
            "short-link-remove",
            Capability::LinksShort,
            |service| {
                service.administrator()?;
                check_short_path(&path)?;
                service
                    .services
                    .visitors
                    .remove_short_link(&service.plugin, &path)
                    .await
            }
        )
    }

    async fn site_file_set(
        &mut self,
        name: String,
        text: String,
    ) -> wasmtime::Result<GuestResult<()>> {
        import!(self, "site-file-set", Capability::SiteFiles, |service| {
            service.administering()?;
            // Taking a file away is no text of its own.
            if text.is_empty() {
                check_site_file(&name, "00000000")?;
            } else {
                check_site_file(&name, &text)?;
            }
            service
                .services
                .visitors
                .set_site_file(&service.plugin, &name, &text)
                .await
        })
    }

    async fn sitemap_set(&mut self, pages: String) -> wasmtime::Result<GuestResult<()>> {
        import!(self, "sitemap-set", Capability::SitemapPages, |service| {
            service.administering()?;
            let pages: Vec<SitemapPage> = service.read("the pages", &pages)?;
            check_sitemap(&pages)?;
            let visitors = &service.services.visitors;
            visitors.set_sitemap(&service.plugin, pages).await
        })
    }

    async fn cards_visible(&mut self, filter: String) -> wasmtime::Result<GuestResult<String>> {
        import!(self, "cards-visible", Capability::CardsVisible, |service| {
            let scope = service.visitor()?;
            let filter: CardFilter = service.read("the filter", &filter)?;
            filter.check()?;
            let visitors = &service.services.visitors;
            service.write(&visitors.cards(&service.plugin, scope, filter).await?)
        })
    }
}
