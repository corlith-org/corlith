//! **Stable keys** of content items and terms (ARCHITECTURE "Tools", "Content tools",
//! *Addressing*): a key is an optional `Identifier`, unique within its content type (a term's
//! within its term set), that tools and content files name an item by instead of its generated
//! id — so the same `page/about` names the same page on every site a set of files is loaded into.
//! A menu link's key is its `id`, unique within its menu (`corlith_paths::menu`).
//!
//! * **Its own permission** ([`SET_KEYS`]; forty-first review, keys (a)): whoever may create an
//!   item does not thereby decide what a key names. Setting or changing a key needs it, beside
//!   the item's own permissions; the change is said in the revision's log, which its hash covers.
//! * **Never reused** (keys (a)): a key an item had — changed, or the item deleted — is retired,
//!   not freed: no later item takes it silently. Retired keys are kept in [`KEYS_TABLE`] with
//!   when they were retired.
//! * **Written with the save** ([`Keys`], a before-commit step of the entity storage): the key a
//!   save sets is written in the save's own transaction, or the save fails with it; a deletion
//!   retires the item's key in the deleting transaction.
//! * **Read as an id** ([`resolve`]): `key:<key>` where an item's id is asked for is the item
//!   with that key, and then exactly the item's id — the same view check, the same "not found"
//!   for what the caller may not see.
//! * **Read where configuration is used** ([`named_ids`], [`seen_by`]): a menu link, a piece in a
//!   zone and the home page may name an item `key:<type>/<key>`. It is resolved when the page is
//!   made, all names of a page in one statement, to the id, which is then decided about like any
//!   id. Every key moves in the transaction of an entity's save or deletion, or of a type's
//!   rename, and each of these moves the change counter the cached pages are kept by.
//! * **No answer tells that a hidden item has a key**: whoever may not view it hears of it what
//!   they would hear of a key no item has, and a key that is not free is refused with one sentence
//!   whether an item they may not view has it or an item had it once ([`not_free`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use corlith_auth::Principal;
use corlith_core::{Error, Identifier, KeyName, Result, msg};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Db, Timestamp, Tx};
use corlith_entity::{BeforeCommit, Deleting, Entity, EntityQuery, Restriction, Written};
use uuid::Uuid;

use crate::AppContext;
use crate::access::EntityEdit;
use crate::stages::items::MoveRequest;

/// The table of keys, current and retired.
pub const KEYS_TABLE: &str = "entity_keys";
/// Who may give content items and terms their keys (declared by the system module).
pub const SET_KEYS: &str = "content.set_keys";
/// How an id names an item by its key: `key:<key>`.
pub use corlith_core::KEY_PREFIX;

/// A key a save sets: of item `item` (`None`: the item the save creates) of `entity_type` /
/// `subtype`, by the save whose revision's log is `log` (what names the key in the item's
/// history, covered by the revision's hash).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Keying {
    pub entity_type: String,
    pub subtype: String,
    pub key: Identifier,
    pub item: Option<Uuid>,
    pub log: String,
    /// The save may replace a key the item has (retiring it for ever): only the destructive
    /// re-key tools say so. Every other keying gives a first key, and the step refuses one that
    /// would retire a key (forty-fourth review AK7).
    pub replace: bool,
}

impl Keying {
    /// The log of the revision that sets `key`: on a new item, or on an existing one.
    pub(crate) fn log_for(key: &Identifier, created: bool) -> String {
        if created {
            format!("Created with the key {key}")
        } else {
            format!("Key set to {key}")
        }
    }
}

tokio::task_local! {
    /// The key the saves of this task set ([`keying`]).
    static KEYING: Arc<Mutex<Option<Keying>>>;
}

/// Run `work` — one save — setting `keying` with it ([`Keys`] writes it in the save's
/// transaction).
pub(crate) async fn keying<T, F>(keying: Keying, work: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    KEYING.scope(Arc::new(Mutex::new(Some(keying))), work).await
}

/// Refuse to answer a save that set `keying` as made unless item `id` holds the key now: a
/// check after the fact that the step wrote it (forty-third review AJ5).
pub(crate) async fn saved_with(db: &Db, keying: &Keying, id: Uuid) -> Result<()> {
    match held(
        db,
        &keying.entity_type,
        &keying.subtype,
        keying.key.as_str(),
    )
    .await?
    {
        Held::By(holder) if holder == id => Ok(()),
        _ => Err(Error::internal(
            "a save whose revision names a key committed without it",
        )),
    }
}

