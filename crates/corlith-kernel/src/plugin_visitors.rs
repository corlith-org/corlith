//! Public pages as interface 0.3 gives them to packages (`corlith:plugin/visitors`).
//!
//! [`VisitorsService`] says what the broker has checked before a call arrives and what an
//! implementation owes. Here:
//!
//! * [`uploads`]: what visitors send, held outside the media library;
//! * [`challenge`]: telling people from machines before a package sees a form;
//! * [`guests`]: visitors without an account, and browsers that come back;
//! * [`grants`]: a private file for one person;
//! * [`links`]: a path of this site that leads where an administrator typed.
//!
//! The site gate, redirect rules, site files, consent and cards answer
//! `unavailable` still.
//!
//! **Which request.** [`receive`] sees every request of the site inside the session and keeps
//! what a service may ask of it (its address, its cookies) under a random handle for as long as
//! it is answered. [`crate::Plugins`] passes that handle on with each call into a package; the
//! package never sees it. Cookies are only ever set here, on the answer to that request.
//!
//! **For whoever serves public pages**: [`admit`] is the one question to ask before a form
//! reaches a package, [`challenge::ask`] what to draw with the form, [`uploads::hold`] where
//! its files go, and [`scope`] what a piece drawn for the visitor is given.

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::{Request, State};
use axum::http::header::{CACHE_CONTROL, COOKIE};
use axum::http::request::Parts;
use axum::http::{Extensions, HeaderMap, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::TimeDelta;
use corlith_api::limits::Buckets;
use corlith_auth::SealingKey;
use corlith_core::settings::IpNetwork;
use corlith_core::{Error, Identifier, Message, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Func, Query};
use corlith_db::{Db, Timestamp, insert_ignore};
use corlith_http::cookie::{self, CookieSpec};
use corlith_http::session::Session;
use corlith_media::ClientKey;
use corlith_plugin::services::{MediaItem, NewMedia, ServiceError};
use corlith_plugin::visitors::{
    ClientSignals, Contact, FileGrant, FileLink, GateRule, ShortLink, SitemapPage, Upload,
};
use corlith_plugin::{Capability, RequestScope, ServiceResult, VisitorsService};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tower_sessions::cookie::time;
use uuid::Uuid;

use crate::context::AppContext;
use crate::host::Site;

pub mod challenge;
pub mod gate;
pub mod grants;
pub mod guests;
pub mod links;
pub(crate) mod personal;
pub(crate) mod schema;
mod site;
pub(crate) mod sitemap;
pub mod uploads;

use schema::{GRANTS, LINKS, RULES, SPENT, SUBMISSIONS, UPLOADS};

const KEY_NAME: &str = "visitor_key";
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// The service behind `corlith:plugin/visitors`.
pub(crate) fn service(site: Site) -> Arc<dyn VisitorsService> {
    Arc::new(Visitors { site })
}

// ---------------------------------------------------------------------------------------
// The request

/// A cookie to set, for so many days, or until the browser closes; `None`: to remove.
type NewCookie = Option<(String, Option<i64>)>;

/// What the services may ask of one request.
#[derive(Debug, Default)]
struct Visit {
    address: Option<IpAddr>,
    country: Option<String>,
    /// Only the `Cookie` headers.
    cookies: HeaderMap,
    set: Mutex<BTreeMap<String, NewCookie>>,
    session: Option<Session>,
    /// The rows of what this request sent, for a guest id it is given only afterwards.
    sent: Mutex<Vec<(&'static str, Uuid)>>,
    /// The package and path whose challenge this request met.
    passed: Mutex<Option<(Identifier, String)>>,
    /// The gate's rules, read once.
    gate: tokio::sync::OnceCell<Arc<Vec<(Identifier, GateRule)>>>,
    /// Some rule closes something: what is shown may differ from visitor to visitor.
    gated: AtomicBool,
    /// The whole site is closed to this visitor.
    bare: AtomicBool,
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Visit {
    fn client(&self) -> ClientKey {
        self.address.map_or(ClientKey::Unknown, ClientKey::from_ip)
    }

    /// The value of a cookie: as this request already changed it, else as it was sent.
    fn cookie(&self, name: &str) -> Option<String> {
        match locked(&self.set).get(name) {
            Some(changed) => changed.as_ref().map(|(value, _)| value.clone()),
            None => cookie::get(&self.cookies, name),
        }
    }

    fn set_cookie(&self, name: String, value: String, days: i64) {
        locked(&self.set).insert(name, Some((value, Some(days))));
    }

    /// One the browser forgets when it closes.
    fn set_passing_cookie(&self, name: String, value: String) {
        locked(&self.set).insert(name, Some((value, None)));
    }

    fn forget_cookie(&self, name: String) {
        locked(&self.set).insert(name, None);
    }
}

/// What this process keeps for visitors. Cheap to clone; one per application.
#[derive(Debug, Clone, Default)]
pub struct Visiting(Arc<Kept>);

#[derive(Debug)]
struct Kept {
    /// The requests being answered, by their handle.
    open: Mutex<HashMap<String, Arc<Visit>>>,
    /// Tries of the gate's passwords.
    tries: gate::Tries,
    /// Short links followed, told to their packages.
    follows: Buckets<ClientKey>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            open: Mutex::default(),
            tries: gate::Tries::default(),
            follows: Buckets::per_minute(links::TOLD_PER_MINUTE),
        }
    }
}

/// Forgets a request when it is answered, or given up.
struct Open<'a> {
    visiting: &'a Visiting,
    handle: String,
}

