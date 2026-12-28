//! Links that show somebody without an account one item that is not public: an item never
//! published, a version that waits in a review stage, or a translation of either.
//!
//! * **The address** holds a random 256-bit token in its query, which the access log leaves
//!   out. Only its digest is stored: the address is shown once, to whoever makes the link, and
//!   neither the audit log nor a later list has it.
//! * **What a link shows** is decided anew each time it is opened: the item's latest saved
//!   version, as a visitor who is not signed in would see its fields and without any field its
//!   maker may not see. Other items it refers to appear only if that visitor may view them. A
//!   link **follows later saves** — whoever reviews a draft sees the corrections made for them —
//!   and the page says so.
//! * **It ends** at its time, when somebody withdraws it, when what it shows is published (a
//!   later draft of the same item needs a link of its own), and with its item.
//! * **It ends with what it was made with** (eighty-fourth review BY1, BY3), by the one rule of
//!   [`credentials`]: the session or API token of its maker, who holds
//!   [`PUBLISHING_SHARE_PREVIEWS`]. So a new password ends it, signing out everywhere, a token
//!   revoked or run out, an agent paused or deleted, an account blocked or gone, and the permission
//!   taken away. For good: the change that takes the right away deletes the links in its own
//!   transaction ([`follow_makers`]), so nothing given back later revives one. What ends by the
//!   clock alone does not come back either: a token never does, and a role that a plugin lent for a
//!   time is looked at when the loan is settled, within a minute of its end
//!   ([`governance::loans`]). While its maker may not view the item a link shows nothing.
//! * **It ends with the session it was made in** when somebody ends that session (eighty-fourth
//!   review CA1): the person on their own page, an administrator or the operator. Signing out, or a
//!   session that runs out, ends no link: nobody took anything away. Nor does a link follow its maker
//!   into the session that signing in again in the same browser begins (eighty-fifth review CB6): it
//!   is among their own ([`own`]) and is withdrawn there. A session kept in memory cannot be ended by
//!   itself, so a link made in one records none (CB1).
//! * **Ending links refuses nothing** (eighty-fourth review CA2). When the links cannot be deleted
//!   with a change of authority, the change goes through and leaves a record of what is to end,
//!   which the editorial module's job carries out within a minute ([`end_left_over`]). Until then
//!   opening a link asks the whole rule. The record says whom the change named, and their links made
//!   before it end whoever stands by then (eighty-fifth review CB2), also those of somebody the change
//!   took nothing from. **A change about everybody** (a role, its permissions, an import) names
//!   nobody: there the job asks who stands at that moment, so of the links not found in time, one
//!   whose maker has the right again within the minute goes on.
//! * **One answer** for every address that shows nothing, whatever the reason: not found. Those
//!   are counted per client ([`FAILURES_PER_MINUTE`]), and only those; a client over the limit is
//!   refused before anything is looked up, a good address included, so it learns nothing.
//! * **The record.** Making, withdrawing and the first opening of a link are in the audit log
//!   (`content.preview_link`), by the link's id.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, TimeDelta, Utc};
use corlith_auth::Principal;
use corlith_core::{
    Error, HookBus, Identifier, PermissionRegistry, Result, Text, ValidationErrors, handler_fn, msg,
};
use corlith_db::schema::{Column, Index, Table, Type, Unique};
use corlith_db::sea_query::extension::mysql::{IndexHintScope, MySqlSelectStatementExt};
use corlith_db::sea_query::{
    Condition, Expr, ExprTrait, Func, LockBehavior, LockType, Order, Query, SelectStatement,
};
use corlith_db::sqlx::types::Json;
use corlith_db::{Db, Timestamp, Tx};
use corlith_entity::{Entity, EntityHook, EntityQuery, EntityService, KvStore, Subtype};
use corlith_media::ClientKey;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{EDITORIAL_MODULE, PUBLISHING_ADMINISTER, SETTINGS_UPDATE};
use crate::context::AppContext;
use crate::governance::credentials::{self, Concerned, Credential, Subject};
use crate::governance::{self, Actor, Governance, RecordLock, Target as AuditTarget, actions};
use crate::presented::Presented;

/// Make, list and withdraw links that show an unpublished item to whoever has them.
pub const PUBLISHING_SHARE_PREVIEWS: &str = "publishing.share_previews";
/// The configuration document of the longest a link may last.
pub const SHARE_DOCUMENT: &str = "editorial.preview_links";
/// The table of links.
pub const LINKS: &str = "content_preview_links";
/// What changes of authority left for [`end_left_over`].
const LEFT: &str = "content_preview_links_left";
/// The page a link leads to (`?token=…`); its private files are below it (`/files/<id>`).
pub const PATH: &str = "/shared-preview/item";

/// Days a link lasts unless its maker says otherwise (fewer where the site allows fewer).
pub const DEFAULT_DAYS: i64 = 7;
/// The longest the site may allow, in days.
pub const LIMIT_DAYS: i64 = 90;
/// Live links one item has at a time.
pub const MAX_PER_ITEM: usize = 20;
/// Addresses that show nothing, per client and process, before it has to wait.
pub const FAILURES_PER_MINUTE: u32 = 30;

/// Links of its own an account is shown together.
pub const MAX_OWN: usize = 100;

const TOKEN_BYTES: usize = 32;
/// Links looked at together by the hourly job.
const BATCH: u64 = 200;

