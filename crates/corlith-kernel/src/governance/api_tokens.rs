//! API tokens (`corlith_api::token`) through the authority gate.
//!
//! A token is a credential: whoever holds it acts as its owner (narrowed to its scope) until
//! it expires or is revoked. So making and revoking one are authority changes: under the
//! gate's lock, in one transaction with an audit record (`api.token.create`,
//! `api.token.revoke`), and `api_tokens` is one of the [`super::AUTHORITY_TABLES`] (no other
//! code writes it; reading it is this module's too).
//!
//! # Rules
//!
//! * **For oneself.** A signed-in account makes tokens for itself with `api.tokens.own`
//!   ([`API_TOKENS_OWN`]); the admin interface asks for the password again first (a stolen
//!   session cannot mint a lasting credential).
//! * **For another account** only with full authority (an administrator, the command line):
//!   a token for someone else is the power to act as them.
//! * **Scope.** Optional; each entry a declared permission the owner holds when the token is
//!   made. Whatever the scope says, a request made with the token holds only what the owner
//!   holds at that moment (`corlith_api::token::effective_principal`).
//! * **Lifetime.** Every token expires (default 90 days, at most 365). A token also stops
//!   when its owner's credentials change — a new password or address, a new status or new
//!   roles bump the account's credential epoch, which ends sessions and API tokens alike —
//!   and when its owner is blocked or deleted (deleting the account deletes its tokens).
//! * **Revoking.** The owner may always revoke their own tokens; others' need
//!   `api.tokens.administer` (restricted) or full authority. Someone who may not see a token
//!   is told it does not exist.
//! * **No authority through the gate.** A request authenticated by a token never reaches
//!   the gate with the owner's authority: the web API offers no operation that changes
//!   authority (the one gate entry it calls, [`revoke`] of the request's own token, only
//!   reduces it), and a token's principal never carries the administrator flag.
//! * **An agent's token** ([`super::agents`]) is one of these, of its owner's account, that names
//!   the agent (`agent_id`) and always has a scope; every rule above holds for it.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use corlith_api::shape::TokenRecord;
use corlith_api::token::{self, Presented, TokenKey, TokenText};
use corlith_core::{Error, Message, Result, msg};
use corlith_db::schema::{
    Column, ForeignKey, Index, Migration, OnDelete, Step, Table, Type, Unique,
};
use corlith_db::sea_query::{Expr, ExprTrait, Func, Order, Query, SelectStatement};
use corlith_db::{Db, Timestamp};
use serde_json::json;
use uuid::Uuid;

use super::credentials::Subject;
use super::{Actor, Authority, GovernanceLock, Plan, Target, authority, no_authority, said};
use crate::context::AppContext;

/// Who may make tokens for themselves (declared by the kernel's `api` module).
pub const API_TOKENS_OWN: &str = "api.tokens.own";
/// Who may see and revoke every account's tokens (restricted).
pub const API_TOKENS_ADMINISTER: &str = "api.tokens.administer";
/// Audit actions.
pub const TOKEN_CREATE: crate::governance::AuditAction =
    crate::governance::actions::API_TOKEN_CREATE;
pub const TOKEN_REVOKE: crate::governance::AuditAction =
    crate::governance::actions::API_TOKEN_REVOKE;

/// Why a token is not made for another account.
pub const OTHERS_ONLY_BY_ADMINS: &str =
    "Only administrators can make API tokens for another account.";

/// The message of [`OTHERS_ONLY_BY_ADMINS`], shown in the language of the request.
pub fn others_only_by_admins() -> Message {
    msg!("kernel-api-tokens-others-only-by-admins")
}

/// The tokens table (an authority table).
pub const TOKENS_TABLE: &str = "api_tokens";
/// When each token was last used (written on the request path, not authority).
pub const USE_TABLE: &str = "api_token_use";
/// Results of creates sent with an `Idempotency-Key`.
pub const IDEMPOTENCY_TABLE: &str = "api_idempotency";