impl Drop for Open<'_> {
    fn drop(&mut self) {
        locked(&self.visiting.0.open).remove(&self.handle);
    }
}

impl Visiting {
    fn open(&self, visit: Arc<Visit>) -> Open<'_> {
        let handle = Uuid::new_v4().to_string();
        locked(&self.0.open).insert(handle.clone(), visit);
        Open {
            visiting: self,
            handle,
        }
    }

    /// The request a call answers.
    fn of(&self, scope: &RequestScope) -> ServiceResult<Arc<Visit>> {
        let handle = scope.handle.as_deref().unwrap_or_default();
        locked(&self.0.open)
            .get(handle)
            .cloned()
            .ok_or_else(|| ServiceError::unavailable("the request is over"))
    }
}

tokio::task_local! {
    static CURRENT: (String, Arc<Visit>);
}

/// What is known of the request being answered here: nothing, outside one.
fn here() -> Arc<Visit> {
    CURRENT
        .try_with(|(_, visit)| Arc::clone(visit))
        .unwrap_or_default()
}

/// The handle of the request being answered here.
pub(crate) fn current() -> Option<String> {
    CURRENT.try_with(|(handle, _)| handle.clone()).ok()
}

/// Whether some rule closes something: what is shown here may differ from visitor to visitor, and
/// is kept for nobody.
pub(crate) fn is_gated() -> bool {
    here().gated.load(Ordering::Relaxed)
}

/// Whether the whole site is closed to this visitor: what they still see (signing in, the page
/// that says so) is drawn without menus and zones.
pub(crate) fn is_bare() -> bool {
    here().bare.load(Ordering::Relaxed)
}

/// `work` for an answer that may be made outside [`receive`] (an error page): there it knows its
/// visitor, and what is closed to them, as inside.
pub(crate) async fn around<F: Future>(ctx: &AppContext, parts: &Parts, work: F) -> F::Output {
    if current().is_some() || !ctx.plugins.any_installed() {
        return work.await;
    }
    let visit = Arc::new(visit_of(ctx, &parts.extensions, &parts.headers));
    gate::mark(ctx, &visit, parts).await;
    // No service answers for a request that has no handle.
    CURRENT.scope((String::new(), visit), work).await
}

/// `work` as for somebody who just came by, whatever the visitor of this request passes: for what
/// is told of the site to others.
pub(crate) async fn as_stranger<F: Future>(work: F) -> F::Output {
    let visit = Visit {
        gated: AtomicBool::new(is_gated()),
        ..Visit::default()
    };
    let work = crate::EntityAccess::deciding_apart(work);
    CURRENT.scope((String::new(), Arc::new(visit)), work).await
}

/// Whether `plugin` runs with `capability`.
fn holds(ctx: &AppContext, plugin: &Identifier, capability: &Capability) -> bool {
    let manifest = ctx.plugins.manager().running_manifest(plugin);
    manifest.is_some_and(|manifest| manifest.capabilities.contains(capability))
}

/// Whether any package does.
fn any(ctx: &AppContext, capability: &Capability) -> bool {
    let ids = ctx.plugins.ids();
    ids.iter().any(|plugin| holds(ctx, plugin, capability))
}