pub(crate) const TABLE: Table = Table::new(LINKS)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("digest", Type::Text { max: Some(64) }),
        Column::new("item", Type::Uuid),
        Column::new("made_by", Type::Uuid),
        // Its maker's credential epoch then, and the API token it was made with, if one was.
        Column::new("maker_epoch", Type::BigInt),
        Column::new("made_with", Type::Uuid).nullable(),
        // The key its maker's session is stored under, if it was made in one: a digest.
        Column::new("made_in", Type::Text { max: Some(32) }).nullable(),
        Column::new("made_at", Type::Timestamp),
        Column::new("until", Type::Timestamp),
        Column::new("first_used_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["id"])
    .uniques(&[Unique::new("content_preview_links_digest_key", &["digest"])]);
pub(crate) const ITEM_INDEX: Index = Index::new("content_preview_links_item_idx", LINKS, &["item"]);
pub(crate) const MAKER_INDEX: Index =
    Index::new("content_preview_links_maker_idx", LINKS, &["made_by"]);

pub(crate) const LEFT_TABLE: Table = Table::new(LEFT)
    .columns(&[
        Column::new("id", Type::Uuid),
        // Which links ([`LeftOver`]).
        Column::new("what", Type::Json),
        Column::new("left_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

// ---------------------------------------------------------------------------------------
// The site's setting
// ---------------------------------------------------------------------------------------

/// The settings of preview links (`editorial.preview_links`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareSettings {
    /// The longest a new link may last, in days. Links already made keep their end.
    pub max_days: i64,
}

impl Default for ShareSettings {
    fn default() -> Self {
        Self { max_days: 30 }
    }
}

impl ShareSettings {
    /// Problems with the settings (keyed `max_days`).
    pub fn problems(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if !(1..=LIMIT_DAYS).contains(&self.max_days) {
            errors.add("max_days", msg!("kernel-share-days", max = LIMIT_DAYS));
        }
        errors
    }

    /// Days a link lasts when its maker names none.
    pub fn default_days(&self) -> i64 {
        std::cmp::min(DEFAULT_DAYS, self.max_days)
    }
}

/// The settings as stored; a document that cannot be read allows the shortest links only.
pub async fn settings(ctx: &AppContext) -> Result<ShareSettings> {
    let Some(value) = ctx.config.get(SHARE_DOCUMENT).await? else {
        return Ok(ShareSettings::default());
    };
    Ok(serde_json::from_value::<ShareSettings>(value)
        .ok()
        .filter(|settings| settings.problems().is_empty())
        .unwrap_or_else(|| {
            tracing::error!("the stored settings of preview links are malformed; using one day");
            ShareSettings { max_days: 1 }
        }))
}

/// Store the settings as `actor`, who needs [`PUBLISHING_ADMINISTER`].
pub async fn save_settings(
    ctx: &AppContext,
    actor: &Actor,
    settings: ShareSettings,
) -> Result<ShareSettings> {
    settings.problems().into_result()?;
    let value = serde_json::to_value(&settings).map_err(Error::internal)?;
    let lock = ctx.governance.lock().await?;
    lock.require(actor, PUBLISHING_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = config.get(SHARE_DOCUMENT).await?;
    config.set(SHARE_DOCUMENT, &value).await?;
    drop(config);
    lock.record(
        actor,
        SETTINGS_UPDATE,
        AuditTarget::config(SHARE_DOCUMENT),
        json!({ "before": before, "after": value }),
    )
    .await?;
    lock.release().await?;
    Ok(settings)
}

// ---------------------------------------------------------------------------------------
// Links
// ---------------------------------------------------------------------------------------

/// A link as a list tells of it: never its address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Link {
    pub id: Uuid,
    pub item: Uuid,
    pub made_by: Uuid,
    /// The API token it was made with (an agent's, or a person's own).
    pub made_with: Option<Uuid>,
    pub made_at: DateTime<Utc>,
    pub until: DateTime<Utc>,
    pub first_used_at: Option<DateTime<Utc>>,
    /// The credential epoch of its maker when it was made.
    #[serde(skip)]
    epoch: i64,
    /// The key the session it was made in is stored under.
    #[serde(skip)]
    session: Option<String>,
}

impl Link {
    fn credential(&self) -> Credential {
        Credential {
            account: self.made_by,
            epoch: self.epoch,
            token: self.made_with,
            session: self.session.clone(),
        }
    }
}

type Row = (
    Uuid,
    Uuid,
    Uuid,
    i64,
    Option<Uuid>,
    Option<String>,
    Timestamp,
    Timestamp,
    Option<Timestamp>,
);

const COLUMNS: [&str; 9] = [
    "id",
    "item",
    "made_by",
    "maker_epoch",
    "made_with",
    "made_in",
    "made_at",
    "until",
    "first_used_at",
];

fn from_row(row: Row) -> Link {
    let (id, item, made_by, epoch, made_with, session, made_at, until, first_used_at) = row;
    Link {
        id,
        item,
        made_by,
        made_with,
        made_at: made_at.as_datetime(),
        until: until.as_datetime(),
        first_used_at: first_used_at.map(|at| at.as_datetime()),
        epoch,
        session,
    }
}

/// A link just made, with its address: the only time it is told.
#[derive(Clone)]
pub struct Made {
    pub link: Link,
    address: String,
}

impl Made {
    /// The whole address. Whoever has it sees the item.
    pub fn address(&self) -> &str {
        &self.address
    }
}

impl fmt::Debug for Made {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Made")
            .field("link", &self.link)
            .field("address", &"[redacted]")
            .finish()
    }
}

fn unseen() -> Error {
    Error::not_found("page")
}

/// The digest of `token` as it is stored, if it has a token's form.
fn digest(token: &str) -> Option<String> {
    let secret = hex::decode(token)
        .ok()
        .filter(|secret| secret.len() == TOKEN_BYTES)?;
    Some(hex::encode(Sha256::digest(secret)))
}

/// Whether everybody may see the latest version of `raw` (as stored): it is published, no newer
/// version waits, and a translation's original is published too.
async fn is_public(entities: &EntityService, raw: &Entity) -> Result<bool> {
    if !raw.status || raw.pending.is_some() {
        return Ok(false);
    }
    match raw.translation_of {
        Some(original) => Ok(entities.get_raw(original).await?.status),
        None => Ok(true),
    }
}

/// [`is_public`] for item `id`, a translation of `original` if it is one (which never changes),
/// read in `tx`, which holds the rows it depends on until it ends: whoever publishes the item waits
/// for it. Not found when one of them is gone.
///
/// Both rows are locked by one statement in the order of their keys, as a deletion of the item and
/// its translations locks them: one after the other, the translation first, would be a deadlock
/// with it (eighty-fourth review CA5).
async fn is_public_in(tx: &mut Tx, id: Uuid, original: Option<Uuid>) -> Result<bool> {
    let ids = BTreeSet::from_iter([Some(id), original].into_iter().flatten());
    let rows: Vec<(Uuid, bool, Option<Uuid>)> = tx
        .fetch_all(
            &Query::select()
                .columns(["id", "status", "pending_revision_id"])
                .from("entities")
                .force_index("PRIMARY", IndexHintScope::All)
                .and_where(Expr::col("id").is_in(ids.iter().copied()))
                .order_by("id", Order::Asc)
                .lock_shared()
                .to_owned(),
        )
        .await?;
    if rows.len() != ids.len() {
        return Err(crate::access::unseen());
    }
    // Of the original its publication counts, of the item a version that waits too.
    Ok(rows
        .iter()
        .all(|(row, published, pending)| *published && (*row != id || pending.is_none())))
}

/// Item `id` of `entity_type` as `principal` may share it: they hold the permission, may edit
/// the item and may see its latest version. As stored.
async fn shareable(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &Identifier,
    id: Uuid,
) -> Result<Entity> {
    if !principal.can(PUBLISHING_SHARE_PREVIEWS) {
        return Err(Error::access_denied(
            Text::from(msg!("kernel-share-may-not")).current(),
        ));
    }
    let (stored, _) = ctx.entity_access.load_latest(principal, id).await?;
    if &stored.entity_type != entity_type
        || !ctx
            .entity_access
            .may_view_unpublished(principal, &stored)
            .await?
    {
        return Err(crate::access::unseen());
    }
    Ok(stored)
}

/// Whether item `id` has something to share: its latest version is not public.
pub async fn has_draft(ctx: &AppContext, stored: &Entity) -> Result<bool> {
    Ok(!is_public(&ctx.entities, stored).await?)
}

/// What [`make`] checks, with nothing written: the item as stored and the days the link lasts.
pub async fn check(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &Identifier,
    id: Uuid,
    days: Option<i64>,
) -> Result<(Entity, i64)> {
    let stored = shareable(ctx, principal, entity_type, id).await?;
    let settings = settings(ctx).await?;
    let days = days.unwrap_or_else(|| settings.default_days());
    if !(1..=settings.max_days).contains(&days) {
        return Err(Error::invalid(
            "days",
            msg!("kernel-share-days", max = settings.max_days),
        ));
    }
    if !has_draft(ctx, &stored).await? {
        return Err(Error::invalid("item", msg!("kernel-share-public")));
    }
    Ok((stored, days))
}

/// Make a link that shows the latest version of item `id` for `days` days (the site's usual
/// number when `None`), as `principal`, who needs [`PUBLISHING_SHARE_PREVIEWS`] and edit access.
/// Its maker is an account: the link ends with it, and with the session or token it acts with.
///
/// What was checked is checked again under the gate's lock, in the transaction that writes the
/// link (eighty-fourth review BY5): the permission and the credential, which no change can take
/// away meanwhile, and that the item is not public, whose rows are held until the link is there.
/// A publication that comes first is seen; one that comes after it sees the link and ends it.
pub async fn make(
    ctx: &AppContext,
    principal: &Principal,
    actor: &Actor,
    entity_type: &Identifier,
    id: Uuid,
    days: Option<i64>,
) -> Result<Made> {
    governance::require_now(ctx, actor, PUBLISHING_SHARE_PREVIEWS).await?;
    let (stored, days) = check(ctx, principal, entity_type, id, days).await?;
    let made_by = principal.user_id().ok_or(Error::Unauthenticated)?;
    let secret: [u8; TOKEN_BYTES] = rand::random();
    let token = hex::encode(secret);
    let lock = ctx.governance.lock_for_records().await?;
    // Under the lock: a link is made before or after a change of authority by this time too
    // ([`end_left_over`]).
    let now = ctx.clock.now();
    let held = lock.credential(actor, made_by).await?;
    let held = held.map(|held| Credential {
        // Of sessions kept in memory no table says which were ended.
        session: held.session.filter(|_| ctx.sessions_in_database),
        ..held
    });
    let credential = match held {
        Some(credential)
            if lock
                .stands(&ctx.kv, credential.clone(), PUBLISHING_SHARE_PREVIEWS)
                .await? =>
        {
            credential
        }
        _ => {
            let refused = Text::from(msg!("kernel-share-may-not")).current();
            return Err(lock.abandon(Error::access_denied(refused)).await);
        }
    };
    let link = Link {
        id: Uuid::now_v7(),
        item: stored.id,
        made_by,
        made_with: credential.token,
        epoch: credential.epoch,
        session: credential.session,
        made_at: Timestamp::saturating(now).as_datetime(),
        until: Timestamp::from_datetime(now + TimeDelta::days(days))?.as_datetime(),
        first_used_at: None,
    };
    let mut tx = lock.begin_write().await?;
    let refused = match is_public_in(&mut tx, stored.id, stored.translation_of).await {
        Ok(false) => None,
        Ok(true) => Some(Error::invalid("item", msg!("kernel-share-public"))),
        Err(error) => Some(error),
    };
    if let Some(refused) = refused {
        drop(tx);
        return Err(lock.abandon(refused).await);
    }
    let (held,): (i64,) = tx
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("id")))
                .from(LINKS)
                .and_where(Expr::col("item").eq(stored.id))
                .and_where(Expr::col("until").gt(Timestamp::saturating(now)))
                .to_owned(),
        )
        .await?;
    if usize::try_from(held).unwrap_or(usize::MAX) >= MAX_PER_ITEM {
        drop(tx);
        let full = Error::invalid("item", msg!("kernel-share-too-many", max = MAX_PER_ITEM));
        return Err(lock.abandon(full).await);
    }
    tx.execute(
        &Query::insert()
            .into_table(LINKS)
            .columns([
                "id",
                "digest",
                "item",
                "made_by",
                "maker_epoch",
                "made_with",
                "made_in",
                "made_at",
                "until",
            ])
            .values([
                link.id.into(),
                digest(&token)
                    .ok_or_else(|| Error::internal("a token without its form"))?
                    .into(),
                link.item.into(),
                link.made_by.into(),
                link.epoch.into(),
                link.made_with.into(),
                link.session.clone().into(),
                Timestamp::saturating(link.made_at).into(),
                Timestamp::saturating(link.until).into(),
            ])
            .map_err(Error::internal)?
            .to_owned(),
    )
    .await?;
    tx.commit().await?;
    lock.record(
        actor,
        actions::CONTENT_PREVIEW_LINK,
        target(link.item),
        json!({ "link": link.id, "what": "made", "until": link.until }),
    )
    .await?;
    lock.release().await?;
    let base = ctx.settings.app.base_url.trim_end_matches('/');
    Ok(Made {
        link,
        address: format!("{base}{PATH}?token={token}"),
    })
}

