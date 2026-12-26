//! `Site/Account` at `/account`: a signed-in person's own area of the site, with the way to their
//! address and the pages packages have for them. Never stored by any cache.

use axum::extract::State;
use axum::response::Response;
use corlith_core::{Error, Text, msg};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::paths::{self, LayoutPage};
use corlith_kernel::plugin_public::account;
use corlith_kernel::{AppContext, Principal};
use serde_json::Value;

pub use corlith_kernel::plugin_public::account::PATH;

/// Whoever is not signed in is sent to do so and comes back here.
pub async fn page(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    if !principal.is_authenticated() {
        return Err(Error::Unauthenticated.into());
    }
    let pages = account::pages(&ctx, &principal).await?;
    let title = Text::from(msg!("site-account-title")).current();
    let here = LayoutPage::Page {
        path: PATH,
        title: &title,
    };
    let mut layout = paths::layout(&ctx, &principal, here).await?;
    if let Some(meta) = layout.get_mut("meta").and_then(Value::as_object_mut) {
        meta.insert("noindex".to_owned(), Value::Bool(true));
    }
    let props = Props::new()
        .value("layout", layout)
        .value("pages", pages)
        .value("address", crate::address::summary(&ctx, &principal).await?);
    inertia.without_forms().render("Site/Account", props).await
}