const TOKENS: Table = Table::new(TOKENS_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("prefix", Type::Text { max: Some(12) }),
        Column::new("digest", Type::Text { max: Some(64) }),
        Column::new("user_id", Type::Uuid),
        Column::new("name", Type::Text { max: Some(80) }),
        // Space-separated permission ids; null: everything the owner may do.
        Column::new("scopes", Type::Text { max: None }).nullable(),
        Column::new("credential_epoch", Type::BigInt),
        Column::new("created_by", Type::Uuid).nullable(),
        Column::new("created_at", Type::Timestamp),
        Column::new("expires_at", Type::Timestamp),
        Column::new("revoked_at", Type::Timestamp).nullable(),
        Column::new("revoked_by", Type::Uuid).nullable(),
    ])
    .primary_key(&["id"])
    .uniques(&[Unique::new("api_tokens_prefix_key", &["prefix"])])
    .foreign_keys(&[
        ForeignKey::new("api_tokens_user_fk", &["user_id"], "users", &["id"])
            .on_delete(OnDelete::Cascade),
    ]);

const USE: Table = Table::new(USE_TABLE)
    .columns(&[
        Column::new("token_id", Type::Uuid),
        Column::new("last_used_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["token_id"])
    .foreign_keys(&[ForeignKey::new(
        "api_token_use_token_fk",
        &["token_id"],
        TOKENS_TABLE,
        &["id"],
    )
    .on_delete(OnDelete::Cascade)]);

const IDEMPOTENCY: Table = Table::new(IDEMPOTENCY_TABLE)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("user_id", Type::Uuid),
        Column::new("idempotency_key", Type::Text { max: Some(64) }),
        Column::new("request_digest", Type::Text { max: Some(64) }),
        // Null while the create runs.
        Column::new("status", Type::Int).nullable(),
        Column::new("response", Type::Text { max: None }).nullable(),
        Column::new("created_at", Type::Timestamp),
    ])
    .primary_key(&["id"])
    .uniques(&[Unique::new(
        "api_idempotency_key",
        &["user_id", "idempotency_key"],
    )])
    .foreign_keys(&[
        ForeignKey::new("api_idempotency_user_fk", &["user_id"], "users", &["id"])
            .on_delete(OnDelete::Cascade),
    ]);

/// The web API's schema (applied by the kernel's `api` module).
pub const SCHEMA: &[Migration] = &[
    Migration::new(
        crate::api::API_MODULE,
        "0001_create_api_tokens",
        &[
            Step::CreateTable(TOKENS),
            Step::CreateIndex(Index::new(
                "api_tokens_user_idx",
                TOKENS_TABLE,
                &["user_id"],
            )),
            Step::CreateTable(USE),
            Step::CreateTable(IDEMPOTENCY),
            Step::CreateIndex(Index::new(
                "api_idempotency_created_idx",
                IDEMPOTENCY_TABLE,
                &["created_at"],
            )),
        ],
    ),
    // Thirty-ninth review AF7: the token whose request made a token (null: made by an account
    // or the operator), so a token a token made is revoked with it.
    Migration::new(
        crate::api::API_MODULE,
        "0002_token_parent",
        &[
            Step::AddColumn {
                table: TOKENS_TABLE,
                column: Column::new("parent_id", Type::Uuid).nullable(),
            },
            Step::CreateIndex(Index::new(
                "api_tokens_parent_idx",
                TOKENS_TABLE,
                &["parent_id"],
            )),
        ],
    ),
    // Agents, their budgets' counters, and the agent a token was made for (null: the account's
    // own). No foreign key: an agent's row is never removed.
    Migration::new(
        crate::api::API_MODULE,
        "0003_agents",
        &[
            Step::CreateTable(super::agents::AGENTS),
            Step::CreateIndex(super::agents::OWNER_INDEX),
            Step::CreateTable(super::agents::USE),
            Step::AddColumn {
                table: TOKENS_TABLE,
                column: Column::new("agent_id", Type::Uuid).nullable(),
            },
            Step::CreateIndex(Index::new(
                "api_tokens_agent_idx",
                TOKENS_TABLE,
                &["agent_id"],
            )),
        ],
    ),
];

/// Key/value namespace and key of the site's token digest key.
pub(crate) const KEY_NAMESPACE: &str = "api";
pub(crate) const KEY_NAME: &str = "token_key";

/// The site's token digest key: random, made once (under the gate's lock, so two instances
/// starting at once agree) and kept in the kernel's key/value store.
pub async fn token_key(ctx: &AppContext) -> Result<TokenKey> {
    super::site_key(
        ctx,
        KEY_NAMESPACE,
        KEY_NAME,
        TokenKey::from_hex,
        TokenKey::generate,
        TokenKey::to_hex,
    )
    .await
}

/// Under the caller's lock: revoke every API token not revoked yet (their digests were made
/// under a key that is being replaced, `super::reset_site_key`). Returns how many.
pub(crate) async fn revoke_all(lock: &GovernanceLock) -> Result<u64> {
    lock.db()
        .execute(
            &Query::update()
                .table(TOKENS_TABLE)
                .value("revoked_at", Timestamp::now())
                .and_where(Expr::col("revoked_at").is_null())
                .to_owned(),
        )
        .await
}

/// What [`create`] makes.
#[derive(Debug, Clone)]
pub struct NewToken {
    pub owner: Uuid,
    pub name: String,
    /// `None`: everything the owner may do.
    pub scopes: Option<Vec<String>>,
    /// Lifetime in days (default 90, at most 365).
    pub expires_in_days: Option<i64>,
}

/// A made token: its record, and its text, shown once.
#[derive(Debug, Clone)]
pub struct Created {
    pub record: TokenRecord,
    pub token: TokenText,
}

/// A stored token found for a presented one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authenticated {
    pub id: Uuid,
    pub prefix: String,
    pub name: String,
    pub owner: Uuid,
    pub scopes: Option<Vec<String>>,
    /// The owner's credential epoch when the token was made.
    pub credential_epoch: i64,
    pub expires_at: DateTime<Utc>,
    /// The agent it was made for, when it is an agent's.
    pub agent: Option<Uuid>,
}