/// The request being answered here as a package's call gets it, for the account `account`.
/// `changes`: it is not a `GET` and its CSRF token, or its ticket, was checked.
pub fn scope(account: Option<Uuid>, changes: bool) -> RequestScope {
    RequestScope {
        account: account.map(|id| id.to_string()),
        admin: false,
        changes,
        handle: current(),
    }
}

fn visit_of(ctx: &AppContext, extensions: &Extensions, headers: &HeaderMap) -> Visit {
    let mut cookies = HeaderMap::new();
    for value in headers.get_all(COOKIE) {
        cookies.append(COOKIE, value.clone());
    }
    Visit {
        address: crate::client::request_client_ip(ctx, extensions, headers),
        country: crate::client::from_proxy(ctx, extensions)
            .then(|| crate::plugin_visits::country(headers))
            .flatten(),
        cookies,
        session: extensions.get::<Session>().cloned(),
        ..Visit::default()
    }
}

/// Keeps what services may ask of a request while it is answered, hands guests who signed in
/// over to their account, and sets the cookies the services asked for.
pub(crate) async fn receive(
    State(ctx): State<AppContext>,
    request: Request,
    next: Next,
) -> Response {
    if !ctx.plugins.any_installed() {
        return next.run(request).await;
    }
    let (parts, body) = request.into_parts();
    let visit = Arc::new(visit_of(&ctx, &parts.extensions, &parts.headers));
    let open = ctx.visitors.open(Arc::clone(&visit));
    let answer = async {
        guests::signed_in(&ctx, &parts, &visit).await;
        next.run(Request::from_parts(parts, body)).await
    };
    let mut response = CURRENT
        .scope((open.handle.clone(), Arc::clone(&visit)), answer)
        .await;
    let set = std::mem::take(&mut *locked(&visit.set));
    if set.is_empty() {
        return response;
    }
    let spec = CookieSpec {
        secure: ctx.settings.app.base_url.starts_with("https:"),
        http_only: true,
    };
    for (name, value) in set {
        let cookie = match value {
            Some((value, days)) => {
                let mut cookie = cookie::build(&name, &value, spec);
                if let Some(days) = days {
                    cookie.set_max_age(time::Duration::days(days));
                }
                cookie
            }
            None => cookie::removal(&name, spec),
        };
        cookie::set(response.headers_mut(), &cookie);
    }
    // An answer that sets one is for this browser alone.
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    response
}

// ---------------------------------------------------------------------------------------
// Keys, and what works once

/// The site's key for what a visitor carries and for digests of addresses.
struct Keys(SealingKey);

impl Keys {
    async fn of(ctx: &AppContext) -> Result<Self> {
        crate::governance::site_key(
            ctx,
            crate::plugin_secrets::KEY_NAMESPACE,
            KEY_NAME,
            SealingKey::from_hex,
            SealingKey::generate,
            SealingKey::to_hex,
        )
        .await
        .map(Self)
    }

    /// `value` as text only this site can make and read, for `purpose` and `whose` alone.
    fn seal(&self, purpose: &str, whose: &str, value: &impl Serialize) -> Result<String> {
        let plain = serde_json::to_vec(value).map_err(Error::internal)?;
        let sealed = self.0.seal(purpose.as_bytes(), whose.as_bytes(), &plain)?;
        Ok(URL_SAFE_NO_PAD.encode(sealed))
    }

    fn open<T: DeserializeOwned>(&self, purpose: &str, whose: &str, text: &str) -> Option<T> {
        let sealed = URL_SAFE_NO_PAD.decode(text).ok()?;
        let plain = self.0.open(purpose.as_bytes(), whose.as_bytes(), &sealed)?;
        serde_json::from_slice(&plain).ok()
    }

    /// 128 bits only this site can compute: who has the digest cannot try addresses.
    fn digest(&self, purpose: &str, parts: &[&str]) -> String {
        let mut digest = Sha256::new();
        digest.update(self.0.to_hex());
        for part in [purpose].iter().chain(parts) {
            digest.update((part.len() as u64).to_be_bytes());
            digest.update(part);
        }
        hex::encode(&digest.finalize()[..16])
    }

    /// A client as the tables know it.
    fn client(&self, plugin: &Identifier, client: ClientKey) -> String {
        let address = match client {
            ClientKey::Ip(ip) => ip.to_string(),
            ClientKey::Unknown => String::new(),
        };
        self.digest("client", &[plugin.as_str(), &address])
    }
}

