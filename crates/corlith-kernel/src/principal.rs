//! The request [`Principal`] extractor and the per-request principal cache.

use std::ops::Deref;
use std::sync::Arc;

use crate::boxed::Boxed;
use axum::extract::{FromRef, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::Response;
use corlith_core::{Error, Result};
use corlith_http::HttpError;
use corlith_http::session::{self, Session};
use tokio::sync::OnceCell;

use crate::context::AppContext;
use crate::governance::Origin;

/// The acting principal of the current request.
///
/// Derefs to [`corlith_auth::Principal`], so handlers gate with
/// `principal.require("permission")?`: an anonymous visitor is redirected to the login
/// page, a signed-in user without the permission gets the 403 `Error` page.
#[derive(Debug, Clone)]
pub struct Principal(
    pub corlith_auth::Principal,
    Origin,
    /// The session it is signed in on.
    Option<BegunOn>,
);

/// The session a request came with, for work that goes on after the request and ends with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BegunOn {
    /// The credential epoch it was signed in with: the work ends when the account's is another
    /// ([`corlith_auth::AccessService::principal_for_session`]).
    pub(crate) epoch: i64,
    /// The key it is stored under, which cannot be used as a session: the work ends when somebody
    /// ended this one ([`corlith_http::session::was_ended`]).
    pub(crate) key: String,
}

impl Principal {
    /// The principal as the authority gate's actor ([`crate::governance::Actor`]), with
    /// where the request came from (the audit log records it): the one constructor of a
    /// request's actor ([`crate::governance::Actor::for_request`]), as the admin interface.
    pub fn actor(&self) -> crate::governance::Actor {
        crate::governance::Actor::for_request(
            &self.0,
            self.1.clone(),
            crate::governance::Source::Admin,
        )
    }

    /// The session it is signed in on, for work that goes on after the request. `None` without
    /// one.
    pub(crate) fn begun_on(&self) -> Option<BegunOn> {
        self.2.clone()
    }
}

impl Deref for Principal {
    type Target = corlith_auth::Principal;

    fn deref(&self) -> &corlith_auth::Principal {
        &self.0
    }
}

impl<S> FromRequestParts<S> for Principal
where
    AppContext: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = HttpError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, HttpError> {
        let ctx = AppContext::from_ref(state);
        let principal = resolve(&ctx, parts).await?;
        let session = parts.extensions.get::<Session>();
        let (stepped_up, epoch, begun_on) = match (session, principal.user_id()) {
            (Some(session), Some(user)) => {
                let epoch = credential_epoch(session).await?;
                let key = session::stored_key(session);
                (
                    stepped_up(session, user).await?,
                    Some(epoch),
                    key.map(|key| BegunOn { epoch, key }),
                )
            }
            _ => (false, None, None),
        };
        let ip = crate::client::request_client_ip(&ctx, &parts.extensions, &parts.headers)
            .map(|ip| ip.to_string());
        let origin = match session {
            Some(session) => Origin::of_session(session, ip, stepped_up, epoch),
            None => Origin::unstated(ip),
        };
        Ok(Self(principal, origin, begun_on))
    }
}

/// Session key of the session's last step-up: the account and when (seconds).
const STEPPED_UP_KEY: &str = "kernel.stepped_up";
/// How long a step-up counts for the privileged changes made through its session
/// ([`crate::governance::require_step_up`]; sixteenth review G4).
pub const STEP_UP_WINDOW: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Record on `session` that `user` passed its step-up now
/// ([`crate::governance::two_step::step_up`], whose proof this takes).
pub async fn record_step_up(
    session: &Session,
    user: uuid::Uuid,
    _proof: crate::governance::two_step::SteppedUp,
) -> Result<()> {
    session
        .insert(STEPPED_UP_KEY, (user, chrono::Utc::now().timestamp()))
        .await
        .map_err(|error| Error::internal(format!("session: {error}")))
}

/// Whether `user` passed its step-up on `session` within [`STEP_UP_WINDOW`].
async fn stepped_up(session: &Session, user: uuid::Uuid) -> Result<bool> {
    let recorded: Option<(uuid::Uuid, i64)> = session
        .get(STEPPED_UP_KEY)
        .await
        .map_err(|error| Error::internal(format!("session: {error}")))?;
    let window = i64::try_from(STEP_UP_WINDOW.as_secs()).unwrap_or(i64::MAX);
    let now = chrono::Utc::now().timestamp();
    Ok(recorded.is_some_and(|(account, at)| {
        account == user && at <= now && now.saturating_sub(at) < window
    }))
}

/// Session key holding the account's credential epoch at sign-in (kernel-owned).
pub const CREDENTIAL_EPOCH_KEY: &str = "kernel.credential_epoch";

/// Sign `user` in on `session` (id cycled, CSRF token rotated) and remember the
/// credential epoch the login reported, so a later password change, reset or
/// `end_sessions` ends this session. Crate-private (fifteenth review F17): only the two-step
/// flow (`crate::two_step`) signs anyone in, after the password and any second step.
pub(crate) async fn sign_in(
    session: &Session,
    user: uuid::Uuid,
    credential_epoch: i64,
) -> Result<()> {
    session::login(session, user).await?;
    session
        .insert(CREDENTIAL_EPOCH_KEY, credential_epoch)
        .await
        .map_err(|error| Error::internal(format!("session: {error}")))
}

/// The most sessions looked at for the operator's question.
pub(crate) const MOST_SESSIONS: u64 = 100_000;