/// `text` as a key: an identifier (lower-case letters, digits and `_`), refused on `field`.
pub fn parse(text: &str, field: &'static str) -> Result<Identifier> {
    Identifier::new(text.trim()).map_err(|_| Error::invalid(field, msg!("kernel-keys-form")))
}

/// What key `key` of `entity_type`/`subtype` is now: the item that has it, retired, or free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    Free,
    By(Uuid),
    Retired,
}

fn select_key(
    entity_type: &str,
    subtype: &str,
    key: &str,
) -> corlith_db::sea_query::SelectStatement {
    Query::select()
        .columns(["entity_id", "retired_at"])
        .from(KEYS_TABLE)
        .and_where(Expr::col("entity_type").eq(entity_type))
        .and_where(Expr::col("subtype").eq(subtype))
        .and_where(Expr::col("key").eq(key))
        .to_owned()
}

fn held_of(row: Option<(Option<Uuid>, Option<Timestamp>)>) -> Held {
    match row {
        None => Held::Free,
        Some((Some(id), None)) => Held::By(id),
        Some(_) => Held::Retired,
    }
}

/// What key `key` of `entity_type`/`subtype` is now.
pub(crate) async fn held(db: &Db, entity_type: &str, subtype: &str, key: &str) -> Result<Held> {
    Ok(held_of(
        db.fetch_optional(&select_key(entity_type, subtype, key))
            .await?,
    ))
}

/// The current keys of `ids`.
pub(crate) async fn keys_of(db: &Db, ids: &[Uuid]) -> Result<BTreeMap<Uuid, String>> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<(Uuid, String)> = db
        .fetch_all(
            &Query::select()
                .columns(["entity_id", "key"])
                .from(KEYS_TABLE)
                .and_where(Expr::col("entity_id").is_in(ids.iter().copied()))
                .and_where(Expr::col("retired_at").is_null())
                .to_owned(),
        )
        .await?;
    Ok(rows.into_iter().collect())
}

/// Every current key: (item, entity type, type, key), ordered by type and key.
pub(crate) async fn every_key(db: &Db) -> Result<Vec<(Uuid, String, String, String)>> {
    db.fetch_all(
        &Query::select()
            .columns(["entity_id", "entity_type", "subtype", "key"])
            .from(KEYS_TABLE)
            .and_where(Expr::col("retired_at").is_null())
            .order_by("entity_type", corlith_db::sea_query::Order::Asc)
            .order_by("subtype", corlith_db::sea_query::Order::Asc)
            .order_by("key", corlith_db::sea_query::Order::Asc)
            .to_owned(),
    )
    .await
}

/// An item configuration names by its key: its entity type, and the name.
pub type Reference = (&'static str, KeyName);

/// The items that have the keys `names` name now, whoever may view them: one statement however
/// many are asked for, and none for none. What is left out names nothing.
pub(crate) async fn named_ids(
    db: &Db,
    names: &BTreeSet<Reference>,
) -> Result<HashMap<Reference, Uuid>> {
    if names.is_empty() {
        return Ok(HashMap::new());
    }
    let column = |pick: fn(&Reference) -> &str| -> BTreeSet<String> {
        names.iter().map(|name| pick(name).to_owned()).collect()
    };
    let rows: Vec<(String, String, String, Uuid)> = db
        .fetch_all(
            &Query::select()
                .columns(["entity_type", "subtype", "key", "entity_id"])
                .from(KEYS_TABLE)
                .and_where(Expr::col("entity_type").is_in(column(|(entity_type, _)| entity_type)))
                .and_where(Expr::col("subtype").is_in(column(|(_, name)| name.subtype.as_str())))
                .and_where(Expr::col("key").is_in(column(|(_, name)| name.key.as_str())))
                .and_where(Expr::col("retired_at").is_null())
                .to_owned(),
        )
        .await?;
    let held: HashMap<(&str, &str, &str), Uuid> = rows
        .iter()
        .map(|(entity_type, subtype, key, id)| ((&**entity_type, &**subtype, &**key), *id))
        .collect();
    Ok(names
        .iter()
        .filter_map(|name| {
            let (entity_type, KeyName { subtype, key }) = name;
            let id = held.get(&(*entity_type, subtype.as_str(), key.as_str()))?;
            Some((name.clone(), *id))
        })
        .collect())
}

/// Whose view decides which items a reference leads to.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Viewer<'a> {
    /// The operator and the system: every item.
    Everyone,
    Of(&'a Principal),
}

impl<'a> From<&'a Option<Principal>> for Viewer<'a> {
    /// As `crate::paths::viewer_of` answers: nobody in particular may view everything.
    fn from(principal: &'a Option<Principal>) -> Self {
        principal.as_ref().map_or(Self::Everyone, Self::Of)
    }
}