fn target(item: Uuid) -> AuditTarget {
    AuditTarget::of("content", item.hyphenated().to_string())
}

/// The makers of `links` by what they were made with: those whose credential still stands and gives
/// the permission. A link that is not among them has ended.
async fn makers(ctx: &AppContext, links: &[Link]) -> Result<BTreeMap<Credential, Principal>> {
    let made_with: BTreeSet<Credential> = links.iter().map(Link::credential).collect();
    standing(&ctx.db, &ctx.permissions, &ctx.kv, &made_with).await
}

async fn standing(
    db: &Db,
    permissions: &PermissionRegistry,
    kv: &KvStore,
    made_with: &BTreeSet<Credential>,
) -> Result<BTreeMap<Credential, Principal>> {
    credentials::holders(db, permissions, kv, made_with, PUBLISHING_SHARE_PREVIEWS).await
}

/// The live links of item `id`, newest first, for whoever may make one.
pub async fn list(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &Identifier,
    id: Uuid,
) -> Result<Vec<Link>> {
    let stored = shareable(ctx, principal, entity_type, id).await?;
    if !has_draft(ctx, &stored).await? {
        return Ok(Vec::new());
    }
    let rows: Vec<Row> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(COLUMNS)
                .from(LINKS)
                .and_where(Expr::col("item").eq(stored.id))
                .and_where(Expr::col("until").gt(Timestamp::saturating(ctx.clock.now())))
                .order_by("made_at", Order::Desc)
                .order_by("id", Order::Desc)
                .to_owned(),
        )
        .await?;
    let mut live: Vec<Link> = rows.into_iter().map(from_row).collect();
    let makers = makers(ctx, &live).await?;
    live.retain(|link| makers.contains_key(&link.credential()));
    Ok(live)
}

