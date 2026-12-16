//! `Admin/Account/Tokens`: the signed-in account's own API tokens — list, make (with the
//! password re-entered, under the step-up budget, and a current second-step code when the
//! account has an authenticator: fifteenth review F10) and revoke. Making and revoking go through
//! the authority gate (`corlith_kernel::governance::api_tokens`) and are audited. A new
//! token's text is in the response to the request that made it, once; it is never stored,
//! flashed or shown again. Every response of these routes is `no-store`.

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_core::{Error, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::governance::api_tokens::{self, API_TOKENS_OWN, NewToken};
use corlith_kernel::{AppContext, Input, Principal};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::permissions::ADMIN_ACCESS;
use crate::support::{done, parse_id};

/// The page's path.
pub const INDEX: &str = "/admin/account/tokens";
/// Tokens listed (an account holds at most `corlith_api::token::MAX_ACTIVE_PER_ACCOUNT`
/// active ones; revoked and expired ones follow).
pub const LISTED: u64 = 200;
/// The message of a wrong password.
pub use crate::config::wrong_password;

/// A permission the token's scope may name: one the account holds.
#[derive(Debug, Serialize)]
struct ScopeChoice {
    id: String,
    title: String,
}

/// The page's props, with `created` the token just made (once).
async fn render(
    ctx: &AppContext,
    principal: &Principal,
    inertia: Inertia,
    created: Option<Value>,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let user = principal.user_id().ok_or(Error::Unauthenticated)?;
    let (tokens, _) = api_tokens::list(ctx, Some(user), 0, LISTED).await?;
    let now = chrono::Utc::now();
    let mut scopes: Vec<ScopeChoice> = ctx
        .permissions
        .all()
        .into_iter()
        .filter(|permission| principal.can(&permission.id))
        .map(|permission| ScopeChoice {
            id: permission.id,
            title: permission.title.current(),
        })
        .collect();
    scopes.sort_by(|a, b| a.id.cmp(&b.id));
    // A new token's text is a credential: kept encrypted in the browser's history, whose key
    // is replaced at sign-out (fifteenth review F5).
    inertia
        .encrypt_history(true)
        .render(
            "Admin/Account/Tokens",
            Props::new()
                .value(
                    "tokens",
                    tokens
                        .iter()
                        .map(|token| token.to_json(now))
                        .collect::<Vec<_>>(),
                )
                .value("scopes", scopes)
                .value("can_create", principal.can(API_TOKENS_OWN))
                .value("api_enabled", ctx.settings.api.enabled)
                .value(
                    "lifetime",
                    json!({
                        "default_days": corlith_api::token::DEFAULT_LIFETIME_DAYS,
                        "max_days": corlith_api::token::MAX_LIFETIME_DAYS,
                    }),
                )
                .value("created", created)
                .value(
                    "second_step",
                    ctx.users.two_step_status(user).await?.enrolled(),
                ),
        )
        .await
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    render(&ctx, &principal, inertia, None).await
}

/// `{ name, expires_in_days?, scopes? (null: everything the account may do), password }`.
#[derive(Debug, Deserialize)]
struct NewTokenInput {
    #[serde(default)]
    name: String,
    #[serde(default)]
    expires_in_days: Option<i64>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
    #[serde(default)]
    password: String,
    /// A current code of the account's authenticator, or a recovery code (when it has one).
    #[serde(default)]
    otp: Option<String>,
}

pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    principal.require(API_TOKENS_OWN)?;
    let input: NewTokenInput = input.parse()?;
    let user = principal.user_id().ok_or(Error::Unauthenticated)?;
    if input.password.is_empty() {
        return Err(Error::invalid("password", msg!("admin-token-password-needed")).into());
    }
    // A session alone cannot mint a lasting credential: the password again, under the step-up
    // budget (not the login throttle; see `corlith_kernel::step_up`), and the second factor
    // when the account has one.
    let stepped_up = corlith_kernel::governance::two_step::step_up(
        &ctx,
        &principal.actor(),
        Some(&input.password),
        input.otp.as_deref(),
    )
    .await?;
    let created = api_tokens::create(
        &ctx,
        &principal.actor().with_step_up(stepped_up),
        NewToken {
            owner: user,
            name: input.name,
            scopes: input.scopes,
            expires_in_days: input.expires_in_days,
        },
    )
    .await?;
    let now = chrono::Utc::now();
    render(
        &ctx,
        &principal,
        inertia,
        Some(json!({
            "token": created.token.expose(),
            "record": created.record.to_json(now),
        })),
    )
    .await
}

pub async fn revoke(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let user = principal.user_id().ok_or(Error::Unauthenticated)?;
    let id = parse_id(&id)?;
    // Only one's own tokens on this page (others' are revoked from the command line or by
    // `api.tokens.administer` holders there); another's is not found.
    match api_tokens::find(&ctx, id).await? {
        Some(token) if token.owner_id == user => {}
        _ => return Err(Error::not_found("page").into()),
    }
    let revoked = api_tokens::revoke(&ctx, &principal.actor(), id).await?;
    done(
        &inertia,
        &session,
        msg!(
            "admin-token-revoked",
            name = revoked.name,
            prefix = revoked.prefix
        ),
        INDEX,
    )
    .await
}
