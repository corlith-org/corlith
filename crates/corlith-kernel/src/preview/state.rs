//! What a site holds, as digests: enough to say what changed, and nothing of what it says.
//!
//! Two of them are taken when a preview is made, one of each site, and two when it is compared. A
//! digest is of a value as it is stored. Configuration a package owns, accounts, roles, public
//! cards and packages themselves are not in it: they are never brought from a preview.

use std::collections::BTreeMap;

use corlith_core::Result;
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_entity::Entity;
use corlith_paths::schema::{ALIASES, METADATA, REDIRECTS};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{self, Actor, Authority};

/// The entity types a preview is compared in.
pub(crate) const ENTITY_TYPES: [&str; 2] = ["content", "term"];
/// Configuration that belongs to packages.
const PACKAGES: &str = "plugin.";
/// How many items are read at a time.
const PAGE: u64 = 200;

/// The parts of an item that are no field.
pub(crate) const TITLE: &str = "title";
pub(crate) const PUBLISHED: &str = "published";
pub(crate) const KEY: &str = "key";
pub(crate) const STAGE: &str = "stage";
pub(crate) const PAGE_METADATA: &str = "page metadata";
/// What a field's part begins with.
pub(crate) const FIELD: &str = "fields.";
/// The one part of what is compared whole.
pub(crate) const WHOLE: &str = "";

/// The parts of a thing, each with its digest.
pub type Parts = BTreeMap<String, String>;

/// One content item, term or translation of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemState {
    pub entity_type: String,
    pub subtype: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The item it translates, and into which language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translates: Option<(Uuid, String)>,
    /// Its latest version: the one a change builds on.
    pub revision: Uuid,
    pub parts: Parts,
}

/// An alias of an item, or a redirect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressState {
    pub redirect: bool,
    pub language: String,
    /// The item it leads to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<Uuid>,
    pub digest: String,
}

/// What a site holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// Configuration documents, menus among them. A secret one is the same whatever it holds.
    pub documents: BTreeMap<String, String>,
    pub items: BTreeMap<Uuid, ItemState>,
    /// By what they are the address of.
    pub addresses: BTreeMap<String, AddressState>,
    pub files: BTreeMap<Uuid, String>,
}

/// `value` with the members of every object in order.
fn ordered(value: &Value) -> Value {
    match value {
        Value::Object(members) => {
            let sorted: BTreeMap<&String, Value> = members
                .iter()
                .map(|(name, value)| (name, ordered(value)))
                .collect();
            json!(sorted)
        }
        Value::Array(values) => Value::Array(values.iter().map(ordered).collect()),
        other => other.clone(),
    }
}

/// The digest of `value`: 128 bits, for comparing.
pub(crate) fn digest(value: &Value) -> String {
    let hash = Sha256::digest(ordered(value).to_string().as_bytes());
    hex::encode(&hash[..16])
}

/// The parts of `item`, whose latest version is `latest`.
fn parts(item: &Entity, latest: &Entity, key: Option<&String>) -> Parts {
    let mut parts = Parts::from([
        (TITLE.to_owned(), digest(&json!(latest.title))),
        (PUBLISHED.to_owned(), digest(&json!(item.status))),
    ]);
    if let Some(key) = key {
        parts.insert(KEY.to_owned(), digest(&json!(key)));
    }
    if let Some(stage) = &latest.stage {
        parts.insert(STAGE.to_owned(), digest(&json!(stage)));
    }
    // A field that holds nothing is as one that is not there.
    let filled = latest.fields.iter().filter(|(_, value)| !value.is_null());
    parts.extend(filled.map(|(name, value)| (format!("{FIELD}{name}"), digest(value))));
    parts
}

/// The configuration compared: every document the operator exports, secrets redacted.
pub(crate) async fn documents(ctx: &AppContext, actor: &Actor) -> Result<BTreeMap<String, Value>> {
    super::operator_only(actor)?;
    let authority = governance::authority_now(ctx, actor).await?;
    documents_of(ctx, &authority).await
}

/// Of the configuration compared, what `authority` administers.
pub(super) async fn documents_of(
    ctx: &AppContext,
    authority: &Authority,
) -> Result<BTreeMap<String, Value>> {
    let mut all = crate::config_transfer::export_documents_within(ctx, authority, false).await?;
    all.retain(|name, _| !name.starts_with(PACKAGES));
    Ok(all)
}

pub(super) fn digests(documents: &BTreeMap<String, Value>) -> BTreeMap<String, String> {
    documents
        .iter()
        .map(|(name, value)| (name.clone(), digest(value)))
        .collect()
}

/// What the site of `ctx` holds now. The operator's only: it reads every item, whoever may view
/// it.
pub async fn of(ctx: &AppContext, actor: &Actor) -> Result<State> {
    let documents = digests(&documents(ctx, actor).await?);
    Ok(State {
        documents,
        ..content(ctx).await?
    })
}