/// A live link of one's own, as [`own`] tells of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnLink {
    pub link: Link,
    /// The title of the item, unless the account may not view it any more.
    pub title: Option<String>,
}

/// The newest [`MAX_OWN`] live links that the account of `actor` made, to any item and with
/// whatever it acted with, and whether those are all: for the person themselves, in a session of
/// their own ([`governance::address::own`]).
pub async fn own(
    ctx: &AppContext,
    principal: &Principal,
    actor: &Actor,
) -> Result<(Vec<OwnLink>, bool)> {
    let account = governance::address::own(ctx, actor).await?.id;
    let rows: Vec<Row> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(COLUMNS)
                .from(LINKS)
                .and_where(Expr::col("made_by").eq(account))
                .and_where(Expr::col("until").gt(Timestamp::saturating(ctx.clock.now())))
                .order_by("made_at", Order::Desc)
                .order_by("id", Order::Desc)
                .limit(MAX_OWN as u64 + 1)
                .to_owned(),
        )
        .await?;
    let complete = rows.len() <= MAX_OWN;
    let links: Vec<Link> = rows.into_iter().take(MAX_OWN).map(from_row).collect();
    let makers = makers(ctx, &links).await?;
    let mut live = Vec::new();
    for link in links {
        if !makers.contains_key(&link.credential()) || item_ended(&ctx.entities, link.item).await? {
            continue;
        }
        let raw = ctx.entities.get_raw(link.item).await?;
        let seen = ctx
            .entity_access
            .may_view_unpublished(principal, &raw)
            .await?;
        live.push(OwnLink {
            title: seen.then_some(raw.title),
            link,
        });
    }
    Ok((live, complete))
}

