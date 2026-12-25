//! `Admin/People/PersonalData`: what plugins and the site assistant keep
//! about the person with one e-mail address, shown
//! (and kept as a file by the browser) or erased. Gated by the restricted `user.administer` and
//! the session's step-up; audited as `personal.export` and `personal.erase`, never with the
//! address, which is no part of any URL either. The site's own account of a person is deleted on
//! the people page.
//!
//! An erasure that is done answers like every other change; one that left anything, or cannot say,
//! answers with the page and what is left.

use axum::extract::State;
use axum::response::Response;
use corlith_core::msg;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::plugin_personal::Erased;
use corlith_kernel::site_assistant::personal::{self, Export};
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;

use crate::permissions::USER_ADMINISTER;
use crate::support::{admin, done};

pub(crate) const PAGE: &str = "/admin/people/personal-data";

/// `{ email }`.
#[derive(Debug, Deserialize)]
pub struct AddressInput {
    #[serde(default)]
    email: String,
}

async fn page(
    inertia: Inertia,
    email: &str,
    found: Option<Export>,
    erased: Option<Erased>,
) -> Result<Response, HttpError> {
    inertia
        .render(
            "Admin/People/PersonalData",
            Props::new()
                .value("email", email)
                .value("found", found)
                .value("erased", erased),
        )
        .await
}

pub async fn index(principal: Principal, inertia: Inertia) -> Result<Response, HttpError> {
    admin(&principal, USER_ADMINISTER)?;
    page(inertia, "", None, None).await
}

pub async fn export(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, USER_ADMINISTER)?;
    let input: AddressInput = input.parse()?;
    let found = personal::export(&ctx, &principal.actor(), &input.email).await?;
    page(inertia, input.email.trim(), Some(found), None).await
}

pub async fn erase(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, USER_ADMINISTER)?;
    let input: AddressInput = input.parse()?;
    let (erased, _) = personal::erase(&ctx, &principal.actor(), &input.email).await?;
    if !erased.is_complete() {
        // Never a passing "done": what is left stays on the page, with why.
        return page(inertia, input.email.trim(), None, Some(erased)).await;
    }
    let message = msg!(
        "admin-personal-erased",
        records = erased.records,
        messages = erased.messages,
        jobs = erased.jobs,
        files = erased.files,
        values = erased.values
    );
    done(&inertia, &session, message, PAGE).await
}