/// Those of `ids` that are originals of `entity_type` and that `viewer` may view: shown by the
/// restricted query every list uses, **and** allowed one by one, as a page of the item asks. Only
/// the second hears a handler that hides a single item (`entity.<type>.<subtype>.access`).
pub(crate) async fn viewable(
    ctx: &AppContext,
    viewer: Viewer<'_>,
    entity_type: &str,
    ids: &BTreeSet<Uuid>,
) -> Result<Vec<Entity>> {
    let ids: Vec<Uuid> = ids.iter().copied().collect();
    let principal = match viewer {
        Viewer::Of(principal) => principal,
        Viewer::Everyone => {
            let mut items = ctx.entities.get_many_raw(&ids).await?;
            items.retain(|item| item.entity_type.as_str() == entity_type && !item.is_translation());
            return Ok(items);
        }
    };
    let mut found = Vec::new();
    for chunk in ids.chunks(corlith_entity::MAX_LIMIT as usize) {
        let query = EntityQuery::new(Identifier::new(entity_type)?)
            .restrict(Restriction::Ids(chunk.to_vec()))
            .limit(corlith_entity::MAX_LIMIT);
        found.extend(ctx.entity_access.query(principal, query).await?.items);
    }
    // The decision is made on what is stored, not on what a list shows of it.
    let found_ids: Vec<Uuid> = found.iter().map(|item: &Entity| item.id).collect();
    let mut allowed = BTreeSet::new();
    for stored in ctx.entities.get_many_raw(&found_ids).await? {
        let target = crate::Target::entity(&stored);
        let view = crate::Operation::View;
        if !stored.is_translation() && ctx.entity_access.allows(principal, view, &target).await? {
            allowed.insert(stored.id);
        }
    }
    found.retain(|item| allowed.contains(&item.id));
    Ok(found)
}

/// The items `names` lead `viewer` to: a name of no item and one of an item the viewer may not
/// view are both left out.
pub(crate) async fn seen(
    ctx: &AppContext,
    viewer: Viewer<'_>,
    names: &BTreeSet<Reference>,
) -> Result<HashMap<Reference, Entity>> {
    let held = named_ids(&ctx.db, names).await?;
    let mut ids: BTreeMap<&'static str, BTreeSet<Uuid>> = BTreeMap::new();
    for ((entity_type, _), id) in &held {
        ids.entry(entity_type).or_default().insert(*id);
    }
    let mut items: HashMap<Uuid, Entity> = HashMap::new();
    for (entity_type, ids) in ids {
        let found = viewable(ctx, viewer, entity_type, &ids).await?;
        items.extend(found.into_iter().map(|item| (item.id, item)));
    }
    Ok(held
        .into_iter()
        .filter_map(|(name, id)| Some((name, items.get(&id)?.clone())))
        .collect())
}

/// [`seen`] by `principal`, for the administration's pages.
pub async fn seen_by(
    ctx: &AppContext,
    principal: &Principal,
    names: &BTreeSet<Reference>,
) -> Result<HashMap<Reference, Entity>> {
    seen(ctx, Viewer::Of(principal), names).await
}

/// How `ids` are named by key: the entity type and the name of each that has one.
pub(crate) async fn names_of(
    db: &Db,
    ids: &BTreeSet<Uuid>,
) -> Result<HashMap<Uuid, (String, KeyName)>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(Uuid, String, String, String)> = db
        .fetch_all(
            &Query::select()
                .columns(["entity_id", "entity_type", "subtype", "key"])
                .from(KEYS_TABLE)
                .and_where(Expr::col("entity_id").is_in(ids.iter().copied()))
                .and_where(Expr::col("retired_at").is_null())
                .to_owned(),
        )
        .await?;
    rows.into_iter()
        .map(|(id, entity_type, subtype, key)| {
            let name = KeyName::new(Identifier::new(subtype)?, Identifier::new(key)?);
            Ok((id, (entity_type, name)))
        })
        .collect()
}

