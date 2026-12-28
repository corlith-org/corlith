//! The shared props of every page (docs/PAGES.md): `site`, `auth`, `menu`, passed
//! through the `page.props` filter. (`errors` and `old` are added by the HTTP layer.)

use std::time::Duration;

use async_trait::async_trait;
use axum::http::request::Parts;
use corlith_auth::Principal;
use corlith_core::Result;
use corlith_http::{Props, SharedProps};
use serde_json::{Map, Value, json};

use crate::boxed::Boxed;
use crate::context::AppContext;
use crate::principal;

/// Filter run on the shared props of every page. Payload: the shared props object.
/// Handlers may add keys; `site`, `auth` and `menu` are always the kernel's own values,
/// `errors`, `old` and `flash` belong to the HTTP layer and are dropped from what handlers
/// return, and a failing handler is skipped.
pub const HOOK_PAGE_PROPS: &str = "page.props";

/// Keys handlers cannot replace.
const CORE_KEYS: [&str; 4] = ["site", "auth", "menu", "language"];
/// Keys the HTTP layer fills in after the shared props (validation errors, old input,
/// flash). It only adds its own value when the key is absent, so a handler supplying one
/// would shadow the real value: handlers can never supply them.
pub const FRAMEWORK_KEYS: [&str; 3] = ["errors", "old", "flash"];

/// Every key the shared props and the HTTP layer own: no page may set one either (enforced
/// by the HTTP layer, [`SharedProps::owned_keys`]; tenth review A17).
pub const OWNED_KEYS: [&str; 8] = [
    "site", "auth", "menu", "language", "errors", "old", "flash", "theme",
];

/// Page-contract keys (docs/PAGES.md) that the public pages' shared components read and
/// that some pages omit (`Error` has no `layout`): a `page.props` handler supplying one would
/// fill it in on those pages — navigation on the error pages, markup where a page sends
/// none (tenth review A17). Handlers may add other keys only.
pub const PAGE_CONTRACT_KEYS: [&str; 9] = [
    "layout",
    "formatted",
    "teasers",
    "urls",
    "media",
    "markup",
    "display",
    "displays",
    "page_styles",
];

/// The `auth` shared prop for `principal`. `permissions` is empty for admins.
pub fn auth_prop(principal: &Principal) -> Value {
    let permissions: Vec<&String> = if principal.is_admin {
        Vec::new()
    } else {
        principal.permissions.iter().collect()
    };
    json!({
        "user": principal.user,
        "roles": principal.roles,
        "permissions": permissions,
        "is_admin": principal.is_admin,
    })
}

/// The `language` shared prop: the language the page is in (`code`, `name`, `dir`, what
/// chose it) and the enabled languages (for the admin's choice of language).
pub async fn language_prop(ctx: &AppContext, parts: &Parts) -> Result<Value> {
    let language = parts
        .extensions
        .get::<crate::language::RequestLanguage>()
        .cloned()
        .unwrap_or_default();
    let settings = ctx.languages.settings().await?;
    let enabled: Vec<Value> = settings
        .enabled()
        .map(|language| {
            json!({
                "code": language.code,
                "name": language.name,
                "dir": language.direction.as_str(),
            })
        })
        .collect();
    Ok(json!({
        "code": language.code,
        "name": language.name,
        "dir": language.direction.as_str(),
        "source": language.source,
        "default": settings.default,
        "enabled": enabled,
    }))
}

/// [`SharedProps`] backed by the application context.
#[derive(Debug, Clone)]
pub struct KernelSharedProps {
    ctx: AppContext,
}

impl KernelSharedProps {
    pub fn new(ctx: AppContext) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl SharedProps for KernelSharedProps {
    async fn shared(&self, parts: &Parts) -> Result<Map<String, Value>> {
        crate::plugin_visitors::around(&self.ctx, parts, self.build(parts, None)).await
    }

    async fn shared_for(&self, parts: &Parts, component: &str) -> Result<Map<String, Value>> {
        let props = self.build(parts, Some(component));
        crate::plugin_visitors::around(&self.ctx, parts, props).await
    }

    fn owned_keys(&self) -> &'static [&'static str] {
        &OWNED_KEYS
    }

    /// `page_styles`, the sheets of the designs a public page shows, from everything it shows.
    fn derived(&self, component: &str, props: &Props) -> Map<String, Value> {
        // Never on a page that takes credentials: no design may restyle its form.
        let styled = corlith_theme::PageKind::of_component(component)
            .is_some_and(corlith_theme::PageKind::design_styles);
        styled
            .then(|| crate::design::serve::page_styles_of(|key| props.get(key)))
            .flatten()
            .map(|styles| Map::from_iter([("page_styles".to_owned(), styles)]))
            .unwrap_or_default()
    }

    /// Decided by who is asked, not by what the page lists: every page says in `auth` and `menu`
    /// who is signed in, an error page and an empty front page too, and a partial answer leaves
    /// out what it does not renew (fifty-second review AS3, fifty-fifth review AV2, AV3). The
    /// principal is the one the shared props were built for (cached with the request): no query.
    async fn signed_in(&self, parts: &Parts) -> Result<bool> {
        Ok(principal::resolve(&self.ctx, parts)
            .await?
            .is_authenticated())
    }
}

