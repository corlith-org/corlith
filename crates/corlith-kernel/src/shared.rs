//! The shared props of every page (docs/PAGES.md): `site`, `auth`, `menu`, passed
//! through the `page.props` filter. (`errors` and `old` are added by the HTTP layer.)

use async_trait::async_trait;
use axum::http::request::Parts;
use corlith_auth::Principal;
use corlith_core::Result;
use corlith_http::SharedProps;
use serde_json::{Map, Value, json};

use crate::context::AppContext;
use crate::principal;

/// Filter run on the shared props of every page. Payload: the shared props object.
/// Handlers may add keys; `site`, `auth` and `menu` are always the kernel's own values,
/// `errors`, `old` and `flash` belong to the HTTP layer and are dropped from what handlers
/// return, and a failing handler is skipped.
pub const HOOK_PAGE_PROPS: &str = "page.props";

/// Keys handlers cannot replace.
const CORE_KEYS: [&str; 3] = ["site", "auth", "menu"];
/// Keys the HTTP layer fills in after the shared props (validation errors, old input,
/// flash). It only adds its own value when the key is absent, so a handler supplying one
/// would shadow the real value: handlers can never supply them.
pub const FRAMEWORK_KEYS: [&str; 3] = ["errors", "old", "flash"];

/// Every key the shared props and the HTTP layer own: no page may set one either (enforced
/// by the HTTP layer, [`SharedProps::owned_keys`]; tenth review A17).
pub const OWNED_KEYS: [&str; 6] = ["site", "auth", "menu", "errors", "old", "flash"];

/// Page-contract keys (docs/PAGES.md) that the public pages' shared components read and
/// that some pages omit (`Error` has no `layout`): a `page.props` handler supplying one would
/// fill it in on those pages — navigation on the error pages, markup where a page sends
/// none (tenth review A17). Handlers may add other keys only.
pub const PAGE_CONTRACT_KEYS: [&str; 8] = [
    "layout",
    "formatted",
    "teasers",
    "urls",
    "media",
    "markup",
    "display",
    "displays",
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
        let principal = principal::resolve(&self.ctx, parts).await?;
        let site = self.ctx.site().await?;
        let mut core = Map::new();
        core.insert("site".to_owned(), json!({ "name": site.name }));
        core.insert("menu".to_owned(), json!(self.ctx.menu.tree(&principal)));
        // Handlers only add props: they are not shown who the visitor is (`auth` is added
        // after them, like every core key).
        let filtered = self
            .ctx
            .hooks
            .filter(HOOK_PAGE_PROPS, Value::Object(core.clone()))
            .await;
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
        Ok(props)
    }

    fn owned_keys(&self) -> &'static [&'static str] {
        &OWNED_KEYS
    }
}