/// A retired key that a type's rename gave to one of its items, and the item that had it.
#[derive(Debug, serde::Serialize)]
pub(crate) struct Freed {
    key: String,
    former_item: Option<Uuid>,
}

/// The keys of the items of `entity_type`'s type `from` move with it to its new name `to`, in the
/// rename's transaction `db`. A key only a former type of the new name had retired gives way: that
/// type is gone, and the renamed one brings its own. Whatever still names it then names another item,
/// so those are answered, for the rename's record. One an item still has there refuses the rename.
pub(crate) async fn rename_subtype(
    db: &Db,
    entity_type: &Identifier,
    from: &Identifier,
    to: &Identifier,
) -> Result<Vec<Freed>> {
    let of = |subtype: &Identifier| {
        Expr::col("entity_type")
            .eq(entity_type.as_str())
            .and(Expr::col("subtype").eq(subtype.as_str()))
    };
    let moving: Vec<(String,)> = db
        .fetch_all(
            &Query::select()
                .column("key")
                .from(KEYS_TABLE)
                .and_where(of(from))
                .to_owned(),
        )
        .await?;
    if moving.is_empty() {
        return Ok(Vec::new());
    }
    let moving: BTreeSet<String> = moving.into_iter().map(|(key,)| key).collect();
    let there: Vec<(String, Option<Uuid>, Option<Timestamp>)> = db
        .fetch_all(
            &Query::select()
                .columns(["key", "entity_id", "retired_at"])
                .from(KEYS_TABLE)
                .and_where(of(to))
                .to_owned(),
        )
        .await?;
    let mut freed = Vec::new();
    for (key, former_item, retired) in there {
        if !moving.contains(&key) {
            continue;
        }
        // Left by a rename of a version before the keys moved with their type. The key is not
        // named: whoever renames may not be able to view the item.
        if retired.is_none() {
            return Err(Error::conflict(format!(
                "items that were once of the type `{to}` have keys there that items of `{from}` have too"
            )));
        }
        db.execute(
            &Query::delete()
                .from_table(KEYS_TABLE)
                .and_where(of(to))
                .and_where(Expr::col("key").eq(key.as_str()))
                .and_where(Expr::col("retired_at").is_not_null())
                .to_owned(),
        )
        .await?;
        freed.push(Freed { key, former_item });
    }
    db.execute(
        &Query::update()
            .table(KEYS_TABLE)
            .value("subtype", to.as_str())
            .and_where(of(from))
            .to_owned(),
    )
    .await?;
    Ok(freed)
}

/// The item `text` names among `entity_type`/`subtype`: an id, or `key:<key>` (the item that has
/// that key now). A key that names nothing is "not found", as an id that names nothing is.
pub(crate) async fn resolve(db: &Db, entity_type: &str, subtype: &str, text: &str) -> Result<Uuid> {
    let text = text.trim();
    let unknown = || Error::not_found("item");
    match text.strip_prefix(KEY_PREFIX) {
        Some(key) => match held(db, entity_type, subtype, key.trim()).await? {
            Held::By(id) => Ok(id),
            Held::Free | Held::Retired => Err(unknown()),
        },
        None => Uuid::try_parse(text).map_err(|_| unknown()),
    }
}