fn now(ctx: &AppContext) -> Timestamp {
    after(ctx, TimeDelta::zero())
}

fn after(ctx: &AppContext, delta: TimeDelta) -> Timestamp {
    let now = ctx.clock.now();
    Timestamp::saturating(now.checked_add_signed(delta).unwrap_or(now))
}

/// Whose what `visit` sends to `plugin` is: the account it is signed in to, else its guest id.
async fn holder(ctx: &AppContext, plugin: &Identifier, visit: &Visit) -> Result<Option<String>> {
    if let Some(session) = &visit.session
        && let Some(account) = crate::principal::account_of(ctx, session).await?
    {
        return Ok(Some(format!("account:{account}")));
    }
    let manifest = ctx.plugins.manager().running_manifest(plugin);
    let shared = manifest.and_then(|manifest| manifest.guest_scope);
    let guest = guests::current(ctx, visit, shared.as_ref().unwrap_or(plugin)).await?;
    Ok(guest.map(|guest| format!("guest:{guest}")))
}

fn digest_of(what: &str) -> String {
    hex::encode(Sha256::digest(what))
}

/// Claim `what` until `until`; `None` if it was claimed and that has not ended.
async fn spend(ctx: &AppContext, what: &str, until: Timestamp) -> Result<Option<Uuid>> {
    let digest = digest_of(what);
    let claim = Uuid::new_v4();
    ctx.db
        .retry_transient(|| async {
            let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
            tx.execute(
                &Query::delete()
                    .from_table(SPENT)
                    .and_where(Expr::col("digest").eq(digest.as_str()))
                    .and_where(Expr::col("until").lte(after(ctx, TimeDelta::zero())))
                    .to_owned(),
            )
            .await?;
            tx.execute(
                &Query::insert()
                    .into_table(SPENT)
                    .columns(["digest", "claim", "until"])
                    .values([digest.as_str().into(), claim.into(), until.into()])
                    .map_err(Error::internal)?
                    .on_conflict(insert_ignore(&["digest"]))
                    .to_owned(),
            )
            .await?;
            let (holder,): (Uuid,) = tx
                .fetch_one(
                    &Query::select()
                        .column("claim")
                        .from(SPENT)
                        .and_where(Expr::col("digest").eq(digest.as_str()))
                        .to_owned(),
                )
                .await?;
            tx.commit().await?;
            Ok((holder == claim).then_some(claim))
        })
        .await
}

/// Move the end of a claim [`spend`] gave.
async fn spend_until(ctx: &AppContext, what: &str, claim: Uuid, until: Timestamp) -> Result<()> {
    ctx.db
        .execute(
            &Query::update()
                .table(SPENT)
                .value("until", until)
                .and_where(Expr::col("digest").eq(digest_of(what)))
                .and_where(Expr::col("claim").eq(claim))
                .to_owned(),
        )
        .await
        .map(drop)
}

async fn is_spent(ctx: &AppContext, what: &str) -> Result<bool> {
    let row: Option<(Uuid,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("claim")
                .from(SPENT)
                .and_where(Expr::col("digest").eq(digest_of(what)))
                .and_where(Expr::col("until").gt(after(ctx, TimeDelta::zero())))
                .to_owned(),
        )
        .await?;
    Ok(row.is_some())
}

// ---------------------------------------------------------------------------------------
// A form arrives

/// A form a visitor sent to a public route.
#[derive(Debug, Clone, Copy)]
pub struct Submission<'a> {
    /// The path below the package's mount.
    pub path: &'a str,
    /// Which form it is: the same text [`challenge::ask`] was given when it was drawn.
    pub form: &'a str,
    /// Everything sent, before anything is left out.
    pub values: &'a [(String, String)],
}