/// Withdraw link `only` of those the account of `actor` made, or every one (`None`), to any item:
/// for the person themselves, like [`own`]. It only takes access away, so it needs neither the
/// permission nor the password. How many were withdrawn.
pub async fn withdraw_own(ctx: &AppContext, actor: &Actor, only: Option<Uuid>) -> Result<usize> {
    let account = governance::address::own(ctx, actor).await?.id;
    let mine = Expr::col("made_by").eq(account);
    take_back(ctx, actor, mine, only).await
}

/// Withdraw link `only` of item `id`, or every link it has (`None`), whoever made them, for
/// whoever may make one. How many were withdrawn; they show nothing from now on.
pub async fn withdraw(
    ctx: &AppContext,
    principal: &Principal,
    actor: &Actor,
    entity_type: &Identifier,
    id: Uuid,
    only: Option<Uuid>,
) -> Result<usize> {
    governance::require_now(ctx, actor, PUBLISHING_SHARE_PREVIEWS).await?;
    let stored = shareable(ctx, principal, entity_type, id).await?;
    take_back(ctx, actor, Expr::col("item").eq(stored.id), only).await
}

/// Delete link `only` of those `which` names, or all of them, and say so in the audit log. How many
/// there were.
async fn take_back(
    ctx: &AppContext,
    actor: &Actor,
    which: Expr,
    only: Option<Uuid>,
) -> Result<usize> {
    let lock = ctx.governance.lock_for_records().await?;
    match take_back_in(&lock, actor, which, only).await {
        Ok(0) => {
            lock.let_go().await?;
            Ok(0)
        }
        Ok(links) => {
            lock.release().await?;
            Ok(links)
        }
        Err(error) => Err(lock.abandon(error).await),
    }
}

async fn take_back_in(
    lock: &RecordLock,
    actor: &Actor,
    which: Expr,
    only: Option<Uuid>,
) -> Result<usize> {
    let mut select = Query::select();
    select
        .columns(["id", "item"])
        .from(LINKS)
        .and_where(which)
        .order_by("id", Order::Asc);
    if let Some(only) = only {
        select.and_where(Expr::col("id").eq(only));
    }
    let links: Vec<(Uuid, Uuid)> = lock.fetch_all(&select).await?;
    if links.is_empty() {
        return Ok(0);
    }
    let mut tx = lock.begin_write().await?;
    tx.execute(
        &Query::delete()
            .from_table(LINKS)
            .and_where(Expr::col("id").is_in(links.iter().map(|(link, _)| *link)))
            .to_owned(),
    )
    .await?;
    tx.commit().await?;
    for (link, item) in &links {
        lock.record(
            actor,
            actions::CONTENT_PREVIEW_LINK,
            target(*item),
            json!({ "link": link, "what": "withdrawn" }),
        )
        .await?;
    }
    Ok(links.len())
}

// ---------------------------------------------------------------------------------------
// Opening one
// ---------------------------------------------------------------------------------------

/// What a link shows.
#[derive(Debug, Clone)]
pub struct Shared {
    pub subtype: Subtype,
    /// The item's latest version as shown; its private files lead below the link's address.
    pub presented: Presented,
    pub until: DateTime<Utc>,
}

/// What the link with `token` shows now to `client`; not found for every token that is none, or
/// no longer one.
///
/// Only a token that shows nothing is charged, when that is known (eighty-fourth review BY2): a
/// good link, and the files of its page, are answered however many are asked for at once. Wrong
/// ones asked for at once are each looked up, and the charge, one step for all of them, lets no
/// more than the limit answer that they are wrong.
pub async fn open(ctx: &AppContext, token: &str, client: Option<IpAddr>) -> Result<Shared> {
    let client = ClientKey::from(client);
    let failures = &ctx.editorial.shared_failures;
    let refused = |wait: Duration| {
        Error::rate_limited(
            Text::from(super::throttled()).current(),
            wait.as_secs().saturating_add(1),
        )
    };
    // A client over the limit gets the same refusal for a good token as for a guess.
    if let Some(wait) = failures.wait(&client, ctx.clock.monotonic()) {
        return Err(refused(wait));
    }
    match shown(ctx, token).await {
        Err(Error::NotFound(what)) => {
            failures
                .admit(&client, ctx.clock.monotonic())
                .map_err(refused)?;
            Err(Error::NotFound(what))
        }
        answer => answer,
    }
}

async fn shown(ctx: &AppContext, token: &str) -> Result<Shared> {
    let digest = digest(token).ok_or_else(unseen)?;
    let row: Option<Row> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns(COLUMNS)
                .from(LINKS)
                .and_where(Expr::col("digest").eq(digest))
                .to_owned(),
        )
        .await?;
    let link = from_row(row.ok_or_else(unseen)?);
    if link.until <= ctx.clock.now() {
        return Err(unseen());
    }
    let mut makers = makers(ctx, std::slice::from_ref(&link)).await?;
    let Some(maker) = makers.remove(&link.credential()) else {
        forget(&ctx.db, vec![link.id]).await?;
        return Err(unseen());
    };
    let raw = match ctx.entities.get_raw(link.item).await {
        Ok(raw) => raw,
        Err(Error::NotFound(_)) => return Err(unseen()),
        Err(error) => return Err(error),
    };
    if is_public(&ctx.entities, &raw).await?
        || !ctx.entity_access.may_view_unpublished(&maker, &raw).await?
    {
        return Err(unseen());
    }
    let drawn = crate::presented::latest_for_a_visitor(ctx, &raw, Some(&maker));
    let (subtype, mut presented) = crate::display::as_preview(Box::pin(drawn)).await?;
    presented.serve_files_below(PATH, &format!("token={token}"));
    if link.first_used_at.is_none() {
        record_first_use(ctx, &link).await?;
    }
    Ok(Shared {
        subtype,
        presented,
        until: link.until,
    })
}