/// Release key `key` of `entity_type`/`subtype`, retired, so a later item may take it: the
/// operator's decision (`content.release_key`), made through the gate — `content.set_keys` under
/// its lock — and recorded as `content.key_release` in the same transaction. A key an item has,
/// or one never used, is not released.
pub(crate) async fn release(
    ctx: &AppContext,
    actor: &crate::governance::Actor,
    entity_type: &str,
    subtype: &str,
    key: &Identifier,
) -> Result<()> {
    let lock = ctx.governance.lock().await?;
    lock.require(actor, SET_KEYS).await?;
    let db = lock.db();
    let row: Option<(Option<Uuid>, Option<Timestamp>)> = db
        .fetch_optional(&select_key(entity_type, subtype, key.as_str()))
        .await?;
    let former = row.and_then(|(holder, _)| holder);
    match held_of(row) {
        Held::Retired => {}
        Held::Free => return Err(Error::not_found(format!("retired key `{key}`"))),
        Held::By(_) => return Err(Error::invalid("key", msg!("kernel-keys-not-retired"))),
    }
    db.execute(
        &Query::delete()
            .from_table(KEYS_TABLE)
            .and_where(Expr::col("entity_type").eq(entity_type))
            .and_where(Expr::col("subtype").eq(subtype))
            .and_where(Expr::col("key").eq(key.as_str()))
            .and_where(Expr::col("retired_at").is_not_null())
            .to_owned(),
    )
    .await?;
    lock.record(
        actor,
        crate::governance::actions::CONTENT_KEY_RELEASE,
        crate::governance::Target::of("key", format!("{entity_type}/{subtype}/{key}")),
        // The item that held it (forty-fourth review AK13): what the key named before it may
        // name another.
        serde_json::json!({
            "entity_type": entity_type,
            "type": subtype,
            "key": key.as_str(),
            "former_item": former,
        }),
    )
    .await?;
    lock.release().await
}

/// The refusal of a key an item has that the asker may not view, or that an item had: one
/// sentence, so it does not say which.
fn not_free() -> Error {
    Error::invalid("key", msg!("kernel-keys-not-free"))
}

/// Refuse key `key` for item `item` (`None`: a new one) unless it is free, or that item's already.
/// The item that has it is named only to a `principal` who may view it.
pub(crate) async fn check_free(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &str,
    subtype: &str,
    key: &str,
    item: Option<Uuid>,
) -> Result<()> {
    let holder = match held(&ctx.db, entity_type, subtype, key).await? {
        Held::Free => return Ok(()),
        Held::By(id) if Some(id) == item => return Ok(()),
        Held::Retired => return Err(not_free()),
        Held::By(id) => id,
    };
    let seen = viewable(
        ctx,
        Viewer::Of(principal),
        entity_type,
        &BTreeSet::from([holder]),
    )
    .await?;
    Err(match seen.first() {
        Some(item) => Error::invalid(
            "key",
            msg!("kernel-keys-taken-by", title = item.title.as_str()),
        ),
        None => not_free(),
    })
}

/// What the content form shows of an item's key.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FormKey {
    /// The key the item has.
    pub value: Option<String>,
    /// Whether the person may give it one (it has none).
    pub may_set: bool,
}

/// The key of `item` (`None`: a new one) as the content form shows it to `principal`, who edits it.
pub async fn form_key(
    ctx: &AppContext,
    principal: &Principal,
    item: Option<Uuid>,
) -> Result<FormKey> {
    let value = match item {
        Some(id) => keys_of(&ctx.db, &[id]).await?.remove(&id),
        None => None,
    };
    Ok(FormKey {
        may_set: value.is_none() && principal.can(SET_KEYS),
        value,
    })
}

/// Refuse a key asked for a translation: keys are the originals'.
pub fn none_for_translation(text: Option<&str>) -> Result<()> {
    match text.map(str::trim) {
        None | Some("") => Ok(()),
        Some(_) => Err(Error::invalid("key", msg!("kernel-keys-of-the-original"))),
    }
}

/// The key the content form asks for item `item` of `entity_type`/`subtype` (`None`: a new one),
/// checked before anything is saved: `None` when it asks for none or for the one the item has. The
/// form gives a first key only: another one would leave whatever names the item by the old one
/// naming nothing, which `content.rekey` does, with its confirmation.
pub async fn asked_in_form(
    ctx: &AppContext,
    principal: &Principal,
    (entity_type, subtype): (&Identifier, &Identifier),
    item: Option<&Entity>,
    text: Option<&str>,
) -> Result<Option<Identifier>> {
    let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    if let Some(item) = item {
        if item.is_translation() {
            none_for_translation(Some(text))?;
        }
        match keys_of(&ctx.db, &[item.id]).await?.get(&item.id) {
            Some(current) if current == text => return Ok(None),
            Some(_) => {
                return Err(Error::invalid(
                    "key",
                    msg!("kernel-keys-replace-needs-rekey"),
                ));
            }
            None => {}
        }
    }
    if !principal.can(SET_KEYS) {
        return Err(Error::access_denied(
            corlith_core::Text::from(msg!("kernel-keys-permission")).current(),
        ));
    }
    let key = parse(text, "key")?;
    check_free(
        ctx,
        principal,
        entity_type.as_str(),
        subtype.as_str(),
        key.as_str(),
        item.map(|item| item.id),
    )
    .await?;
    Ok(Some(key))
}