/// The one question to ask before a form reaches package `plugin`, in the task that answers the
/// request: whether its route wants a challenge met, and whether it is. `Some`: what to tell the
/// visitor instead, above the form drawn anew (with a new challenge). It also counts the
/// submission for `client-signals`.
///
/// A route with `challenge = true` answers nobody this did not let through
/// ([`crate::Plugins::handle_public_request`]).
pub async fn admit(
    ctx: &AppContext,
    plugin: &Identifier,
    sent: &Submission<'_>,
) -> Result<Option<Message>> {
    let Some(manifest) = ctx.plugins.manager().running_manifest(plugin) else {
        return Err(Error::not_found("page"));
    };
    let visit = here();
    if manifest.capabilities.contains(&Capability::ClientSignals) {
        let client = Keys::of(ctx).await?.client(plugin, visit.client());
        let id = Uuid::now_v7();
        ctx.db
            .execute(
                &Query::insert()
                    .into_table(SUBMISSIONS)
                    .columns(["id", "plugin", "client", "sent_at", "holder"])
                    .values([
                        id.into(),
                        plugin.as_str().into(),
                        client.into(),
                        after(ctx, TimeDelta::zero()).into(),
                        holder(ctx, plugin, &visit).await?.into(),
                    ])
                    .map_err(Error::internal)?
                    .to_owned(),
            )
            .await?;
        locked(&visit.sent).push((SUBMISSIONS, id));
    }
    if !challenge::wanted(&manifest, sent.path) {
        return Ok(None);
    }
    challenge::check(ctx, plugin, &visit, sent).await
}

/// Submissions to `plugin` from `client` in the last `span`.
async fn submissions(
    ctx: &AppContext,
    plugin: &Identifier,
    client: &str,
    span: TimeDelta,
) -> Result<u32> {
    let (count,): (i64,) = ctx
        .db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::val(1)))
                .from(SUBMISSIONS)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("client").eq(client))
                .and_where(Expr::col("sent_at").gt(after(ctx, -span)))
                .to_owned(),
        )
        .await?;
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

// ---------------------------------------------------------------------------------------
// The service

struct Visitors {
    site: Site,
}

#[async_trait]
impl VisitorsService for Visitors {
    async fn upload_info(&self, plugin: &Identifier, id: &str) -> ServiceResult<Upload> {
        uploads::info(&self.site.context()?, plugin, id).await
    }

    async fn upload_read(
        &self,
        plugin: &Identifier,
        id: &str,
        offset: u64,
        length: u32,
    ) -> ServiceResult<Vec<u8>> {
        uploads::read(&self.site.context()?, plugin, id, offset, length).await
    }

    async fn upload_keep(&self, plugin: &Identifier, id: &str) -> ServiceResult<()> {
        uploads::keep(&self.site.context()?, plugin, id).await
    }

    async fn upload_delete(&self, plugin: &Identifier, id: &str) -> ServiceResult<bool> {
        uploads::delete(&self.site.context()?, plugin, id).await
    }

    async fn upload_promote(
        &self,
        plugin: &Identifier,
        id: &str,
        file: NewMedia,
    ) -> ServiceResult<MediaItem> {
        uploads::promote(&self.site.context()?, plugin, id, file).await
    }

    async fn client_signals(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
    ) -> ServiceResult<ClientSignals> {
        let ctx = self.site.context()?;
        let visit = ctx.visitors.of(scope)?;
        let keys = Keys::of(&ctx).await?;
        let today = ctx.clock.now().date_naive().to_string();
        let client = keys.client(plugin, visit.client());
        Ok(ClientSignals {
            hash: keys.digest("signals", &[&today, &client]),
            country: visit.country.clone(),
            last_hour: submissions(&ctx, plugin, &client, TimeDelta::hours(1)).await?,
            last_day: submissions(&ctx, plugin, &client, TimeDelta::days(1)).await?,
        })
    }