/// What the site holds beside its configuration, whoever may view it: the caller answers for what
/// becomes of it.
pub(super) async fn content(ctx: &AppContext) -> Result<State> {
    Ok(State {
        documents: BTreeMap::new(),
        items: items(ctx).await?,
        addresses: addresses(ctx).await?,
        files: files(ctx).await?,
    })
}

async fn items(ctx: &AppContext) -> Result<BTreeMap<Uuid, ItemState>> {
    let keys: BTreeMap<Uuid, String> = crate::keys::every_key(&ctx.db)
        .await?
        .into_iter()
        .map(|(id, _, _, key)| (id, key))
        .collect();
    let mut found = BTreeMap::new();
    let mut after: Option<Uuid> = None;
    loop {
        let mut select = Query::select();
        select
            .column("id")
            .from("entities")
            .and_where(Expr::col("entity_type").is_in(ENTITY_TYPES))
            .order_by("id", Order::Asc)
            .limit(PAGE);
        if let Some(after) = after {
            select.and_where(Expr::col("id").gt(after));
        }
        let ids: Vec<(Uuid,)> = ctx.db.fetch_all(&select).await?;
        let ids: Vec<Uuid> = ids.into_iter().map(|(id,)| id).collect();
        let Some(last) = ids.last() else {
            break;
        };
        after = Some(*last);
        let metadata = metadata(ctx, &ids).await?;
        for item in ctx.entities.get_many_raw(&ids).await? {
            let latest = ctx.entities.latest(&item).await?;
            let key = keys.get(&item.id);
            let mut parts = parts(&item, &latest, key);
            if let Some(digest) = metadata.get(&item.id) {
                parts.insert(PAGE_METADATA.to_owned(), digest.clone());
            }
            let state = ItemState {
                entity_type: item.entity_type.to_string(),
                subtype: item.subtype.to_string(),
                key: key.cloned(),
                translates: item
                    .translation_of
                    .map(|original| (original, item.language.clone())),
                revision: latest.revision_id,
                parts,
            };
            found.insert(item.id, state);
        }
    }
    Ok(found)
}

async fn metadata(ctx: &AppContext, ids: &[Uuid]) -> Result<BTreeMap<Uuid, String>> {
    let rows: Vec<(Uuid, String, String, bool)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["entity_id", "title", "description", "noindex"])
                .from(METADATA)
                .and_where(Expr::col("entity_id").is_in(ids.iter().copied()))
                .to_owned(),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, title, description, noindex)| {
            (id, digest(&json!([title, description, noindex])))
        })
        .collect())
}

async fn addresses(ctx: &AppContext) -> Result<BTreeMap<String, AddressState>> {
    let mut found = BTreeMap::new();
    let aliases: Vec<(String, String, Uuid, bool)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["language", "path", "entity_id", "manual"])
                .from(ALIASES)
                .to_owned(),
        )
        .await?;
    for (language, path, item, manual) in aliases {
        let state = AddressState {
            redirect: false,
            item: Some(item),
            digest: digest(&json!([path, manual])),
            language,
        };
        found.insert(format!("alias:{item}:{}", state.language), state);
    }
    let redirects: Vec<(String, String, String, String, Option<Uuid>, i32)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns([
                    "language",
                    "source",
                    "target_kind",
                    "target",
                    "entity_id",
                    "status",
                ])
                .from(REDIRECTS)
                .to_owned(),
        )
        .await?;
    for (language, source, kind, target, item, status) in redirects {
        // By a digest of what it redirects: the path is not written down.
        let name = format!("redirect:{}", digest(&json!([language, source])));
        let state = AddressState {
            redirect: true,
            item,
            digest: digest(&json!([kind, target, item, status])),
            language,
        };
        found.insert(name, state);
    }
    Ok(found)
}

async fn files(ctx: &AppContext) -> Result<BTreeMap<Uuid, String>> {
    let rows: Vec<(Uuid, Option<String>, String, String)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .columns(["id", "sha256", "visibility", "status"])
                .from("files")
                .to_owned(),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, hash, visibility, status)| (id, digest(&json!([hash, visibility, status]))))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_digest_is_of_the_value_and_not_of_the_order_it_is_written_in() {
        let one: Value = serde_json::from_str(r#"{"a":1,"b":{"c":2,"d":3}}"#).expect("json");
        let other: Value = serde_json::from_str(r#"{"b":{"d":3,"c":2},"a":1}"#).expect("json");
        assert_eq!(digest(&one), digest(&other));
        assert_ne!(digest(&json!([1, 2])), digest(&json!([2, 1])));
        assert_ne!(digest(&json!("1")), digest(&json!(1)));
    }
}