/// The keying of a content form's save that gives `key` to `item` (`None`: the one it creates).
fn form_keying(
    entity_type: &Identifier,
    subtype: &Identifier,
    item: Option<Uuid>,
    key: Identifier,
) -> Keying {
    Keying {
        entity_type: entity_type.to_string(),
        subtype: subtype.to_string(),
        log: Keying::log_for(&key, item.is_none()),
        key,
        item,
        replace: false,
    }
}

/// The content form's new item, with the key [`asked_in_form`] when it asked for one: written in
/// the save's own transaction, or the save fails with it.
pub async fn create_in_form(
    ctx: &AppContext,
    principal: &Principal,
    (entity_type, subtype): (Identifier, Identifier),
    edit: EntityEdit,
    request: Option<&MoveRequest>,
    key: Option<Identifier>,
) -> Result<Entity> {
    let access = &ctx.entity_access;
    let Some(key) = key else {
        return access
            .create_moving(principal, entity_type, subtype, edit, request)
            .await;
    };
    let given = form_keying(&entity_type, &subtype, None, key);
    let create = access.create_logged(principal, entity_type, subtype, edit, request, &given.log);
    let saved = keying(given.clone(), create).await?;
    saved_with(&ctx.db, &given, saved.id).await?;
    Ok(saved)
}

/// The content form's change of `item`, an original, as [`create_in_form`] makes a new one.
pub async fn update_in_form(
    ctx: &AppContext,
    principal: &Principal,
    (item, revision): (&Entity, Uuid),
    edit: EntityEdit,
    request: Option<&MoveRequest>,
    key: Option<Identifier>,
) -> Result<Entity> {
    let access = &ctx.entity_access;
    let Some(key) = key else {
        return access
            .update_moving(principal, item.id, revision, edit, request)
            .await;
    };
    let given = form_keying(&item.entity_type, &item.subtype, Some(item.id), key);
    let update =
        access.update_moving_logged(principal, item.id, revision, edit, request, &given.log);
    let saved = keying(given.clone(), update).await?;
    saved_with(&ctx.db, &given, item.id).await?;
    Ok(saved)
}

/// The item of `written` that `keying` belongs to: the one whose revision written here carries
/// the keying's log and is of its type (and, for a change, is that item).
async fn keyed_item(tx: &mut Tx, keying: &Keying, written: &[Written]) -> Result<Option<Uuid>> {
    for write in written {
        if keying.item.is_some_and(|item| item != write.entity_id) {
            continue;
        }
        let Some(revision) = corlith_entity::revision_in(tx, write.revision_id).await? else {
            continue;
        };
        if revision.log != keying.log {
            continue;
        }
        if let Some(entity) = corlith_entity::entity_in(tx, write.entity_id).await?
            && !entity.is_translation()
            && entity.entity_type.as_str() == keying.entity_type
            && entity.subtype.as_str() == keying.subtype
        {
            return Ok(Some(entity.id));
        }
    }
    Ok(None)
}

/// The kernel's keys step in every entity transaction: the key the save sets ([`keying`]),
/// written in the save's own transaction — refused, with everything the save wrote, when
/// another item has it or had it —, and the keys of deleted items retired.
///
/// The key belongs to **the** revision whose log names it (forty-third review AJ5): the step
/// writes it only in a transaction that wrote that revision of the keyed item, and leaves the
/// task's keying in place for every other one. So a save nested earlier in the task (a hook's
/// save of another item) neither takes nor commits the key, and a transaction retried after a
/// lock conflict writes it again: the revision that says "Key set to …" never commits without
/// the key.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Keys;