type Row = (
    Uuid,
    String,
    Uuid,
    String,
    Option<String>,
    Timestamp,
    Timestamp,
    Option<Timestamp>,
    Option<Uuid>,
);

/// What [`unspent`] reads of a token: id, prefix, digest, owner, name, scopes, credential
/// epoch, expiry, revocation, agent.
type Stored = (
    Uuid,
    String,
    String,
    Uuid,
    String,
    Option<String>,
    i64,
    Timestamp,
    Option<Timestamp>,
    Option<Uuid>,
);

const ROW: [&str; 9] = [
    "id",
    "prefix",
    "user_id",
    "name",
    "scopes",
    "created_at",
    "expires_at",
    "revoked_at",
    "agent_id",
];

fn split_scopes(scopes: Option<String>) -> Option<Vec<String>> {
    scopes.map(|text| text.split_whitespace().map(str::to_owned).collect())
}

fn record(row: Row, owner: Option<String>, last_used_at: Option<DateTime<Utc>>) -> TokenRecord {
    let (id, prefix, owner_id, name, scopes, created_at, expires_at, revoked_at, agent) = row;
    TokenRecord {
        id,
        prefix: token::display_prefix(&prefix),
        name,
        owner_id,
        owner,
        scopes: split_scopes(scopes),
        created_at: created_at.as_datetime(),
        expires_at: expires_at.as_datetime(),
        last_used_at,
        revoked_at: revoked_at.map(|at| at.as_datetime()),
        agent,
    }
}

/// Make a token (see the module's rules). `actor` is who asks (audited).
pub async fn create(ctx: &AppContext, actor: &Actor, new: NewToken) -> Result<Created> {
    // A session alone mints no lasting credential (F10; sixteenth review G4).
    super::require_step_up(actor)?;
    make(ctx, actor, Holder::Account, new).await
}

/// Whom a token is made for.
#[derive(Debug, Clone, Copy)]
enum Holder {
    /// The account itself.
    Account,
    /// An agent: the token is its owner's, and names it.
    Agent(Uuid),
}

/// Make a token for agent `id` ([`super::agents::create_token`]): the same token, by the same
/// steps, of its owner's account. Who may is the agent's rule and not `api.tokens.own`.
pub(super) async fn create_for_agent(
    ctx: &AppContext,
    actor: &Actor,
    id: Uuid,
    new: super::agents::NewAgentToken,
) -> Result<Created> {
    super::require_step_up(actor)?;
    let new = NewToken {
        // Read under the lock.
        owner: Uuid::nil(),
        name: new.name,
        scopes: Some(new.scopes),
        expires_in_days: new.expires_in_days,
    };
    make(ctx, actor, Holder::Agent(id), new).await
}

