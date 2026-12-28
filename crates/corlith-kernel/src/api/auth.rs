//! Who is calling: an API token, the session cookie, or nobody.
//!
//! * **Token** (`Authorization: Bearer crlt_…`). The token must parse, its digest must match
//!   (constant time), it must be neither revoked nor expired, and its owner must still sign
//!   in with the credential epoch the token was made under (so a new password, address,
//!   status or roles end it, as they end sessions). Its principal is the owner's **as
//!   resolved now**, narrowed to the token's scope and without the administrator flag
//!   ([`corlith_api::token::effective_principal`]). Every failure is the same 401. The session
//!   is not consulted at all. A token that names an agent must name one that is there, of the
//!   token's own account, and must have a scope ([`crate::governance::agents`]).
//! * **Session** (no `Authorization`). The site's own principal resolution
//!   ([`crate::principal::resolve`]). A write (`POST`, `PATCH`, `DELETE`) must pass the site's
//!   CSRF check: the session's `X-XSRF-TOKEN` and, when sent, the site's own `Origin`.
//! * **Nobody**: the anonymous principal (what visitors may see).

use axum::extract::Request;
use axum::http::header::AUTHORIZATION;
use chrono::{DateTime, Utc};
use corlith_api::token::{self, effective_principal};
use corlith_api::{ApiError, Code};
use corlith_auth::Principal;
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_http::session::Session;
use uuid::Uuid;

use super::{ApiState, framework_error};
use crate::governance::api_tokens::{self, USE_TABLE};
use crate::governance::{Actor, Origin, Source, agents};

/// How often a token's last use is written, at most.
const TOUCH_EVERY_SECS: i64 = 60;

/// The credential a request was made with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    Anonymous,
    Session,
    Token {
        id: Uuid,
        prefix: String,
        name: String,
        scopes: Option<Vec<String>>,
        expires_at: DateTime<Utc>,
    },
}

/// The agent a request's token was made for.
pub(crate) type Agent = crate::governance::agents::Standing;

/// The caller of an API request (in the request's extensions).
#[derive(Debug, Clone)]
pub struct Caller {
    pub principal: Principal,
    pub credential: Credential,
    /// Where it came from (the audit log records it for the changes it makes).
    pub origin: Origin,
    /// The agent, when the token is an agent's.
    pub(crate) agent: Option<Agent>,
}

impl Caller {
    /// The actor of this request, recorded as coming through `source`: its origin (the token's
    /// id included) and, for a token, its scope as a ceiling ([`Actor::for_request`], the one
    /// constructor of a request's actor; thirty-eighth review AE6). Every API handler and tool
    /// front that acts through the gate obtains its actor here.
    pub(crate) fn actor(&self, source: Source) -> Actor {
        Actor::for_request(&self.principal, self.origin.clone(), source)
    }

    /// The key of the per-credential budget: the token, or the signed-in account.
    pub(crate) fn budget_key(&self) -> Option<String> {
        match &self.credential {
            Credential::Token { id, .. } => Some(format!("token:{id}")),
            Credential::Session => self.principal.user_id().map(|id| format!("user:{id}")),
            Credential::Anonymous => None,
        }
    }
}

fn unauthenticated() -> ApiError {
    ApiError::new(Code::Unauthenticated)
}

/// The bearer token of the request, if it sends one; a malformed or repeated
/// `Authorization` is refused.
fn bearer(request: &Request) -> Result<Option<String>, ApiError> {
    let mut values = request.headers().get_all(AUTHORIZATION).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(unauthenticated());
    }
    let text = value.to_str().map_err(|_| unauthenticated())?;
    let (scheme, credentials) = text.trim().split_once(' ').ok_or_else(unauthenticated)?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return Err(unauthenticated());
    }
    Ok(Some(credentials.trim().to_owned()))
}

/// Whom the stored token `found` stands for, as things are in `db` ([`token_stands_for`], the one
/// place that decides it), for a request of the web API as for what it did earlier: a call it asked for and a person
/// approves now ([`crate::governance::approvals`]), a link it made
/// (which [`crate::governance::credentials`] reads for many tokens at once): its owner, under the credentials the token was made
/// with, narrowed to its scope; and the agent it was made for, which must be the owner's still and
/// have a scope. `None`: it stands for nobody. Whether the agent is paused is
/// [`agents::stopped`]'s to say.
pub(crate) async fn token_caller(
    permissions: &corlith_core::PermissionRegistry,
    db: &corlith_db::Db,
    access: &corlith_auth::AccessService,
    found: api_tokens::Authenticated,
    ip: Option<String>,
) -> corlith_core::Result<Option<Caller>> {
    let owner = access
        .principal_for_session(Some(found.owner), found.credential_epoch)
        .await?;
    let agent = match found.agent {
        None => None,
        Some(id) => match agents::standing(db, id, found.owner).await? {
            Some(agent) => Some(agent),
            None => return Ok(None),
        },
    };
    Ok(token_stands_for(permissions, &owner, agent, found, ip))
}