#[async_trait]
impl BeforeCommit for Keys {
    async fn run(&self, tx: &mut Tx, written: &[Written]) -> Result<()> {
        let Ok(Some(keying)) =
            KEYING.try_with(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).clone())
        else {
            return Ok(());
        };
        let Some(item) = keyed_item(tx, &keying, written).await? else {
            // Not the save the key belongs to: another transaction of the same task.
            return Ok(());
        };
        let key = keying.key.as_str();
        let row = tx
            .fetch_optional(
                &select_key(&keying.entity_type, &keying.subtype, key)
                    .lock_exclusive()
                    .to_owned(),
            )
            .await?;
        match held_of(row) {
            Held::By(id) if id == item => return Ok(()),
            // Taken since it was checked: whether by an item the author may view is not known here.
            Held::By(_) | Held::Retired => return Err(not_free()),
            Held::Free => {}
        }
        // A key the item has now is retired only by an explicit re-key, decided here under the
        // key's row lock in the save's own transaction, whatever a caller checked before
        // (forty-fourth review AK7).
        if !keying.replace {
            let current: Option<(String,)> = tx
                .fetch_optional(
                    &Query::select()
                        .column("key")
                        .from(KEYS_TABLE)
                        .and_where(Expr::col("entity_id").eq(item))
                        .and_where(Expr::col("retired_at").is_null())
                        .lock_exclusive()
                        .to_owned(),
                )
                .await?;
            if current.is_some() {
                return Err(Error::invalid(
                    "set_key",
                    msg!("kernel-keys-replace-needs-rekey"),
                ));
            }
        }
        let now = corlith_db::Timestamp::now();
        // The item's former key, if it had one, is retired: never reused.
        tx.execute(
            &Query::update()
                .table(KEYS_TABLE)
                .value("retired_at", now)
                .and_where(Expr::col("entity_id").eq(item))
                .and_where(Expr::col("retired_at").is_null())
                .to_owned(),
        )
        .await?;
        tx.execute(
            &Query::insert()
                .into_table(KEYS_TABLE)
                .columns(["entity_type", "subtype", "key", "entity_id", "created_at"])
                .values([
                    keying.entity_type.clone().into(),
                    keying.subtype.clone().into(),
                    key.into(),
                    item.into(),
                    now.into(),
                ])
                .map_err(Error::internal)?
                .to_owned(),
        )
        .await
        .map(drop)
    }

    async fn deleting(&self, tx: &mut Tx, deleting: &[Deleting]) -> Result<()> {
        if deleting.is_empty() {
            return Ok(());
        }
        tx.execute(
            &Query::update()
                .table(KEYS_TABLE)
                .value("retired_at", corlith_db::Timestamp::now())
                .and_where(Expr::col("entity_id").is_in(deleting.iter().map(|item| item.entity_id)))
                .and_where(Expr::col("retired_at").is_null())
                .to_owned(),
        )
        .await
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use corlith_db::Db;
    use corlith_entity::{EntityData, NewEntity, RevisionMeta};

    use super::*;

    fn name(value: &str) -> Identifier {
        Identifier::new(value).expect("an identifier")
    }

    /// Forty-third review AJ5 (exploit): the keying was taken out of the task by the first entity
    /// transaction to reach the step — a save nested earlier in the task (a hook's save of another
    /// item) committed the key in its own transaction, and a transaction retried after a lock
    /// conflict found the slot empty. The key is written only by the transaction that writes the
    /// revision whose log names it, and the slot is never emptied: another save of the task leaves
    /// it, and the keyed save writes it. The other direction: the keyed save does write it.
    #[corlith_db::test]
    async fn aj5_a_key_is_written_only_with_the_revision_that_names_it(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let article = |title: &str| {
            ctx.entities.create(
                NewEntity::new(
                    name(crate::CONTENT),
                    name("article"),
                    EntityData::new(title),
                ),
                RevisionMeta::new(None, "Created"),
            )
        };
        let keyed = article("Keyed").await.expect("an article");
        let other = article("Other").await.expect("an article");
        let key = name("hero");
        let given = Keying {
            entity_type: crate::CONTENT.to_owned(),
            subtype: "article".to_owned(),
            key: key.clone(),
            item: Some(keyed.id),
            log: Keying::log_for(&key, false),
            replace: false,
        };
        let held_now = || held(&ctx.db, crate::CONTENT, "article", "hero");
        let work = async {
            // Another save of the task first, as a hook's would be.
            ctx.entities
                .update(
                    other.id,
                    other.revision_id,
                    EntityData::new("Other, saved"),
                    RevisionMeta::new(None, "Updated"),
                )
                .await?;
            assert_eq!(
                held_now().await?,
                Held::Free,
                "another save of the task writes no key"
            );
            let still = KEYING.try_with(|slot| {
                slot.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_some()
            });
            assert_eq!(
                still.ok(),
                Some(true),
                "the keying stays for the keyed save"
            );
            ctx.entities
                .update(
                    keyed.id,
                    keyed.revision_id,
                    EntityData::new("Keyed"),
                    RevisionMeta::new(None, Keying::log_for(&key, false)),
                )
                .await
        };
        keying(given.clone(), work).await.expect("saved");
        assert_eq!(held_now().await.expect("read"), Held::By(keyed.id));
        saved_with(&ctx.db, &given, keyed.id)
            .await
            .expect("the keyed save holds its key");
    }

    /// AJ5 for a creation (exploit): the keyed save is known only by its revision's log, so a save
    /// of another new item of the same type earlier in the task — a hook's, say — took the key
    /// before. The key goes to the item created with the log that names it, and the other one
    /// gets none.
    #[corlith_db::test]
    async fn aj5_a_key_goes_to_the_created_item_its_log_names(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let key = name("hero");
        let given = Keying {
            entity_type: crate::CONTENT.to_owned(),
            subtype: "article".to_owned(),
            key: key.clone(),
            item: None,
            log: Keying::log_for(&key, true),
            replace: false,
        };
        let create = |title: &'static str, log: String| {
            ctx.entities.create(
                NewEntity::new(
                    name(crate::CONTENT),
                    name("article"),
                    EntityData::new(title),
                ),
                RevisionMeta::new(None, log),
            )
        };
        let (other, keyed) = keying(given.clone(), async {
            let other = create("Made by a hook", "Created".to_owned()).await?;
            let keyed = create("Keyed", Keying::log_for(&key, true)).await?;
            Ok((other, keyed))
        })
        .await
        .expect("saved");
        assert_eq!(
            held(&ctx.db, crate::CONTENT, "article", "hero")
                .await
                .expect("read"),
            Held::By(keyed.id),
            "not the other item ({})",
            other.id
        );
    }

    /// Forty-fourth review AK7 (exploit): the step retired the key an item had for any keying, so
    /// "a first key only" lived in two checks made before the save, outside its transaction. The
    /// step itself refuses a keying that would retire a key unless it is an explicit re-key — the
    /// save fails whole and the key stays —, and the other direction: a re-key retires it.
    #[corlith_db::test]
    async fn ak7_only_a_rekey_retires_a_key_at_the_sink(db: Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let item = ctx
            .entities
            .create(
                NewEntity::new(
                    name(crate::CONTENT),
                    name("article"),
                    EntityData::new("Keyed"),
                ),
                RevisionMeta::new(None, "Created"),
            )
            .await
            .expect("an article");
        let save = |key: &'static str, replace: bool, title: &'static str| {
            let key = name(key);
            let given = Keying {
                entity_type: crate::CONTENT.to_owned(),
                subtype: "article".to_owned(),
                key: key.clone(),
                item: Some(item.id),
                log: Keying::log_for(&key, false),
                replace,
            };
            async move {
                let latest = ctx.entities.get_raw(item.id).await?;
                keying(
                    given,
                    ctx.entities.update(
                        item.id,
                        latest.revision_id,
                        EntityData::new(title),
                        RevisionMeta::new(None, Keying::log_for(&key, false)),
                    ),
                )
                .await
            }
        };
        save("first", false, "First key")
            .await
            .expect("a first key");
        let held_now = |key: &'static str| held(&ctx.db, crate::CONTENT, "article", key);
        assert_eq!(held_now("first").await.expect("read"), Held::By(item.id));
        let refused = save("second", false, "Replaced").await;
        assert!(
            matches!(&refused, Err(Error::Validation(errors)) if !errors.get("set_key").is_empty()),
            "{refused:?}"
        );
        assert_eq!(
            held_now("first").await.expect("read"),
            Held::By(item.id),
            "the key stays"
        );
        assert_eq!(held_now("second").await.expect("read"), Held::Free);
        assert_eq!(
            ctx.entities.get_raw(item.id).await.expect("read").title,
            "First key",
            "the save failed whole"
        );
        save("second", true, "Re-keyed").await.expect("a re-key");
        assert_eq!(held_now("first").await.expect("read"), Held::Retired);
        assert_eq!(held_now("second").await.expect("read"), Held::By(item.id));
    }
}
