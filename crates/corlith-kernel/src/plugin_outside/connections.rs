//! The site's accounts at other services (`[[connections]]`): an administrator signs in there
//! once (OAuth 2.0 with a code, RFC 6749), and the package's requests carry the access that
//! gives without the package ever holding it.
//!
//! * **Starting** takes the authority over plugins and a session that confirmed it is its
//!   account ([`require_step_up`]), and makes one attempt: a random state, of
//!   which only the digest is stored, bound to the connection and the administrator's account,
//!   good for ten minutes and for one answer; and a PKCE verifier (S256, RFC 7636), sealed.
//!   The provider is asked to answer at one exact address of this site ([`CALLBACK`]).
//! * **The answer** is taken from the same account only, and its attempt is deleted before
//!   anything is done with it, so an answer replayed, forged, late or meant for somebody else
//!   finds none. Which provider the code is sent to is what the attempt says.
//! * **Tokens** are sealed with the site's key for exactly their connection, shown nowhere and
//!   logged nowhere. They belong to the declaration the administrator saw: a version of the
//!   package that names other hosts, addresses or scopes has no connection until somebody signs
//!   in again.
//! * **Renewing** is done by one request at a time; a provider that says the access is over ends
//!   the connection.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::{Error, Identifier, Result, msg};
use corlith_db::schema::{Column, Table, Type};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Db, Timestamp};
use corlith_plugin::ServiceResult;
use corlith_plugin::outside::{Connection, ConnectionState};
use corlith_plugin::services::ServiceError;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::ask;
use crate::Principal;
use crate::context::AppContext;
use crate::governance::{Target, actions, plugins, require_step_up};

/// Where every provider sends the administrator back to.
pub const CALLBACK: &str = "/admin/plugin-connections/answer";
const TOKENS: &str = "plugin_connections";
const ATTEMPTS: &str = "plugin_connection_attempts";
const LABEL: &[u8] = b"corlith-plugin-connection-v1";
const ATTEMPT: TimeDelta = TimeDelta::minutes(10);
/// A token is renewed this long before it ends.
const EARLY: TimeDelta = TimeDelta::seconds(60);
/// How long one renewal may take before another request tries.
const RENEWING: TimeDelta = TimeDelta::seconds(30);
const WAIT: Duration = Duration::from_secs(15);
const MAX_ANSWER_BYTES: usize = 64 * 1024;

const fn text(max: u32) -> Type {
    Type::Text { max: Some(max) }
}

pub(crate) const TOKENS_TABLE: Table = Table::new(TOKENS)
    .columns(&[
        Column::new("plugin", text(64)),
        Column::new("name", text(64)),
        // The digest of the declaration it was made for.
        Column::new("declared", text(64)),
        // The sealed tokens; none once the access ended.
        Column::new("sealed", Type::Text { max: None }).nullable(),
        Column::new("renewing_until", Type::Timestamp).nullable(),
    ])
    .primary_key(&["plugin", "name"]);

pub(crate) const ATTEMPTS_TABLE: Table = Table::new(ATTEMPTS)
    .columns(&[
        Column::new("state", text(64)),
        Column::new("plugin", text(64)),
        Column::new("name", text(64)),
        Column::new("declared", text(64)),
        Column::new("account", Type::Uuid),
        Column::new("sealed", Type::Text { max: None }),
        Column::new("expires_at", Type::Timestamp),
    ])
    .primary_key(&["state"]);

#[derive(Serialize, Deserialize)]
struct Tokens {
    access: String,
    #[serde(default)]
    refresh: Option<String>,
    #[serde(default)]
    ends: Option<DateTime<Utc>>,
}

/// What a token endpoint answers (RFC 6749, section 5).
#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    token_type: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    error: String,
}

enum Exchanged {
    Tokens(Tokens),
    /// The provider says the code or the access is no longer good.
    Over,
}