async fn make(
    ctx: &AppContext,
    actor: &Actor,
    holder: Holder,
    mut new: NewToken,
) -> Result<Created> {
    super::agents::refuse_agent(actor)?;
    let name = token::check_name(&new.name)?;
    let now = Utc::now();
    let expires_at = token::expiry(now, new.expires_in_days)?;
    let key = token_key(ctx).await?;
    if actor.is_powerless() {
        return Err(Error::access_denied(said(no_authority())));
    }
    let lock = ctx.governance.lock().await?;
    let plan = Plan::current(&lock).await?;
    let authority = authority(&lock, &plan, actor).await?;
    let agent = match holder {
        Holder::Account => None,
        Holder::Agent(id) => {
            let (agent, owner) = super::agents::token_holder(&lock, actor, id).await?;
            new.owner = owner;
            Some((id, agent))
        }
    };
    // A narrowed actor minting for its own account holds `api.tokens.own` within its ceiling
    // (its authority is narrowed), and what it mints is held to that ceiling below.
    let for_self = actor.user_id() == Some(new.owner);
    match (&authority, for_self) {
        (Authority::Nothing, _) => return Err(Error::access_denied(said(no_authority()))),
        // `token_holder` decided.
        _ if agent.is_some() => {}
        (Authority::Full, _) => {}
        (Authority::Limited(held), true) if held.contains(API_TOKENS_OWN) => {}
        (Authority::Limited(_), true) => {
            return Err(Error::access_denied(said(msg!(
                "kernel-api-tokens-needs-permission",
                permission = API_TOKENS_OWN
            ))));
        }
        (Authority::Limited(_), false) => {
            return Err(Error::access_denied(said(others_only_by_admins())));
        }
    }
    let owner = match lock.users.get(new.owner).await {
        Ok(owner) if owner.is_active() => owner,
        Ok(_) | Err(Error::NotFound(_)) => {
            return Err(Error::invalid(
                "owner",
                msg!("kernel-api-tokens-active-only"),
            ));
        }
        Err(error) => return Err(error),
    };
    // A credential is never wider than the actor that asks for it (thirty-eighth review AE2):
    // an actor a ceiling narrows mints only scoped tokens, each scope within both what the
    // owner holds and what the actor itself may do now.
    let scopes = match &new.scopes {
        None if actor.is_narrowed() => {
            return Err(Error::access_denied(said(msg!(
                "kernel-api-tokens-narrowed-needs-scopes"
            ))));
        }
        None => None,
        Some(requested) => {
            let (is_admin, held) = plan.actor(&lock, owner.id).await?.unwrap_or_default();
            Some(token::check_scopes(
                requested,
                |permission| lock.permissions.contains(permission),
                |permission| (is_admin || held.contains(permission)) && authority.holds(permission),
            )?)
        }
    };
    let db = lock.db();
    // A token made by a request that came with a token is that token's child (thirty-ninth
    // review AF7): it expires no later than its parent and is revoked with it, so a token
    // cannot outlive — by a successor of its own making — the revocation or expiry of the one
    // that made it.
    //
    // Parentage follows the narrowing (forty-first review AH9): an actor narrowed to less than
    // its account acts for a credential, and what it mints descends from that credential. One
    // narrowed with no token in its origin (a detached actor, a later delegated one) has nothing
    // to descend from, so it mints nothing — never an unparented token that outlives whatever
    // narrowed it.
    let parent = match actor.origin().token {
        None if actor.is_narrowed() => {
            return Err(Error::access_denied(said(no_authority())));
        }
        Some(parent) => {
            let found: Option<(Timestamp, Option<Timestamp>)> = db
                .fetch_optional(
                    &Query::select()
                        .columns(["expires_at", "revoked_at"])
                        .from(TOKENS_TABLE)
                        .and_where(Expr::col("id").eq(parent))
                        .to_owned(),
                )
                .await?;
            match found {
                Some((expires, None)) if expires.as_datetime() > now => {
                    Some((parent, expires.as_datetime()))
                }
                _ => return Err(Error::access_denied(said(no_authority()))),
            }
        }
        None => None,
    };
    let expires_at = match parent {
        Some((_, parent_expires)) => Ord::min(expires_at, parent_expires),
        None => expires_at,
    };
    let (active,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("id")))
                .from(TOKENS_TABLE)
                .and_where(Expr::col("user_id").eq(owner.id))
                .and_where(Expr::col("revoked_at").is_null())
                .and_where(Expr::col("expires_at").gt(Timestamp::from_datetime(now)?))
                .to_owned(),
        )
        .await?;
    if u64::try_from(active).unwrap_or(u64::MAX) >= token::MAX_ACTIVE_PER_ACCOUNT {
        return Err(Error::invalid(
            "name",
            msg!(
                "kernel-api-tokens-too-many",
                max = token::MAX_ACTIVE_PER_ACCOUNT
            ),
        ));
    }
    let epoch = lock.users.credential_epoch(owner.id).await?;
    let id = Uuid::now_v7();
    let created_at = Timestamp::from_datetime(now)?;
    let expires = Timestamp::from_datetime(expires_at)?;
    let (prefix, text, secret) = token::generate();
    db.execute(
        &Query::insert()
            .into_table(TOKENS_TABLE)
            .columns([
                "id",
                "prefix",
                "digest",
                "user_id",
                "name",
                "scopes",
                "credential_epoch",
                "created_by",
                "created_at",
                "expires_at",
                "parent_id",
                "agent_id",
            ])
            .values([
                id.into(),
                prefix.clone().into(),
                key.digest(&prefix, &secret).into(),
                owner.id.into(),
                name.clone().into(),
                scopes.as_ref().map(|scopes| scopes.join(" ")).into(),
                epoch.into(),
                actor.user_id().into(),
                created_at.into(),
                expires.into(),
                parent.map(|(parent, _)| parent).into(),
                agent.as_ref().map(|(id, _)| *id).into(),
            ])
            .map_err(Error::internal)?
            .to_owned(),
    )
    .await?;
    db.execute(
        &Query::insert()
            .into_table(USE_TABLE)
            .columns(["token_id", "last_used_at"])
            .values([id.into(), Option::<Timestamp>::None.into()])
            .map_err(Error::internal)?
            .to_owned(),
    )
    .await?;
    let display = token::display_prefix(&prefix);
    lock.record(
        actor,
        TOKEN_CREATE,
        Target::of("api_token", display.clone()),
        json!({
            "token": id,
            "prefix": display,
            "owner": { "id": owner.id, "username": owner.username },
            "name": name,
            "scopes": scopes,
            "expires_at": expires_at,
            "parent": parent.map(|(parent, _)| parent),
            "agent": agent.as_ref().map(|(id, name)| json!({ "id": id, "name": name })),
        }),
    )
    .await?;
    lock.release().await?;
    Ok(Created {
        record: TokenRecord {
            id,
            prefix: display,
            name,
            owner_id: owner.id,
            owner: Some(owner.username),
            scopes,
            created_at: created_at.as_datetime(),
            expires_at: expires.as_datetime(),
            last_used_at: None,
            revoked_at: None,
            agent: agent.map(|(id, _)| id),
        },
        token: text,
    })
}