impl KernelSharedProps {
    /// The shared props of a page of `component` (when known).
    ///
    /// Boxed ([`corlith_core::boxed`]).
    fn build<'a>(
        &'a self,
        parts: &'a Parts,
        component: Option<&'a str>,
    ) -> Boxed<'a, Result<Map<String, Value>>> {
        Box::pin(self.build_now(parts, component))
    }

    async fn build_now(
        &self,
        parts: &Parts,
        component: Option<&str>,
    ) -> Result<Map<String, Value>> {
        let principal = principal::resolve(&self.ctx, parts).await?;
        let site = self.ctx.site_shown().await?;
        let mut core = Map::new();
        let mut shown = json!({ "name": site.name });
        // Said only when the site hides them; the page then draws no account link for a
        // visitor. Shared props are built for every response, never cached with a page.
        if !site.visitor_account_links {
            shown["account_links"] = Value::Bool(false);
        }
        // The icon of the browser tab, while its file is there and public.
        if let Some(icon) = site.icon {
            match self
                .ctx
                .themes
                .public_picture(&self.ctx.media, &icon.to_string())
                .await
            {
                Ok(picture) => {
                    if let Some(url) = picture.get("url") {
                        shown["icon"] = url.clone();
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "the site's icon could not be read; none is shown");
                }
            }
        }
        // Every page of the administration says so (`crate::preview`).
        if let Some(name) = &self.ctx.settings.preview.name {
            shown["preview"] = Value::String(name.clone());
        }
        // Said once somebody chose it: every page then shows times on this clock.
        if let Some(zone) = crate::editorial::chosen_zone(&self.ctx).await? {
            shown["time_zone"] = Value::String(zone);
        }
        core.insert("site".to_owned(), shown);
        core.insert("menu".to_owned(), json!(self.ctx.menu.tree(&principal)));
        core.insert(
            "language".to_owned(),
            language_prop(&self.ctx, parts).await?,
        );
        // Handlers only add props: they are not shown who the visitor is (`auth` is added
        // after them, like every core key). A closed bus has lost them: an error, never a page
        // without what they add (forty-seventh review AN1).
        let filtered = self
            .ctx
            .hooks
            .filter_checked(HOOK_PAGE_PROPS, Value::Object(core.clone()))
            .await?;
        core.insert("auth".to_owned(), auth_prop(&principal));
        let mut props = match filtered {
            Value::Object(props) => props,
            other => {
                tracing::warn!(returned = %other, "{HOOK_PAGE_PROPS} handlers returned a non-object; ignored");
                Map::new()
            }
        };
        for key in FRAMEWORK_KEYS.iter().chain(&PAGE_CONTRACT_KEYS) {
            if props.remove(*key).is_some() {
                tracing::warn!(
                    key,
                    "{HOOK_PAGE_PROPS} handlers may not set `{key}`; dropped"
                );
            }
        }
        for key in CORE_KEYS {
            if let Some(value) = core.remove(key) {
                props.insert(key.to_owned(), value);
            }
        }
        // The theme of every page but the admin's: the site's, or this session's preview
        // (only the kernel decides it; handlers never see or set it).
        // The address as asked for, without a language's URL prefix (`/fr/admin` is the admin).
        let path = crate::language::resolve::page_path(parts);
        let public_page = parts
            .extensions
            .get::<crate::plugin_public::PublicPage>()
            .is_some();
        if public_page || crate::themes::themed_path(&path) {
            let measured = path.clone();
            // Both boxed: every page waits for this, and they are deep (the compiler's depth limit).
            let mut theme = Box::pin(crate::themes::prop(&self.ctx, parts, &principal)).await;
            // Sign-in and error pages have no `layout`: their zones' pieces come with the theme.
            if let Some(kind) = component
                .and_then(corlith_theme::PageKind::of_component)
                .filter(|kind| {
                    matches!(
                        kind,
                        corlith_theme::PageKind::Account | corlith_theme::PageKind::Error
                    )
                })
                && let Value::Object(theme) = &mut theme
            {
                let path = path.to_lowercase();
                let language = parts
                    .extensions
                    .get::<crate::language::RequestLanguage>()
                    .cloned()
                    .unwrap_or_default();
                let page =
                    crate::themes::placements::page_context(&path, kind, None, &language.code);
                theme.insert(
                    "pieces".to_owned(),
                    Box::pin(crate::themes::placements::pieces(
                        &self.ctx, &principal, &page,
                    ))
                    .await,
                );
            }
            if let Some(measures) =
                crate::plugin_events::measures(&self.ctx, &principal, &measured).await
                && let Value::Object(theme) = &mut theme
            {
                theme.insert("measures".to_owned(), measures);
            }
            props.insert("theme".to_owned(), theme);
            // The way to the pages packages have for this person. Said with who they are, which
            // no handler sees.
            let way = crate::plugin_public::account::way(&self.ctx, &principal);
            if let Some(way) = Box::pin(way).await?
                && let Some(Value::Object(auth)) = props.get_mut("auth")
            {
                auth.insert("account".to_owned(), Value::String(way));
            }
        } else {
            props.remove("theme");
            // The administration's: its menu is in groups, and leads to the plugins' pages too. Read
            // from what runs at this moment, for this person; no plugin is asked, and handlers do
            // not see it.
            let manager = self.ctx.plugins.manager();
            let pages = manager.main_pages();
            // Not waited for: while a plugin is being installed or changed, every id is shown.
            let installed = tokio::time::timeout(Duration::ZERO, manager.ever_installed());
            let installed = installed.await.ok();
            let menu = self
                .ctx
                .menu
                .grouped_beside(&principal, pages, installed.as_ref());
            props.insert("menu".to_owned(), json!(menu));
        }
        Ok(props)
    }
}