fn digest(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn random() -> String {
    let mut bytes = [0_u8; 32];
    rand::fill(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn declared(connection: &Connection) -> Result<String> {
    Ok(digest(
        &serde_json::to_string(connection).map_err(Error::internal)?,
    ))
}

/// What a sealed value is bound to: tokens of one connection open as no other's, and never as
/// an attempt's verifier.
fn bound(kind: &str, plugin: &Identifier, name: &str) -> String {
    format!("{kind}:{plugin}:{name}")
}

async fn seal(ctx: &AppContext, bound: &str, value: &impl Serialize) -> Result<String> {
    let plain = serde_json::to_vec(value).map_err(Error::internal)?;
    let key = crate::plugin_secrets::key(ctx).await?;
    Ok(URL_SAFE_NO_PAD.encode(key.seal(LABEL, bound.as_bytes(), &plain)?))
}

async fn unseal<T: serde::de::DeserializeOwned>(
    ctx: &AppContext,
    bound: &str,
    sealed: &str,
) -> Result<Option<T>> {
    let key = crate::plugin_secrets::key(ctx).await?;
    let opened = URL_SAFE_NO_PAD
        .decode(sealed)
        .ok()
        .and_then(|sealed| key.open(LABEL, bound.as_bytes(), &sealed));
    Ok(opened.and_then(|plain| serde_json::from_slice(&plain).ok()))
}

fn answers_at(ctx: &AppContext) -> String {
    let base = ctx.settings.app.base_url.trim_end_matches('/');
    format!("{base}{CALLBACK}")
}

/// The connection `name` as the running version of `plugin` declares it.
async fn find(ctx: &AppContext, plugin: &Identifier, name: &str) -> Result<Connection> {
    let installed = ctx.plugins.manager().list().await?;
    installed
        .into_iter()
        .filter(|found| found.id == *plugin && found.active)
        .filter(|found| {
            found.status == corlith_plugin::PluginStatus::Enabled
                && found
                    .granted
                    .contains(&corlith_plugin::Capability::Connections)
        })
        .flat_map(|found| found.manifest.connections)
        .find(|connection| connection.name == name)
        .ok_or_else(|| Error::not_found("connection"))
}

/// What the provider gave the site: its id there, and the secret.
async fn client(
    ctx: &AppContext,
    plugin: &Identifier,
    connection: &Connection,
) -> Result<(String, String)> {
    let mut held = Vec::with_capacity(2);
    for setting in [&connection.client_id, &connection.client_secret] {
        let value = crate::host::setting(ctx, plugin, setting).await?;
        let value = value.and_then(|value| value.as_str().map(str::to_owned));
        held.push(value.filter(|value| !value.is_empty()).ok_or_else(|| {
            Error::invalid(
                "connection",
                msg!("kernel-plugin-connection-settings", setting = setting),
            )
        })?);
    }
    let secret = held.pop().unwrap_or_default();
    Ok((held.pop().unwrap_or_default(), secret))
}

type Row = (String, Option<String>);

async fn row(ctx: &AppContext, plugin: &Identifier, name: &str) -> Result<Option<Row>> {
    ctx.db
        .fetch_optional(
            &Query::select()
                .columns(["declared", "sealed"])
                .from(TOKENS)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("name").eq(name))
                .to_owned(),
        )
        .await
}

pub async fn state(
    ctx: &AppContext,
    plugin: &Identifier,
    connection: &Connection,
) -> Result<ConnectionState> {
    let row = row(ctx, plugin, &connection.name).await?;
    Ok(match row {
        Some((made_for, sealed)) if made_for == declared(connection)? => match sealed {
            Some(_) => ConnectionState::Connected,
            None => ConnectionState::Ended,
        },
        _ => ConnectionState::None,
    })
}

/// One connection as the plugins page shows it.
#[derive(Debug, Clone, Serialize)]
pub struct Shown {
    pub name: String,
    pub title: String,
    pub state: ConnectionState,
    /// The hosts its requests go to.
    pub hosts: Vec<String>,
    /// What to register with the provider as the address of the answer.
    pub answers_at: String,
}

pub async fn shown(
    ctx: &AppContext,
    plugin: &Identifier,
    connections: &[Connection],
) -> Result<Vec<Shown>> {
    let mut out = Vec::with_capacity(connections.len());
    for connection in connections {
        out.push(Shown {
            name: connection.name.clone(),
            title: connection.title.clone(),
            state: state(ctx, plugin, connection).await?,
            hosts: connection.hosts.clone(),
            answers_at: answers_at(ctx),
        });
    }
    Ok(out)
}

/// Begin to sign in: the address of the provider to send `principal` to, once.
pub async fn begin(
    ctx: &AppContext,
    principal: &Principal,
    plugin: &Identifier,
    name: &str,
) -> Result<String> {
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    plugins::may_administer(ctx, principal).await?;
    // What the site can do at the other service is about to be lent to the package.
    require_step_up(&principal.actor())?;
    let connection = find(ctx, plugin, name).await?;
    let (client_id, _) = client(ctx, plugin, &connection).await?;
    let (state, verifier) = (random(), random());
    let sealed = seal(ctx, &bound("attempt", plugin, name), &verifier).await?;
    let now = ctx.clock.now();
    ctx.db
        .execute(
            &Query::insert()
                .into_table(ATTEMPTS)
                .columns([
                    "state",
                    "plugin",
                    "name",
                    "declared",
                    "account",
                    "sealed",
                    "expires_at",
                ])
                .values([
                    digest(&state).into(),
                    plugin.as_str().into(),
                    name.into(),
                    declared(&connection)?.into(),
                    account.into(),
                    sealed.into(),
                    Timestamp::saturating(now + ATTEMPT).into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = reqwest::Url::parse(&connection.authorize_url).map_err(Error::internal)?;
    let mut query = url.query_pairs_mut();
    query
        .append_pair("response_type", "code")
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", &answers_at(ctx))
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    if !connection.scopes.is_empty() {
        query.append_pair("scope", &connection.scopes.join(" "));
    }
    drop(query);
    Ok(url.into())
}

fn no_attempt() -> Error {
    Error::invalid("connection", msg!("kernel-plugin-connection-attempt"))
}

/// Take the provider's answer: which package and connection now has access.
pub async fn finish(
    ctx: &AppContext,
    principal: &Principal,
    state: &str,
    code: &str,
) -> Result<(Identifier, String)> {
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    plugins::may_administer(ctx, principal).await?;
    let state = digest(state);
    let found: Option<(String, String, String, Uuid, String, Timestamp)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns([
                    "plugin",
                    "name",
                    "declared",
                    "account",
                    "sealed",
                    "expires_at",
                ])
                .from(ATTEMPTS)
                .and_where(Expr::col("state").eq(state.as_str()))
                .to_owned(),
        )
        .await?;
    let (plugin, name, made_for, by, sealed, expires) = found.ok_or_else(no_attempt)?;
    // Somebody else's attempt is left for them to finish.
    if by != account {
        return Err(no_attempt());
    }
    // Whoever deletes it has it: a second answer finds nothing.
    let taken = ctx
        .db
        .execute(
            &Query::delete()
                .from_table(ATTEMPTS)
                .and_where(Expr::col("state").eq(state.as_str()))
                .to_owned(),
        )
        .await?;
    if taken != 1 || expires.as_datetime() <= ctx.clock.now() || code.is_empty() {
        return Err(no_attempt());
    }
    let plugin = Identifier::new(plugin)?;
    let connection = find(ctx, &plugin, &name).await?;
    // Another version by now: its declaration is not what they agreed to.
    if declared(&connection)? != made_for {
        return Err(no_attempt());
    }
    let verifier: String = unseal(ctx, &bound("attempt", &plugin, &name), &sealed)
        .await?
        .ok_or_else(no_attempt)?;
    let asked = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", &answers_at(ctx)),
        ("code_verifier", &verifier),
    ];
    let Exchanged::Tokens(tokens) = exchange(ctx, &plugin, &connection, &asked).await? else {
        return Err(no_attempt());
    };
    let sealed = seal(ctx, &bound("tokens", &plugin, &name), &tokens).await?;
    let lock = ctx.governance.lock().await?;
    lock.db()
        .execute(
            &Query::insert()
                .into_table(TOKENS)
                .columns(["plugin", "name", "declared", "sealed", "renewing_until"])
                .values([
                    plugin.as_str().into(),
                    name.as_str().into(),
                    made_for.into(),
                    Some(sealed).into(),
                    Option::<Timestamp>::None.into(),
                ])
                .map_err(Error::internal)?
                .on_conflict(corlith_db::upsert(
                    &["plugin", "name"],
                    &["declared", "sealed", "renewing_until"],
                ))
                .to_owned(),
        )
        .await?;
    lock.record(
        &principal.actor(),
        actions::PLUGIN_SETTINGS,
        Target::plugin(plugin.as_str()),
        json!({ "connection": name, "connected": true }),
    )
    .await?;
    lock.release().await?;
    Ok((plugin, name))
}

/// Forget the access: the package has none any more. Whether there was any.
pub async fn disconnect(
    ctx: &AppContext,
    principal: &Principal,
    plugin: &Identifier,
    name: &str,
) -> Result<bool> {
    plugins::may_administer(ctx, principal).await?;
    let lock = ctx.governance.lock().await?;
    let gone = lock
        .db()
        .execute(
            &Query::delete()
                .from_table(TOKENS)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("name").eq(name))
                .to_owned(),
        )
        .await?;
    if gone > 0 {
        lock.record(
            &principal.actor(),
            actions::PLUGIN_SETTINGS,
            Target::plugin(plugin.as_str()),
            json!({ "connection": name, "connected": false }),
        )
        .await?;
    }
    lock.release().await?;
    Ok(gone > 0)
}

/// Ask the connection's token endpoint. The secret goes in the header RFC 6749 names, which
/// every provider has to take.
async fn exchange(
    ctx: &AppContext,
    plugin: &Identifier,
    connection: &Connection,
    asked: &[(&str, &str)],
) -> Result<Exchanged> {
    let (id, secret) = client(ctx, plugin, connection).await?;
    let form = |pairs: &[(&str, &str)]| {
        let mut out = reqwest::Url::parse("https://form.invalid/").map_err(Error::internal)?;
        out.query_pairs_mut().extend_pairs(pairs);
        Ok::<_, Error>(out.query().unwrap_or_default().to_owned())
    };
    let encoded = |text: &str| {
        let pair = form(&[("v", text)])?;
        Ok::<_, Error>(pair.get(2..).unwrap_or_default().to_owned())
    };
    let basic = STANDARD.encode(format!("{}:{}", encoded(&id)?, encoded(&secret)?));
    let headers = vec![
        ("authorization".to_owned(), format!("Basic {basic}")),
        ("accept".to_owned(), "application/json".to_owned()),
        (
            "content-type".to_owned(),
            "application/x-www-form-urlencoded".to_owned(),
        ),
    ];
    let body = form(asked)?.into_bytes();
    let url = &connection.token_url;
    let answered = ask(ctx, "POST", url, headers, body, MAX_ANSWER_BYTES, WAIT).await?;
    // Never logged: an answer may hold tokens.
    let unusable = || Error::plugin("the provider gave no usable answer");
    let answer: Answer = serde_json::from_slice(&answered.body).map_err(|_| unusable())?;
    if answer.error == "invalid_grant" {
        return Ok(Exchanged::Over);
    }
    let usable = answered.status == 200
        && answer.token_type.eq_ignore_ascii_case("bearer")
        && answer.access_token.len() >= 8
        && answer.access_token.bytes().all(|b| b.is_ascii_graphic());
    if !usable {
        return Err(unusable());
    }
    let now = ctx.clock.now();
    let ends = answer
        .expires_in
        .map(|seconds| now + TimeDelta::seconds(seconds.clamp(0, 10 * 365 * 86_400)));
    Ok(Exchanged::Tokens(Tokens {
        access: answer.access_token,
        refresh: answer.refresh_token,
        ends,
    }))
}

fn signed_out() -> ServiceError {
    ServiceError::unavailable("nobody is signed in there")
}

async fn store(
    ctx: &AppContext,
    plugin: &Identifier,
    name: &str,
    // The value it takes the place of: a sign-in or sign-out meanwhile stands.
    before: &str,
    sealed: Option<String>,
) -> Result<()> {
    ctx.db
        .execute(
            &Query::update()
                .table(TOKENS)
                .value("sealed", sealed)
                .value("renewing_until", Option::<Timestamp>::None)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("name").eq(name))
                .and_where(Expr::col("sealed").eq(before))
                .to_owned(),
        )
        .await
        .map(drop)
}

/// Whether this request is the one that renews.
async fn claim(ctx: &AppContext, plugin: &Identifier, name: &str, held: &str) -> Result<bool> {
    let now = ctx.clock.now();
    let claimed = ctx
        .db
        .execute(
            &Query::update()
                .table(TOKENS)
                .value("renewing_until", Timestamp::saturating(now + RENEWING))
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("name").eq(name))
                .and_where(Expr::col("sealed").eq(held))
                .and_where(
                    Expr::col("renewing_until")
                        .is_null()
                        .or(Expr::col("renewing_until").lte(Timestamp::saturating(now))),
                )
                .to_owned(),
        )
        .await?;
    Ok(claimed == 1)
}