/// Whom token `found` stands for: `owner`, its account as resolved under the credentials the token
/// was made with, and `agent`, the owner's agent it names, both read by the caller. Nobody when the
/// agent is not there, or has no scope.
pub(crate) fn token_stands_for(
    permissions: &corlith_core::PermissionRegistry,
    owner: &corlith_auth::Principal,
    agent: Option<agents::Standing>,
    found: api_tokens::Authenticated,
    ip: Option<String>,
) -> Option<Caller> {
    if found.agent.is_some() && (agent.is_none() || found.scopes.is_none()) {
        return None;
    }
    let declared: Vec<String> = permissions
        .all()
        .into_iter()
        .map(|permission| permission.id)
        .collect();
    let principal = effective_principal(owner, found.scopes.as_deref(), &declared)?;
    Some(Caller {
        principal,
        credential: Credential::Token {
            id: found.id,
            prefix: found.prefix,
            name: found.name,
            scopes: found.scopes,
            expires_at: found.expires_at,
        },
        origin: match &agent {
            Some(agent) => Origin::of_agent(ip, found.id, agent.id),
            None => Origin::of_token(ip, found.id),
        },
        agent,
    })
}

/// Resolve the caller of `request` (see the module documentation).
pub(crate) async fn authenticate(
    state: &ApiState,
    request: Request,
) -> Result<(Request, Caller), ApiError> {
    let ctx = &state.ctx;
    let ip = crate::client::request_client_ip(ctx, request.extensions(), request.headers())
        .map(|ip| ip.to_string());
    if let Some(text) = bearer(&request)? {
        let presented = token::parse(&text).ok_or_else(unauthenticated)?;
        let key = state.key().await.map_err(framework_error)?;
        let now = Utc::now();
        let found = api_tokens::authenticate(&ctx.db, key, &presented, now)
            .await
            .map_err(framework_error)?
            .ok_or_else(unauthenticated)?;
        let id = found.id;
        let caller = token_caller(&ctx.permissions, &ctx.db, &ctx.access, found, ip)
            .await
            .map_err(framework_error)?
            .ok_or_else(unauthenticated)?;
        // Plugin decisions cached before a change committed elsewhere are not used.
        ctx.plugins.sync_decisions().await;
        corlith_core::hooks::set_acting_class(crate::access::principal_class(&caller.principal));
        touch(state, id, now).await;
        return Ok((request, caller));
    }
    let (parts, body) = request.into_parts();
    let principal = crate::principal::resolve(ctx, &parts)
        .await
        .map_err(framework_error)?;
    let session = parts.extensions.get::<Session>().cloned();
    let credential = if principal.is_authenticated() {
        Credential::Session
    } else {
        Credential::Anonymous
    };
    let safe = matches!(
        parts.method,
        axum::http::Method::GET | axum::http::Method::HEAD
    );
    if credential == Credential::Session && !safe {
        let Some(session) = &session else {
            return Err(ApiError::new(Code::CsrfFailed));
        };
        let trusted = corlith_http::csrf::verify(state.csrf(), session, &parts.headers)
            .await
            .map_err(framework_error)?;
        if !trusted {
            tracing::warn!(method = %parts.method, path = parts.uri.path(), "API CSRF check failed");
            return Err(ApiError::new(Code::CsrfFailed));
        }
    }
    // The web API never carries a session's step-up (ARCHITECTURE "Tools").
    let origin = match &session {
        Some(session) => {
            let epoch = match principal.user_id() {
                Some(_) => Some(
                    crate::principal::credential_epoch(session)
                        .await
                        .map_err(framework_error)?,
                ),
                None => None,
            };
            Origin::of_session(session, ip, false, epoch)
        }
        None => Origin::unstated(ip),
    };
    Ok((
        Request::from_parts(parts, body),
        Caller {
            principal,
            credential,
            origin,
            agent: None,
        },
    ))
}

/// Record that token `id` was used, at most once a minute (a failure is only logged).
async fn touch(state: &ApiState, id: Uuid, now: DateTime<Utc>) {
    let cutoff = now - chrono::TimeDelta::seconds(TOUCH_EVERY_SECS);
    let (Ok(now), Ok(cutoff)) = (
        Timestamp::from_datetime(now),
        Timestamp::from_datetime(cutoff),
    ) else {
        return;
    };
    let written = state
        .ctx
        .db
        .execute(
            &Query::update()
                .table(USE_TABLE)
                .value("last_used_at", now)
                .and_where(Expr::col("token_id").eq(id))
                .and_where(
                    Expr::col("last_used_at")
                        .is_null()
                        .or(Expr::col("last_used_at").lt(cutoff)),
                )
                .to_owned(),
        )
        .await;
    if let Err(error) = written {
        tracing::warn!(%error, "could not record an API token's last use");
    }
}