/// Revoke token `id` (see the module's rules); revoking a revoked token changes nothing.
pub async fn revoke(ctx: &AppContext, actor: &Actor, id: Uuid) -> Result<TokenRecord> {
    if actor.is_powerless() {
        return Err(Error::access_denied(said(no_authority())));
    }
    let lock = ctx.governance.lock().await?;
    let db = lock.db();
    let row: Option<Row> = db
        .fetch_optional(
            &Query::select()
                .columns(ROW)
                .from(TOKENS_TABLE)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    let Some(row) = row else {
        return Err(Error::not_found("API token"));
    };
    let owner_id = row.2;
    // Its own account's token, by an actor that stands for the whole account, or the very token
    // a narrowed actor acts with (giving it up narrows nothing it should keep); anyone else needs
    // the authority to administer tokens (thirty-eighth review AE2).
    let own = actor.is_unnarrowed_self(owner_id)
        || (actor.user_id() == Some(owner_id) && actor.origin().token == Some(id));
    if !own {
        let plan = Plan::current(&lock).await?;
        match authority(&lock, &plan, actor).await? {
            Authority::Full => {}
            Authority::Limited(held) if held.contains(API_TOKENS_ADMINISTER) => {}
            // Someone who may not manage it is told it does not exist.
            _ => return Err(Error::not_found("API token")),
        }
    }
    let owner = lock
        .users
        .get(owner_id)
        .await
        .ok()
        .map(|user| user.username);
    let mut revoked = record(row, owner, None);
    let now = Timestamp::now();
    let already = revoked.revoked_at.is_some();
    if !already {
        db.execute(
            &Query::update()
                .table(TOKENS_TABLE)
                .value("revoked_at", now)
                .value("revoked_by", actor.user_id())
                .and_where(Expr::col("id").eq(id))
                .and_where(Expr::col("revoked_at").is_null())
                .to_owned(),
        )
        .await?;
    }
    // Every token it made, and theirs, go with it (thirty-ninth review AF7), each naming who
    // revoked it — also when the token itself was revoked already (forty-first review AH9: a
    // descendant left unrevoked, by rows restored from a backup, is swept all the same).
    let descendants = revoke_descendants(&db, id, now, actor.user_id()).await?;
    if already && descendants.is_empty() {
        lock.release().await?;
        return Ok(revoked);
    }
    lock.record(
        actor,
        TOKEN_REVOKE,
        Target::of("api_token", revoked.prefix.clone())
            .about(descendants.iter().copied().chain([id]).map(Subject::Token)),
        json!({
            "token": id,
            "prefix": revoked.prefix,
            "owner": { "id": owner_id, "username": revoked.owner },
            "name": revoked.name,
            "with": descendants,
        }),
    )
    .await?;
    lock.release().await?;
    if !already {
        revoked.revoked_at = Some(now.as_datetime());
    }
    Ok(revoked)
}

/// Revoke, at `now` and by account `by`, every token not revoked yet below token `id` in its tree
/// — whatever the state of the tokens between: their ids. In the caller's transaction, under the
/// gate's lock.
async fn revoke_descendants(
    db: &Db,
    id: Uuid,
    now: Timestamp,
    by: Option<Uuid>,
) -> Result<Vec<Uuid>> {
    // The whole tree, whatever each entry's state (forty-second review AI10: a descendant
    // restored unrevoked under a revoked one is swept too), each entry once — a cycle written by
    // hand ends too.
    let mut seen = std::collections::BTreeSet::from([id]);
    let mut unrevoked = Vec::new();
    let mut parents = vec![id];
    while !parents.is_empty() {
        let children: Vec<(Uuid, Option<Timestamp>)> = db
            .fetch_all(
                &Query::select()
                    .columns(["id", "revoked_at"])
                    .from(TOKENS_TABLE)
                    .and_where(Expr::col("parent_id").is_in(parents.clone()))
                    .to_owned(),
            )
            .await?;
        parents = Vec::new();
        for (child, revoked_at) in children {
            if seen.insert(child) {
                parents.push(child);
                if revoked_at.is_none() {
                    unrevoked.push(child);
                }
            }
        }
    }
    for chunk in unrevoked.chunks(500) {
        db.execute(
            &Query::update()
                .table(TOKENS_TABLE)
                .value("revoked_at", now)
                .value("revoked_by", by)
                .and_where(Expr::col("id").is_in(chunk.iter().copied()))
                .and_where(Expr::col("revoked_at").is_null())
                .to_owned(),
        )
        .await?;
    }
    Ok(unrevoked)
}

/// A token as stored: whom it stands for is the web API's to say (`crate::api::token_caller`).
struct Held {
    digest: String,
    /// Revoked, or past its time.
    spent: bool,
    token: Authenticated,
}

/// The stored token that `which` selects, as it stands at `now`.
async fn held(db: &Db, which: Expr, now: DateTime<Utc>) -> Result<Option<Held>> {
    let row: Option<Stored> = db.fetch_optional(&select_held(which)).await?;
    Ok(row.map(|row| held_at(row, now)))
}

fn select_held(which: Expr) -> SelectStatement {
    Query::select()
        .columns([
            "id",
            "prefix",
            "digest",
            "user_id",
            "name",
            "scopes",
            "credential_epoch",
            "expires_at",
            "revoked_at",
            "agent_id",
        ])
        .from(TOKENS_TABLE)
        .and_where(which)
        .to_owned()
}

fn held_at(row: Stored, now: DateTime<Utc>) -> Held {
    let (id, prefix, digest, owner, name, scopes, credential_epoch, expires_at, revoked_at, agent) =
        row;
    Held {
        digest,
        spent: revoked_at.is_some() || expires_at.as_datetime() <= now,
        token: Authenticated {
            id,
            prefix: token::display_prefix(&prefix),
            name,
            owner,
            scopes: split_scopes(scopes),
            credential_epoch,
            expires_at: expires_at.as_datetime(),
            agent,
        },
    }
}

/// The stored token `presented` stands for, if it exists, its digest matches (compared in
/// constant time), and it is neither revoked nor expired at `now`. Whether its owner may
/// still sign in is the caller's to check (with the returned credential epoch).
pub async fn authenticate(
    db: &Db,
    key: &TokenKey,
    presented: &Presented,
    now: DateTime<Utc>,
) -> Result<Option<Authenticated>> {
    let found = held(db, Expr::col("prefix").eq(presented.prefix.as_str()), now).await?;
    // The secret is compared first, for a spent token as for a living one: how long the refusal
    // takes tells nothing of which it is (seventy-seventh review BR11).
    Ok(found
        .filter(|held| genuine(key, presented, &held.digest) && !held.spent)
        .map(|held| held.token))
}

/// Whether `presented` is the token whose `digest` is stored.
fn genuine(key: &TokenKey, presented: &Presented, digest: &str) -> bool {
    #[cfg(test)]
    tests::COMPARED.with(|compared| compared.set(compared.get() + 1));
    key.verify(presented, digest)
}

/// Token `id` as stored in `db`, if it is neither revoked nor expired at `now`: for a call asked
/// for with it earlier, when nobody presents it ([`super::approvals`]).
pub(crate) async fn living(db: &Db, id: Uuid, now: DateTime<Utc>) -> Result<Option<Authenticated>> {
    Ok(held(db, Expr::col("id").eq(id), now)
        .await?
        .filter(|held| !held.spent)
        .map(|held| held.token))
}

/// [`living`] for each of the tokens `ids`, read in one statement.
pub(crate) async fn living_among(
    db: &Db,
    ids: &[Uuid],
    now: DateTime<Utc>,
) -> Result<BTreeMap<Uuid, Authenticated>> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let which = Expr::col("id").is_in(ids.iter().copied());
    let rows: Vec<Stored> = db.fetch_all(&select_held(which)).await?;
    Ok(rows
        .into_iter()
        .map(|row| held_at(row, now))
        .filter(|held| !held.spent)
        .map(|held| (held.token.id, held.token))
        .collect())
}