/// Say in the audit log that `link` was opened, the first time only. Of whoever opened it nothing
/// is known, and nothing is kept.
async fn record_first_use(ctx: &AppContext, link: &Link) -> Result<()> {
    let lock = ctx.governance.lock_for_records().await?;
    let mut tx = lock.begin_write().await?;
    let first = tx
        .execute(
            &Query::update()
                .table(LINKS)
                .value("first_used_at", Timestamp::saturating(ctx.clock.now()))
                .and_where(Expr::col("id").eq(link.id))
                .and_where(Expr::col("first_used_at").is_null())
                .to_owned(),
        )
        .await?;
    tx.commit().await?;
    if first == 0 {
        // Opened by somebody else in this moment, or withdrawn.
        return lock.let_go().await;
    }
    lock.record(
        &Actor::token_holder(),
        actions::CONTENT_PREVIEW_LINK,
        target(link.item),
        json!({ "link": link.id, "what": "first_opened" }),
    )
    .await?;
    lock.release().await
}

/// The private file `file` that the page of the link with `token` shows now.
pub async fn file(
    ctx: &AppContext,
    token: &str,
    file: &str,
    client: Option<IpAddr>,
    method: &axum::http::Method,
    headers: &axum::http::HeaderMap,
) -> Result<axum::http::Response<axum::body::Body>> {
    let shown = open(ctx, token, client).await?;
    let file = Uuid::try_parse(file).map_err(|_| unseen())?;
    if !shown.presented.media.files.contains_key(&file.to_string()) {
        return Err(unseen());
    }
    let server = &ctx.media.media().server;
    server.serve_authorized(file, method, headers).await
}

// ---------------------------------------------------------------------------------------
// Ending them
// ---------------------------------------------------------------------------------------

async fn forget(db: &Db, links: Vec<Uuid>) -> Result<u64> {
    if links.is_empty() {
        return Ok(0);
    }
    db.execute(
        &Query::delete()
            .from_table(LINKS)
            .and_where(Expr::col("id").is_in(links))
            .to_owned(),
    )
    .await
}

/// End the links whose maker a change took the right from, in that change's own transaction
/// (eighty-fourth review BY1): whatever gives it back later comes too late for them. (Registered
/// when the gate is made.) It looks at the links of those the change is about, by the rule that
/// opening a link goes by ([`credentials::holders`]). What fails is left for [`end_left_over`] and
/// never fails the change ([`governance::Taken`]).
pub(crate) fn follow_makers(
    governance: &Governance,
    permissions: Arc<PermissionRegistry>,
    kv: KvStore,
    clock: Arc<dyn corlith_cache::Clock>,
) {
    governance.on_taken(Arc::new(move |db: Db, concerned: Concerned| {
        let (permissions, kv, now) = (Arc::clone(&permissions), kv.clone(), clock.now());
        Box::pin(async move {
            let mut ended = Vec::new();
            let until = Some(Instant::now() + governance::TAKEN_LIMIT);
            let ending = async {
                find_ended(&db, &permissions, &kv, &concerned, now, until, &mut ended).await?;
                forget_at_once(&db, &ended, until).await
            };
            let Err(error) = governance::apart(&db, ending).await else {
                return;
            };
            tracing::error!(%error, "the preview links that a change ends are left for later");
            let left = LeftOver {
                links: ended,
                named: concerned.subjects,
            };
            if let Err(error) = governance::apart(&db, leave(&db, &left, now)).await {
                tracing::error!(%error, "the preview links that a change ends are not noted; the hourly job looks at every link");
            }
        })
    }));
}

/// What [`follow_makers`] leaves when it could not end links itself: the links known to have ended,
/// and whom the change named, whose links made before it end. What a change about everybody ended
/// beside those the rule finds, as far as it still says so.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct LeftOver {
    links: Vec<Uuid>,
    named: BTreeSet<Subject>,
}

async fn leave(db: &Db, left: &LeftOver, at: DateTime<Utc>) -> Result<()> {
    let what = serde_json::to_value(left).map_err(Error::internal)?;
    let record = Query::insert()
        .into_table(LEFT)
        .columns(["id", "what", "left_at"])
        .values([
            Uuid::now_v7().into(),
            what.into(),
            Timestamp::saturating(at).into(),
        ])
        .map_err(Error::internal)?
        .to_owned();
    db.execute(&record).await.map(drop)
}

/// End the links that changes of authority left behind ([`follow_makers`]): those they name, those
/// made before the change by or with whom they name, whether or not they stand now, and every other
/// whose maker's right does not stand. Every minute; without a record it does nothing. How many were
/// ended.
pub(crate) async fn end_left_over(ctx: &AppContext) -> Result<u64> {
    let waiting: Vec<(Uuid, Json<Value>, Timestamp)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["id", "what", "left_at"])
                .from(LEFT)
                .order_by("id", Order::Asc)
                .to_owned(),
        )
        .await?;
    if waiting.is_empty() {
        return Ok(0);
    }
    let mut deleted = 0;
    for (id, what, left_at) in &waiting {
        let left: LeftOver = serde_json::from_value(what.0.clone()).unwrap_or_else(|error| {
            tracing::error!(%id, %error, "a record of preview links to end cannot be read");
            LeftOver::default()
        });
        let mut ended = left.links;
        ended.extend(made_by_then(&ctx.db, left.named, *left_at).await?);
        for links in ended.chunks(TOGETHER) {
            deleted += forget(&ctx.db, links.to_vec()).await?;
        }
    }
    let everybody = Concerned {
        everybody: true,
        ..Concerned::default()
    };
    let (permissions, now) = (&ctx.permissions, ctx.clock.now());
    let mut ended = Vec::new();
    find_ended(
        &ctx.db,
        permissions,
        &ctx.kv,
        &everybody,
        now,
        None,
        &mut ended,
    )
    .await?;
    for links in ended.chunks(TOGETHER) {
        deleted += forget(&ctx.db, links.to_vec()).await?;
    }
    let done: Vec<Uuid> = waiting.iter().map(|(id, ..)| *id).collect();
    ctx.db
        .execute(
            &Query::delete()
                .from_table(LEFT)
                .and_where(Expr::col("id").is_in(done))
                .to_owned(),
        )
        .await?;
    Ok(deleted)
}