    async fn client_listed(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
        setting: &str,
    ) -> ServiceResult<bool> {
        let ctx = self.site.context()?;
        let Some(address) = ctx.visitors.of(scope)?.address else {
            return Ok(false);
        };
        let name = format!("{}.{setting}", crate::host::config_prefix(plugin));
        let listed = ctx.config.get(&name).await?.unwrap_or_default();
        let entries: Vec<&str> = match &listed {
            Value::String(text) => text.lines().collect(),
            Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        // A line that is no address (a comment, a heading) matches nobody.
        Ok(entries
            .into_iter()
            .filter_map(|entry| IpNetwork::parse(entry).ok())
            .any(|network| network.contains(address)))
    }

    async fn client_address(
        &self,
        _plugin: &Identifier,
        scope: &RequestScope,
    ) -> ServiceResult<String> {
        let ctx = self.site.context()?;
        let address = ctx.visitors.of(scope)?.address;
        address
            .map(|address| address.to_string())
            .ok_or_else(|| ServiceError::unavailable("the address is not known"))
    }

    async fn contact(&self, _plugin: &Identifier, account: &str) -> ServiceResult<Option<Contact>> {
        let ctx = self.site.context()?;
        let Ok(id) = Uuid::parse_str(account) else {
            return Ok(None);
        };
        let row: Option<(String, String, Option<Timestamp>)> = ctx
            .db
            .fetch_optional(
                &Query::select()
                    .columns(["username", "email", "email_verified_at"])
                    .from("users")
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await?;
        Ok(row.map(|(name, address, confirmed)| Contact {
            account: account.to_owned(),
            name,
            address: confirmed.map(|_| address),
        }))
    }

    async fn account_name(
        &self,
        _plugin: &Identifier,
        account: &str,
        reader: &str,
    ) -> ServiceResult<Option<String>> {
        let ctx = self.site.context()?;
        let (Ok(account), Ok(reader)) = (Uuid::parse_str(account), Uuid::parse_str(reader)) else {
            return Ok(None);
        };
        let reader = ctx.access.principal_for(Some(reader)).await?;
        if !crate::items::may_list_users(&reader) {
            return Ok(None);
        }
        match ctx.users.get(account).await {
            Ok(user) => Ok(Some(user.username)),
            Err(corlith_core::Error::NotFound(_)) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    async fn guest(
        &self,
        _plugin: &Identifier,
        guest_scope: &Identifier,
        scope: &RequestScope,
        create: bool,
    ) -> ServiceResult<Option<String>> {
        guests::id(&self.site.context()?, guest_scope, scope, create).await
    }

    async fn remember(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
        key: &str,
        days: u32,
    ) -> ServiceResult<()> {
        guests::remember(&self.site.context()?, plugin, scope, key, days).await
    }

    async fn remembered(
        &self,
        plugin: &Identifier,
        scope: &RequestScope,
        key: &str,
    ) -> ServiceResult<bool> {
        guests::remembered(&self.site.context()?, plugin, scope, key).await
    }

    async fn grant_file(&self, plugin: &Identifier, grant: FileGrant) -> ServiceResult<FileLink> {
        grants::grant(&self.site.context()?, plugin, &grant).await
    }

    async fn revoke_file(&self, plugin: &Identifier, id: &str) -> ServiceResult<bool> {
        grants::revoke(&self.site.context()?, plugin, id).await
    }

    async fn set_gate(&self, plugin: &Identifier, rules: Vec<GateRule>) -> ServiceResult<()> {
        gate::set(&self.site.context()?, plugin, rules).await
    }

    async fn set_short_link(&self, plugin: &Identifier, link: ShortLink) -> ServiceResult<()> {
        links::set_link(&self.site.context()?, plugin, link).await
    }

    async fn set_sitemap(&self, plugin: &Identifier, pages: Vec<SitemapPage>) -> ServiceResult<()> {
        sitemap::set(&self.site.context()?, plugin, pages).await
    }

    async fn remove_short_link(&self, plugin: &Identifier, path: &str) -> ServiceResult<bool> {
        links::remove_link(&self.site.context()?, plugin, path).await
    }
}

/// Delete what has ended.
pub async fn prune(ctx: &AppContext) -> Result<()> {
    uploads::prune(ctx).await?;
    let now = after(ctx, TimeDelta::zero());
    for (table, column, before) in [
        (SUBMISSIONS, "sent_at", after(ctx, -TimeDelta::days(1))),
        (SPENT, "until", now),
        (GRANTS, "until", now),
    ] {
        ctx.db
            .execute(
                &Query::delete()
                    .from_table(table)
                    .and_where(Expr::col(column).lte(before))
                    .to_owned(),
            )
            .await?;
    }
    Ok(())
}

/// Forget what is kept for `plugin`. The files it held can be read by nobody from here on; their
/// bytes go with the next [`prune`], as no storage takes part in a transaction.
pub(crate) async fn forget(db: &Db, plugin: &Identifier) -> Result<u64> {
    let mut gone = 0;
    for table in [SUBMISSIONS, GRANTS, LINKS, RULES] {
        gone += db
            .execute(
                &Query::delete()
                    .from_table(table)
                    .and_where(Expr::col("plugin").eq(plugin.as_str()))
                    .to_owned(),
            )
            .await?;
    }
    gone += db
        .execute(
            &Query::update()
                .table(UPLOADS)
                .value("name", "")
                .value("holder", Expr::val(None::<String>))
                .value("stored", false)
                .value("kept", false)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned(),
        )
        .await?;
    Ok(gone)
}

/// Whether a request only looks.
fn looks(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}