/// Tokens, newest first: `owner`'s, or every account's (`None`); one page and the total. An
/// account's list has the tokens of its agents too, each naming its agent.
pub async fn list(
    ctx: &AppContext,
    owner: Option<Uuid>,
    offset: u64,
    limit: u64,
) -> Result<(Vec<TokenRecord>, u64)> {
    let whose = owner.map(|owner| Expr::col("user_id").eq(owner));
    list_where(ctx, whose, offset, limit).await
}

/// Agent `agent`'s tokens, newest first; one page and the total.
pub async fn list_of_agent(
    ctx: &AppContext,
    agent: Uuid,
    offset: u64,
    limit: u64,
) -> Result<(Vec<TokenRecord>, u64)> {
    let whose = Expr::col("agent_id").eq(agent);
    list_where(ctx, Some(whose), offset, limit).await
}

async fn list_where(
    ctx: &AppContext,
    whose: Option<Expr>,
    offset: u64,
    limit: u64,
) -> Result<(Vec<TokenRecord>, u64)> {
    let mut select = Query::select();
    select.columns(ROW).from(TOKENS_TABLE);
    let mut count = Query::select();
    count.expr(Func::count(Expr::col("id"))).from(TOKENS_TABLE);
    if let Some(whose) = whose {
        select.and_where(whose.clone());
        count.and_where(whose);
    }
    let rows: Vec<Row> = ctx
        .db
        .fetch_all(
            &select
                .order_by("created_at", Order::Desc)
                .order_by("id", Order::Desc)
                .limit(limit)
                .offset(offset)
                .to_owned(),
        )
        .await?;
    let (total,): (i64,) = ctx.db.fetch_one(&count).await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.0).collect();
    let used: Vec<(Uuid, Option<Timestamp>)> = if ids.is_empty() {
        Vec::new()
    } else {
        ctx.db
            .fetch_all(
                &Query::select()
                    .columns(["token_id", "last_used_at"])
                    .from(USE_TABLE)
                    .and_where(Expr::col("token_id").is_in(ids.iter().copied()))
                    .to_owned(),
            )
            .await?
    };
    let owners = ctx
        .users
        .summaries(&rows.iter().map(|row| row.2).collect::<Vec<_>>())
        .await?;
    Ok((
        rows.into_iter()
            .map(|row| {
                let last = used
                    .iter()
                    .find(|(token, _)| *token == row.0)
                    .and_then(|(_, at)| at.as_ref().map(Timestamp::as_datetime));
                let owner = owners.get(&row.2).map(|summary| summary.username.clone());
                record(row, owner, last)
            })
            .collect(),
        u64::try_from(total).unwrap_or_default(),
    ))
}