pub(crate) async fn token(
    ctx: &AppContext,
    plugin: &Identifier,
    connection: &Connection,
) -> ServiceResult<String> {
    let name = &connection.name;
    // Another request may be renewing it: its result is waited for a little.
    for _ in 0..25 {
        let found = row(ctx, plugin, name).await?;
        let (made_for, sealed) = found.ok_or_else(signed_out)?;
        let sealed = sealed.ok_or_else(signed_out)?;
        if made_for != declared(connection)? {
            return Err(signed_out());
        }
        let tokens: Tokens = unseal(ctx, &bound("tokens", plugin, name), &sealed)
            .await?
            .ok_or_else(signed_out)?;
        let now = ctx.clock.now();
        if tokens.ends.is_none_or(|ends| now + EARLY < ends) {
            return Ok(tokens.access);
        }
        let Some(refresh) = &tokens.refresh else {
            store(ctx, plugin, name, &sealed, None).await?;
            return Err(signed_out());
        };
        if !claim(ctx, plugin, name, &sealed).await? {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        }
        let asked = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
        ];
        return match exchange(ctx, plugin, connection, &asked).await? {
            Exchanged::Over => {
                store(ctx, plugin, name, &sealed, None).await?;
                Err(signed_out())
            }
            Exchanged::Tokens(mut renewed) => {
                // A provider that keeps the refresh token does not send it again.
                renewed.refresh = renewed.refresh.or(tokens.refresh);
                let access = renewed.access.clone();
                let new = seal(ctx, &bound("tokens", plugin, name), &renewed).await?;
                store(ctx, plugin, name, &sealed, Some(new)).await?;
                Ok(access)
            }
        };
    }
    Err(ServiceError::unavailable("the access is being renewed"))
}

/// Delete the attempts nobody finished in time. How many went.
pub(crate) async fn prune(ctx: &AppContext) -> Result<u64> {
    let now = Timestamp::saturating(ctx.clock.now());
    ctx.db
        .execute(
            &Query::delete()
                .from_table(ATTEMPTS)
                .and_where(Expr::col("expires_at").lte(now))
                .to_owned(),
        )
        .await
}

/// Delete the attempts of `accounts` (a person's, being erased).
pub(crate) async fn forget_accounts(ctx: &AppContext, accounts: &[Uuid]) -> Result<u64> {
    ctx.db
        .execute(
            &Query::delete()
                .from_table(ATTEMPTS)
                .and_where(Expr::col("account").is_in(accounts.iter().copied()))
                .to_owned(),
        )
        .await
}

pub(crate) async fn forget(db: &Db, plugin: &Identifier) -> Result<u64> {
    let mut gone = 0;
    for table in [TOKENS, ATTEMPTS] {
        gone += db
            .execute(
                &Query::delete()
                    .from_table(table)
                    .and_where(Expr::col("plugin").eq(plugin.as_str()))
                    .to_owned(),
            )
            .await?;
    }
    Ok(gone)
}