/// Links, or whom a change is about, in one statement.
const TOGETHER: usize = 500;

/// A link, and what it was made with.
type MadeWith = (Uuid, Uuid, i64, Option<Uuid>, Option<String>);

/// The links made until `then` by, with or in what `named` names.
async fn made_by_then(db: &Db, named: BTreeSet<Subject>, then: Timestamp) -> Result<Vec<Uuid>> {
    let named = Concerned {
        everybody: false,
        subjects: named,
    };
    let mut links = Vec::new();
    for whose in whose(&named) {
        let found: Vec<(Uuid,)> = db
            .fetch_all(
                &Query::select()
                    .column("id")
                    .from(LINKS)
                    .and_where(Expr::col("made_at").lte(then))
                    .cond_where(whose)
                    .order_by("id", Order::Asc)
                    .to_owned(),
            )
            .await?;
        links.extend(found.into_iter().map(|(id,)| id));
    }
    Ok(links)
}

/// Put into `ended` the links whose credential does not stand in `db`, of those that `concerned` may
/// be about; when that is everybody, only those whose time is not over at `now` (the hourly job
/// deletes the others). An error once `until` has passed.
async fn find_ended(
    db: &Db,
    permissions: &PermissionRegistry,
    kv: &KvStore,
    concerned: &Concerned,
    now: DateTime<Utc>,
    until: Option<Instant>,
    ended: &mut Vec<Uuid>,
) -> Result<()> {
    let sessions: BTreeSet<&String> = concerned.sessions().collect();
    for whose in whose(concerned) {
        let mut after = Uuid::nil();
        loop {
            in_time(until)?;
            let mut select = Query::select();
            select
                .columns(["id", "made_by", "maker_epoch", "made_with", "made_in"])
                .from(LINKS)
                .and_where(Expr::col("id").gt(after))
                .cond_where(whose.clone())
                .order_by("id", Order::Asc)
                .limit(TOGETHER as u64);
            if concerned.everybody {
                select.and_where(Expr::col("until").gt(Timestamp::saturating(now)));
            }
            let rows: Vec<MadeWith> = db.fetch_all(&select).await?;
            let Some((last, ..)) = rows.last() else {
                break;
            };
            after = *last;
            let complete = rows.len() < TOGETHER;
            let links: Vec<(Uuid, Credential)> = rows
                .into_iter()
                .map(|(id, account, epoch, token, session)| {
                    let credential = Credential {
                        account,
                        epoch,
                        token,
                        session,
                    };
                    (id, credential)
                })
                .collect();
            in_time(until)?;
            let made_with = links.iter().map(|(_, made_with)| made_with.clone());
            let standing = standing(db, permissions, kv, &made_with.collect()).await?;
            ended.extend(links.into_iter().filter_map(|(id, made_with)| {
                let over = made_with
                    .session
                    .as_ref()
                    .is_some_and(|key| sessions.contains(key));
                (over || !standing.contains_key(&made_with)).then_some(id)
            }));
            if complete {
                break;
            }
        }
    }
    ended.sort_unstable();
    ended.dedup();
    Ok(())
}

/// Which links `concerned` may be about, for one statement each.
fn whose(concerned: &Concerned) -> Vec<Condition> {
    if concerned.everybody {
        return vec![Condition::all()];
    }
    let of_agents = |which: Expr| {
        let tokens: SelectStatement = Query::select()
            .column("id")
            .from(crate::governance::api_tokens::TOKENS_TABLE)
            .and_where(which)
            .to_owned();
        Expr::col("made_with").in_subquery(tokens)
    };
    let subjects: Vec<&Subject> = concerned.subjects.iter().collect();
    subjects
        .chunks(TOGETHER)
        .map(|together| {
            together.iter().fold(Condition::any(), |any, subject| {
                any.add(match subject {
                    Subject::Account(id) => Expr::col("made_by").eq(*id),
                    Subject::Token(id) => Expr::col("made_with").eq(*id),
                    Subject::Agent(id) => of_agents(Expr::col("agent_id").eq(*id)),
                    Subject::EveryAgent => of_agents(Expr::col("agent_id").is_not_null()),
                    Subject::Session(key) => Expr::col("made_in").eq(key.as_str()),
                })
            })
        })
        .collect()
}

fn in_time(until: Option<Instant>) -> Result<()> {
    match until {
        Some(until) if Instant::now() >= until => {
            Err(Error::internal("ending the preview links took too long"))
        }
        _ => Ok(()),
    }
}

/// Delete `links` in a transaction that holds the gate. One that somebody else is writing is not
/// waited for, it fails at once: MySQL and MariaDB answer a deadlock by undoing the whole
/// transaction, and with it the change this is about.
async fn forget_at_once(db: &Db, links: &[Uuid], until: Option<Instant>) -> Result<()> {
    for links in links.chunks(TOGETHER) {
        in_time(until)?;
        let held: Vec<(Uuid,)> = db
            .fetch_all(
                &Query::select()
                    .column("id")
                    .from(LINKS)
                    .force_index("PRIMARY", IndexHintScope::All)
                    .and_where(Expr::col("id").is_in(links.iter().copied()))
                    .order_by("id", Order::Asc)
                    .lock_with_behavior(LockType::Update, LockBehavior::Nowait)
                    .to_owned(),
            )
            .await?;
        forget(db, held.into_iter().map(|(id,)| id).collect()).await?;
    }
    Ok(())
}