/// One token by id (for the command line and the admin), if it exists.
pub async fn find(ctx: &AppContext, id: Uuid) -> Result<Option<TokenRecord>> {
    let row: Option<Row> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(ROW)
                .from(TOKENS_TABLE)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    Ok(match row {
        Some(row) => {
            let owner = ctx.users.get(row.2).await.ok().map(|user| user.username);
            Some(record(row, owner, None))
        }
        None => None,
    })
}

/// The id of the token whose public prefix is `prefix` (`crlt_<12 hex>` or the 12 digits).
pub async fn id_by_prefix(ctx: &AppContext, prefix: &str) -> Result<Option<Uuid>> {
    let digits = prefix.strip_prefix(token::TOKEN_PREFIX).unwrap_or(prefix);
    let row: Option<(Uuid,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("id")
                .from(TOKENS_TABLE)
                .and_where(Expr::col("prefix").eq(digits))
                .to_owned(),
        )
        .await?;
    Ok(row.map(|(id,)| id))
}

/// Whether `actor` may see and revoke every account's tokens (read now, outside the lock:
/// for listings only; [`revoke`] decides again under the lock).
pub async fn administers(ctx: &AppContext, actor: &Actor) -> Result<bool> {
    Ok(super::authority_now(ctx, actor)
        .await?
        .holds(API_TOKENS_ADMINISTER))
}