/// The sessions `user` is signed in on now: stored, not run out, and of its current credential
/// epoch (one signed in before a password change is over, whatever its row says) — among `most` rows at
/// most ([`session::stored_sessions`]), and whether those are all.
pub(crate) async fn sessions_of(
    ctx: &AppContext,
    user: uuid::Uuid,
    most: u64,
) -> Result<(Vec<session::StoredSession>, bool)> {
    let epoch = ctx.users.credential_epoch(user).await?;
    let (mut sessions, complete) =
        session::stored_sessions(&ctx.db, user, CREDENTIAL_EPOCH_KEY, most).await?;
    sessions.retain(|found| {
        let signed_in = found.marked.as_ref().and_then(serde_json::Value::as_i64);
        signed_in.unwrap_or(0) == epoch
    });
    sessions.sort_by_key(|found| std::cmp::Reverse(found.expires_at));
    Ok((sessions, complete))
}

/// The epoch stored at sign-in; sessions from before epochs were stored count as 0.
pub(crate) async fn credential_epoch(session: &Session) -> Result<i64> {
    Ok(session
        .get::<i64>(CREDENTIAL_EPOCH_KEY)
        .await
        .map_err(|error| Error::internal(format!("session: {error}")))?
        .unwrap_or(0))
}

/// Per-request cache cell, inserted by [`cache_layer`]. Shared by every copy of the
/// request head (the Inertia layer snapshots it), so the principal is resolved once.
#[derive(Debug, Clone, Default)]
struct PrincipalCache(Arc<OnceCell<corlith_auth::Principal>>);

/// Middleware installing the per-request principal cache. Install outermost. The request
/// runs in a principal-class scope ([`corlith_core::hooks::acting`]) that [`resolve`]
/// fills: every hook a plugin gets while serving the request is attributed to the class
/// of the request's principal (the one place the class is derived from it).
pub async fn cache_layer(mut request: Request, next: Next) -> Response {
    request.extensions_mut().insert(PrincipalCache::default());
    corlith_core::hooks::acting(next.run(request)).await
}

/// Run a request of the server-rendered interface that may change something (any method but
/// `GET`, `HEAD` and `OPTIONS`) with its principal's actor ([`Principal::actor`]) as the actor of
/// the request (thirty-ninth review AF5), as the web API's gate does for its requests: a service
/// that records a change of the request's account without being handed an actor
/// ([`crate::governance::request_actor`], a stage move from the admin's content form) records
/// it with the request's origin, never as a detached actor. A principal that cannot be resolved
/// leaves the request to its handler, which answers as it would.
pub async fn acting_layer(
    axum::extract::State(ctx): axum::extract::State<AppContext>,
    request: Request,
    next: Next,
) -> Response {
    use axum::http::Method;
    if matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    match Principal::from_request_parts(&mut parts, &ctx).await {
        Ok(principal) => {
            let actor = principal.actor();
            let request = Request::from_parts(parts, body);
            crate::governance::acting_for_request(actor, &principal.0, next.run(request)).await
        }
        Err(_) => next.run(Request::from_parts(parts, body)).await,
    }
}

/// The account `session` is signed in to, as [`resolve`] would find it.
pub(crate) async fn account_of(ctx: &AppContext, session: &Session) -> Result<Option<uuid::Uuid>> {
    let Some(id) = session::current_user_id(session).await? else {
        return Ok(None);
    };
    let epoch = credential_epoch(session).await?;
    let principal = ctx.access.principal_for_session(Some(id), epoch).await?;
    Ok(principal.user_id())
}

/// The principal for this request: the session's user resolved through
/// `AccessService::principal_for_session` with the credential epoch stored at sign-in,
/// cached for the rest of the request. A session whose user no longer resolves (blocked,
/// deleted, or signed in before the password last changed) is ended on the spot.
///
/// Boxed ([`corlith_core::boxed`]).
pub fn resolve<'a>(
    ctx: &'a AppContext,
    parts: &'a Parts,
) -> Boxed<'a, Result<corlith_auth::Principal>> {
    Box::pin(resolve_now(ctx, parts))
}

async fn resolve_now(ctx: &AppContext, parts: &Parts) -> Result<corlith_auth::Principal> {
    let lookup = async {
        let session = parts.extensions.get::<Session>();
        let user_id = match session {
            Some(session) => session::current_user_id(session).await?,
            None => None,
        };
        let epoch = match (session, user_id) {
            (Some(session), Some(_)) => credential_epoch(session).await?,
            _ => 0,
        };
        let principal = ctx.access.principal_for_session(user_id, epoch).await?;
        if let (Some(session), Some(_)) = (session, user_id)
            && !principal.is_authenticated()
        {
            session::logout(session).await?;
        }
        // Plugin decisions cached before a change committed elsewhere are not used for
        // this request (once per request: the principal is cached).
        ctx.plugins.sync_decisions().await;
        Ok::<_, Error>(principal)
    };
    let principal = match parts.extensions.get::<PrincipalCache>() {
        Some(cache) => cache.0.get_or_try_init(|| lookup).await.cloned()?,
        None => lookup.await?,
    };
    if principal.is_authenticated()
        && let Some(pace) = parts.extensions.get::<corlith_http::pace::Pace>()
    {
        pace.be_patient();
    }
    corlith_core::hooks::set_acting_class(crate::access::principal_class(&principal));
    Ok(principal)
}