/// A link ends when what it shows is published: after a save of an item, the links of it and of
/// its translations that show what is public now are deleted.
pub(crate) fn register_hooks(hooks: &HookBus, db: Db, entities: EntityService) {
    hooks.register(
        EntityHook::Updated.name(),
        EDITORIAL_MODULE,
        HookBus::DEFAULT_PRIORITY,
        handler_fn(move |payload: Value| {
            let (db, entities) = (db.clone(), entities.clone());
            async move {
                end_published(&db, &entities, &payload).await?;
                Ok(Value::Null)
            }
        }),
    );
}

async fn end_published(db: &Db, entities: &EntityService, payload: &Value) -> Result<()> {
    let saved = payload["id"]
        .as_str()
        .and_then(|id| Uuid::try_parse(id).ok());
    let Some(id) = saved.filter(|_| payload["status"] == json!(true)) else {
        return Ok(());
    };
    let mut items = vec![id];
    if Value::is_null(&payload["translation_of"])
        && let Some(entity_type) = payload["entity_type"]
            .as_str()
            .and_then(|name| Identifier::new(name).ok())
    {
        let translations = EntityQuery::new(entity_type)
            .translations_of([id])
            .limit(corlith_entity::MAX_LIMIT);
        let found = entities.storage().query(&translations).await?.items;
        items.extend(found.into_iter().map(|translation| translation.id));
    }
    let links: Vec<(Uuid, Uuid)> = db
        .fetch_all(
            &Query::select()
                .columns(["id", "item"])
                .from(LINKS)
                .and_where(Expr::col("item").is_in(items))
                .to_owned(),
        )
        .await?;
    let mut ended = Vec::new();
    for (link, item) in links {
        if item_ended(entities, item).await? {
            ended.push(link);
        }
    }
    forget(db, ended).await.map(drop)
}

/// Whether item `item` has nothing a link could show: it is gone, or public.
async fn item_ended(entities: &EntityService, item: Uuid) -> Result<bool> {
    let raw = match entities.get_raw(item).await {
        Ok(raw) => raw,
        Err(Error::NotFound(_)) => return Ok(true),
        Err(error) => return Err(error),
    };
    match is_public(entities, &raw).await {
        Err(Error::NotFound(_)) => Ok(true),
        other => other,
    }
}

/// Delete the links that have ended, for whatever reason (hourly, with the working copies). How
/// many.
pub async fn prune(ctx: &AppContext) -> Result<u64> {
    let now = Timestamp::saturating(ctx.clock.now());
    let mut deleted = ctx
        .db
        .execute(
            &Query::delete()
                .from_table(LINKS)
                .and_where(Expr::col("until").lte(now))
                .to_owned(),
        )
        .await?;
    let mut after = Uuid::nil();
    loop {
        let rows: Vec<Row> = ctx
            .db
            .fetch_all(
                &Query::select()
                    .columns(COLUMNS)
                    .from(LINKS)
                    .and_where(Expr::col("id").gt(after))
                    .order_by("id", Order::Asc)
                    .limit(BATCH)
                    .to_owned(),
            )
            .await?;
        let Some(last) = rows.last() else {
            return Ok(deleted);
        };
        after = last.0;
        let links: Vec<Link> = rows.into_iter().map(from_row).collect();
        let makers = makers(ctx, &links).await?;
        let mut ended = Vec::new();
        for link in links {
            if !makers.contains_key(&link.credential())
                || item_ended(&ctx.entities, link.item).await?
            {
                ended.push(link.id);
            }
        }
        deleted += forget(&ctx.db, ended).await?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_token_of_full_length_has_a_digest() {
        let token = "ab".repeat(TOKEN_BYTES);
        let stored = digest(&token).expect("a digest");
        assert_eq!(stored.len(), 64);
        assert_ne!(stored, token);
        for none in [
            "",
            "ab",
            &token[2..],
            &format!("{token}ab"),
            &"zz".repeat(32),
        ] {
            assert_eq!(digest(none), None, "{none}");
        }
    }

    #[test]
    fn what_was_made_never_prints_its_address() {
        let made = Made {
            link: from_row((
                Uuid::nil(),
                Uuid::nil(),
                Uuid::nil(),
                0,
                None,
                None,
                Timestamp::saturating(DateTime::UNIX_EPOCH),
                Timestamp::saturating(DateTime::UNIX_EPOCH),
                None,
            )),
            address: "https://example.org/shared-preview/item?token=abc123".to_owned(),
        };
        let printed = format!("{made:?}");
        assert!(!printed.contains("abc123"), "{printed}");
    }

    #[test]
    fn the_work_under_the_gate_ends_at_its_time() {
        assert!(in_time(None).is_ok());
        assert!(in_time(Some(Instant::now() + Duration::from_secs(60))).is_ok());
        assert!(in_time(Some(Instant::now())).is_err());
    }

    #[test]
    fn the_longest_time_is_bounded_and_the_usual_one_never_longer() {
        let of = |max_days| ShareSettings { max_days };
        assert!(of(1).problems().is_empty() && of(LIMIT_DAYS).problems().is_empty());
        assert!(!of(0).problems().is_empty() && !of(LIMIT_DAYS + 1).problems().is_empty());
        assert_eq!(ShareSettings::default().default_days(), DEFAULT_DAYS);
        assert_eq!(of(3).default_days(), 3);
    }
}