#[cfg(test)]
mod tests {
    use corlith_db::Dialect;
    use corlith_db::schema::render;

    use super::*;

    thread_local! {
        /// How often a presented secret was compared on this thread.
        pub(super) static COMPARED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// BR11: the secret is compared for a token that is spent, too, and it lets nobody in.
    #[corlith_db::test]
    async fn a_spent_token_is_compared_like_a_living_one(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let by = crate::tools::Invoker::operator_in_unit_tests();
        let gate = corlith_auth::testing::authorized();
        let new = corlith_auth::NewUser::new("ada", "ada@example.com", "correct horse battery");
        let ada = ctx.users.create(&gate, new).await.expect("ada");
        let new = NewToken {
            owner: ada.id,
            name: "worker".to_owned(),
            scopes: None,
            expires_in_days: None,
        };
        let made = create(ctx, by.actor(), new).await.expect("token");
        let key = token_key(ctx).await.expect("the key");
        let presented = token::parse(made.token.expose()).expect("a token");
        let mut later = Utc::now();
        for (living, by_then) in [
            (true, chrono::TimeDelta::zero()),
            (false, chrono::TimeDelta::days(4_000)),
        ] {
            later += by_then;
            let before = COMPARED.with(std::cell::Cell::get);
            let found = authenticate(&ctx.db, &key, &presented, later).await;
            assert_eq!(found.expect("read").is_some(), living);
            assert_eq!(COMPARED.with(std::cell::Cell::get), before + 1, "{living}");
        }
    }

    #[test]
    fn schema_renders_on_every_dialect() {
        // The tokens and idempotency tables reference `users` (the auth crate's schema).
        let with_users: Vec<Migration> =
            corlith_auth::SCHEMA.iter().chain(SCHEMA).copied().collect();
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
            assert!(render(&with_users, dialect).is_ok(), "{dialect:?}");
        }
        assert!(super::super::AUTHORITY_TABLES.contains(&TOKENS_TABLE));
    }
}
