//! `Admin/Previews`: the previews of the site, how old they are and until when they last, and what
//! `corlith preview diff` last found to differ. Gated by the restricted `previews.view`.
//!
//! It reads and changes nothing. Making, comparing and bringing changes over need both databases
//! open and the operator's reach, which the running site does not have
//! ([`corlith_kernel::preview::kept`]).

use axum::extract::State;
use axum::response::Response;
use corlith_core::Error;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::preview::kept::{self, PREVIEWS_VIEW};
use corlith_kernel::{AppContext, Principal};

use crate::support::admin;

pub const INDEX: &str = "/admin/previews";

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, PREVIEWS_VIEW)?;
    let previews = tokio::task::spawn_blocking(move || kept::shown(&ctx.settings, &principal))
        .await
        .map_err(Error::internal)??;
    inertia
        .encrypt_history(true)
        .render("Admin/Previews", Props::new().value("previews", previews))
        .await
}
