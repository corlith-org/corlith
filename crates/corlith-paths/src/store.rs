//! Storage of aliases, redirects and per-item page metadata (the tables of [`crate::schema`]).
//!
//! Reads run on a [`Db`]; every write takes the caller's transaction ([`Tx`]), so the caller
//! can record what else belongs to the change in the same transaction (the cache
//! invalidation of what was read from these tables, an audit record) and nothing is half
//! done. The rules kept here, on every write path:
//!
//! * **one canonical alias per item and language slot**, unique per path: a wanted path that
//!   another item holds, or that a manually managed redirect answers, gets the first free
//!   `-2`, `-3`, … suffix ([`assign_alias`]);
//! * **an alias that changes leaves a redirect behind**: the old path answers with a 301 to
//!   the *item* (served as its current alias, so changing twice makes no chain); a path that
//!   becomes an alias again stops redirecting;
//! * **a redirect never takes an alias's path**, and a new or changed redirect is followed
//!   through the existing ones before it is stored ([`check_chain`]): a loop or a chain of
//!   more than [`MAX_HOPS`](crate::redirect::MAX_HOPS) redirects is refused.
//!
//! * **a claimed path is no alias or redirect** (fifteenth review F7): a listing's page path,
//!   the paths one segment below it when it takes an address parameter and `<path>/feed` when
//!   it has a feed are claimed ([`Claim`], [`claim_paths`]); [`taken`] — the one answer to
//!   "is this path taken" of every writer — counts them, so a generated alias gets a suffix and
//!   a manual alias or redirect is refused, and a claim is refused over a stored alias,
//!   redirect or another claim.
//!
//! **Writes that take a path are serialized** (fourteenth review E7): [`assign_alias`] and
//! [`save_redirect`] first update the `path_write_lock` row in their transaction, so on every
//! backend a second writer waits for the first to commit and its check of which paths are
//! taken sees the first's write (the database runs at read committed). One path names one item
//! across the site-wide slot and the language slots it reaches — a rule no single unique key
//! holds — and [`PathStore::collisions`] reports pairs stored before it was enforced.
//!
//! Callers check what this module cannot see: that a path is clean and not reserved by the
//! site's routes, that a target is allowed ([`crate::target`]), and who may make the change.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use corlith_core::{Error, Result, Text, msg};
use corlith_db::sea_query::{Cond, Expr, ExprTrait, Func, Order, Query, SelectStatement};
use corlith_db::{Db, Dialect, Timestamp, Tx, frag_with, upsert};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::ItemMeta;
use crate::redirect::{ChainError, ChainWalk, Status};
use crate::schema::{
    ALIASES, CLAIMS, HELD_SOURCES, MAX_SOURCES, METADATA, NO_LANGUAGE, REDIRECTS, UNKNOWN_SOURCES,
    WRITE_LOCK,
};
use crate::slug::with_suffix;

/// How many suffixed candidates an alias tries (`-2` … `-<n>`).
pub const MAX_SUFFIX: u32 = 200;

/// A source that cannot be named: what an unreadable entry of a `sources` column is read as
/// (see `parse_sources`). No item has this id, so no answer names it.
pub const UNKNOWN_SOURCE: Uuid = Uuid::nil();

/// One alias.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alias {
    pub id: Uuid,
    pub language: String,
    pub path: String,
    pub entity_type: String,
    pub entity_id: Uuid,
    pub manual: bool,
    /// The items whose titles the path names besides its own item's (see [`AliasRequest`]).
    #[serde(default)]
    pub sources: Vec<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

type AliasRow = (
    Uuid,
    String,
    String,
    String,
    Uuid,
    bool,
    String,
    Timestamp,
    Timestamp,
);

const ALIAS_COLUMNS: [&str; 9] = [
    "id",
    "language",
    "path",
    "entity_type",
    "entity_id",
    "manual",
    "sources",
    "created_at",
    "updated_at",
];

impl From<AliasRow> for Alias {
    fn from(row: AliasRow) -> Self {
        let (id, language, path, entity_type, entity_id, manual, sources, created_at, updated_at) =
            row;
        Self {
            id,
            language,
            path,
            entity_type,
            entity_id,
            manual,
            sources: parse_sources(&sources),
            created_at: created_at.as_datetime(),
            updated_at: updated_at.as_datetime(),
        }
    }
}

/// The ids a `sources` column holds (comma-separated). An entry that is not an id — the
/// [`UNKNOWN_SOURCES`] a migration left on an address stored before sources existed, or a
/// damaged one — is read as [`UNKNOWN_SOURCE`], an item nobody may name (twenty-second review
/// N5, N6): the address answers like an unknown path until it is regenerated.
fn parse_sources(text: &str) -> Vec<Uuid> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split(',')
        .map(|id| Uuid::parse_str(id.trim()).unwrap_or(UNKNOWN_SOURCE))
        .collect()
}

/// `sources` as stored: comma-separated ids. More than [`MAX_SOURCES`] is refused, never cut
/// short (twenty-second review N6: an item left out would never be asked about).
fn sources_text(sources: &[Uuid]) -> Result<String> {
    if sources.len() > MAX_SOURCES {
        return Err(Error::internal(format!(
            "an address names {} items besides its own; at most {MAX_SOURCES} are recorded",
            sources.len()
        )));
    }
    Ok(sources
        .iter()
        .map(|id| id.hyphenated().to_string())
        .collect::<Vec<_>>()
        .join(","))
}

/// Where a stored redirect points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StoredTarget {
    /// A path on this site (checked, canonical spelling).
    Path { path: String },
    /// An external `http`/`https` URL (checked).
    Url { url: String },
    /// A content item: its current alias (or internal path) when served.
    Item { entity_type: String, id: Uuid },
}

impl StoredTarget {
    fn columns(&self) -> (&'static str, String, Option<String>, Option<Uuid>) {
        match self {
            Self::Path { path } => ("path", path.clone(), None, None),
            Self::Url { url } => ("url", url.clone(), None, None),
            Self::Item { entity_type, id } => (
                "item",
                id.hyphenated().to_string(),
                Some(entity_type.clone()),
                Some(*id),
            ),
        }
    }
}

/// One redirect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Redirect {
    pub id: Uuid,
    pub language: String,
    pub source: String,
    pub target: StoredTarget,
    pub status: Status,
    pub automatic: bool,
    pub hits: i64,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// An automatic redirect's: the sources of the alias it was (see [`Alias::sources`]).
    #[serde(default)]
    pub sources: Vec<Uuid>,
}

type RedirectRow = (
    Uuid,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<Uuid>,
    i32,
    bool,
    i64,
    Option<Timestamp>,
    Timestamp,
    Timestamp,
    String,
);

const REDIRECT_COLUMNS: [&str; 14] = [
    "id",
    "language",
    "source",
    "target_kind",
    "target",
    "entity_type",
    "entity_id",
    "status",
    "automatic",
    "hits",
    "last_used_at",
    "created_at",
    "updated_at",
    "sources",
];

fn redirect(row: RedirectRow) -> Result<Redirect> {
    let (
        id,
        language,
        source,
        kind,
        target,
        entity_type,
        entity_id,
        status,
        automatic,
        hits,
        last_used_at,
        created_at,
        updated_at,
        sources,
    ) = row;
    let target = match (kind.as_str(), entity_type, entity_id) {
        ("path", _, _) => StoredTarget::Path { path: target },
        ("url", _, _) => StoredTarget::Url { url: target },
        ("item", Some(entity_type), Some(id)) => StoredTarget::Item { entity_type, id },
        _ => {
            return Err(Error::storage(format!(
                "redirect {id} has a malformed target"
            )));
        }
    };
    let status = u16::try_from(status)
        .ok()
        .and_then(Status::from_code)
        .ok_or_else(|| Error::storage(format!("redirect {id} has the status {status}")))?;
    Ok(Redirect {
        id,
        language,
        source,
        target,
        status,
        automatic,
        hits,
        last_used_at: last_used_at.map(|at| at.as_datetime()),
        created_at: created_at.as_datetime(),
        updated_at: updated_at.as_datetime(),
        sources: parse_sources(&sources),
    })
}

/// `column` contains `needle` (a literal match: no pattern syntax).
fn contains(dialect: Dialect, column: &'static str, needle: &str) -> Result<Expr> {
    let sql = match dialect {
        Dialect::Postgres => "(strpos(?, ?) > 0)",
        Dialect::MySql | Dialect::Sqlite => "(instr(?, ?) > 0)",
    };
    frag_with(dialect, sql, [Expr::col(column), Expr::val(needle)])
}

/// `column` is one segment below `prefix` (which ends in `/`): it starts with it, and the
/// rest is not empty and has no `/` (no pattern syntax: `prefix` is a value).
fn one_segment_below(dialect: Dialect, column: &'static str, prefix: &str) -> Result<Expr> {
    // An `int` (Postgres has `substr(text, integer)` only); paths are at most 255 characters.
    let after = i32::try_from(prefix.chars().count()).unwrap_or(i32::MAX - 1) + 1;
    let sql = match dialect {
        Dialect::Postgres => "(strpos(?, ?) = 1 AND ? <> ? AND strpos(substr(?, ?), '/') = 0)",
        Dialect::MySql | Dialect::Sqlite => {
            "(instr(?, ?) = 1 AND ? <> ? AND instr(substr(?, ?), '/') = 0)"
        }
    };
    frag_with(
        dialect,
        sql,
        [
            Expr::col(column),
            Expr::val(prefix),
            Expr::col(column),
            Expr::val(prefix),
            Expr::col(column),
            Expr::val(after),
        ],
    )
}

/// `column` starts with `prefix` (a literal match: no pattern syntax).
fn starts_with(dialect: Dialect, column: &'static str, prefix: &str) -> Result<Expr> {
    let sql = match dialect {
        Dialect::Postgres => "(strpos(?, ?) = 1)",
        Dialect::MySql | Dialect::Sqlite => "(instr(?, ?) = 1)",
    };
    frag_with(dialect, sql, [Expr::col(column), Expr::val(prefix)])
}

fn now() -> Timestamp {
    Timestamp::now()
}

fn alias_select() -> SelectStatement {
    Query::select()
        .columns(ALIAS_COLUMNS)
        .from(ALIASES)
        .to_owned()
}

fn redirect_select() -> SelectStatement {
    Query::select()
        .columns(REDIRECT_COLUMNS)
        .from(REDIRECTS)
        .to_owned()
}

fn alias_at_query(language: &str, path: &str) -> SelectStatement {
    alias_select()
        .and_where(Expr::col("language").eq(language))
        .and_where(Expr::col("path").eq(path))
        .to_owned()
}

fn alias_of_query(entity_type: &str, id: Uuid, language: &str) -> SelectStatement {
    alias_select()
        .and_where(Expr::col("entity_type").eq(entity_type))
        .and_where(Expr::col("entity_id").eq(id))
        .and_where(Expr::col("language").eq(language))
        .to_owned()
}

fn redirect_at_query(language: &str, source: &str) -> SelectStatement {
    redirect_select()
        .and_where(Expr::col("language").eq(language))
        .and_where(Expr::col("source").eq(source))
        .to_owned()
}

/// Reads of the paths tables.
#[derive(Debug, Clone)]
pub struct PathStore {
    db: Db,
}

/// A page of a listing and how many there are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Listing<T> {
    pub items: Vec<T>,
    pub total: u64,
}

impl PathStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    /// The alias at `path` (canonical) in `language`.
    pub async fn alias_at(&self, language: &str, path: &str) -> Result<Option<Alias>> {
        let row: Option<AliasRow> = self
            .db
            .fetch_optional(&alias_at_query(language, path))
            .await?;
        Ok(row.map(Alias::from))
    }

    /// The alias of an item in `language`.
    pub async fn alias_of(
        &self,
        entity_type: &str,
        id: Uuid,
        language: &str,
    ) -> Result<Option<Alias>> {
        let row: Option<AliasRow> = self
            .db
            .fetch_optional(&alias_of_query(entity_type, id, language))
            .await?;
        Ok(row.map(Alias::from))
    }

    /// The alias paths of `ids` (items of `entity_type`) in `language`, by item.
    pub async fn aliases_of(
        &self,
        entity_type: &str,
        ids: &[Uuid],
        language: &str,
    ) -> Result<HashMap<Uuid, String>> {
        let mut found = HashMap::new();
        for chunk in ids.chunks(500) {
            let rows: Vec<(Uuid, String)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .columns(["entity_id", "path"])
                        .from(ALIASES)
                        .and_where(Expr::col("entity_type").eq(entity_type))
                        .and_where(Expr::col("language").eq(language))
                        .and_where(Expr::col("entity_id").is_in(chunk.iter().copied()))
                        .to_owned(),
                )
                .await?;
            found.extend(rows);
        }
        Ok(found)
    }

    /// The aliases of `ids` (items of `entity_type`) in `language`, by item: each path with its
    /// sources ([`Alias::sources`]).
    pub async fn aliases_with_sources(
        &self,
        entity_type: &str,
        ids: &[Uuid],
        language: &str,
    ) -> Result<HashMap<Uuid, (String, Vec<Uuid>)>> {
        let mut found = HashMap::new();
        for chunk in ids.chunks(500) {
            let rows: Vec<(Uuid, String, String)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .columns(["entity_id", "path", "sources"])
                        .from(ALIASES)
                        .and_where(Expr::col("entity_type").eq(entity_type))
                        .and_where(Expr::col("language").eq(language))
                        .and_where(Expr::col("entity_id").is_in(chunk.iter().copied()))
                        .to_owned(),
                )
                .await?;
            found.extend(
                rows.into_iter()
                    .map(|(id, path, sources)| (id, (path, parse_sources(&sources)))),
            );
        }
        Ok(found)
    }

    /// How many addresses the items `ids` have, and how many redirects lead to them: what goes when
    /// they are deleted ([`forget_item`]).
    pub async fn going_with(&self, ids: &[Uuid]) -> Result<(u64, u64)> {
        let count = |table: &'static str, chunk: &[Uuid]| {
            Query::select()
                .expr(Expr::col("id").count())
                .from(table)
                .and_where(Expr::col("entity_id").is_in(chunk.iter().copied()))
                .to_owned()
        };
        let (mut addresses, mut redirects) = (0, 0);
        for chunk in ids.chunks(500) {
            let (found,): (i64,) = self.db.fetch_one(&count(ALIASES, chunk)).await?;
            addresses += u64::try_from(found).unwrap_or_default();
            let mut leading = count(REDIRECTS, chunk);
            leading.and_where(Expr::col("target_kind").eq("item"));
            let (found,): (i64,) = self.db.fetch_one(&leading).await?;
            redirects += u64::try_from(found).unwrap_or_default();
        }
        Ok((addresses, redirects))
    }

    /// The automatic redirects to item `id` of `entity_type` in slot `language` that name other
    /// items' titles (whose [`Redirect::sources`] are not empty).
    pub async fn redirects_with_sources(
        &self,
        entity_type: &str,
        id: Uuid,
        language: &str,
    ) -> Result<Vec<Redirect>> {
        let rows: Vec<RedirectRow> = self
            .db
            .fetch_all(
                &redirect_select()
                    .and_where(Expr::col("automatic").eq(true))
                    .and_where(Expr::col("target_kind").eq("item"))
                    .and_where(Expr::col("entity_type").eq(entity_type))
                    .and_where(Expr::col("entity_id").eq(id))
                    .and_where(Expr::col("language").eq(language))
                    .and_where(Expr::col("sources").ne(""))
                    .to_owned(),
            )
            .await?;
        rows.into_iter().map(redirect).collect()
    }

    /// Up to `limit` items of `entity_type` with an alias whose sources are unknown (stored
    /// before sources existed: [`UNKNOWN_SOURCES`]), to regenerate.
    pub async fn unknown_sources(&self, entity_type: &str, limit: u64) -> Result<Vec<Uuid>> {
        let rows: Vec<(Uuid,)> = self
            .db
            .fetch_all(
                &Query::select()
                    .distinct()
                    .column("entity_id")
                    .from(ALIASES)
                    .and_where(Expr::col("entity_type").eq(entity_type))
                    .and_where(Expr::col("sources").eq(UNKNOWN_SOURCES))
                    .limit(limit)
                    .to_owned(),
            )
            .await?;
        Ok(rows.into_iter().map(|(id,)| id).collect())
    }

    /// Every path that names more than one item in slots a request reaches from one another
    /// (the site-wide slot and a language's, or a manually managed redirect and an alias in
    /// such slots), at most [`MAX_COLLISIONS`] of them, by path. Writes have refused these
    /// since the thirteenth review (D4); this finds the ones stored before (fourteenth review
    /// E8). Nothing is changed: which item a path should name is the site's decision.
    pub async fn collisions(&self) -> Result<Vec<Collision>> {
        let shared: Vec<(String,)> = self
            .db
            .fetch_all(
                &Query::select()
                    .column("path")
                    .from(ALIASES)
                    .group_by_col("path")
                    // Paths of two items or more: one item's own aliases in two slots are no
                    // collision, and must not fill the limit (fifteenth review F19).
                    .and_having(Func::count_distinct(Expr::col("entity_id")).gt(1))
                    .order_by("path", Order::Asc)
                    .limit(u64::from(MAX_COLLISIONS) * 4)
                    .to_owned(),
            )
            .await?;
        let redirected: Vec<(String,)> = self
            .db
            .fetch_all(
                &Query::select()
                    .distinct()
                    .column("source")
                    .from(REDIRECTS)
                    .and_where(Expr::col("automatic").eq(false))
                    .and_where(
                        Expr::col("source")
                            .in_subquery(Query::select().column("path").from(ALIASES).to_owned()),
                    )
                    .order_by("source", Order::Asc)
                    .limit(u64::from(MAX_COLLISIONS) * 4)
                    .to_owned(),
            )
            .await?;
        let mut paths: Vec<String> = shared
            .into_iter()
            .chain(redirected)
            .map(|(path,)| path)
            .collect();
        paths.sort_unstable();
        paths.dedup();
        let mut found = Vec::new();
        for chunk in paths.chunks(200) {
            let aliases: Vec<(String, String, String, Uuid)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .columns(["path", "language", "entity_type", "entity_id"])
                        .from(ALIASES)
                        .and_where(Expr::col("path").is_in(chunk.iter().map(String::as_str)))
                        .to_owned(),
                )
                .await?;
            let redirects: Vec<(String, String)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .columns(["source", "language"])
                        .from(REDIRECTS)
                        .and_where(Expr::col("automatic").eq(false))
                        .and_where(Expr::col("source").is_in(chunk.iter().map(String::as_str)))
                        .to_owned(),
                )
                .await?;
            for path in chunk {
                let mut held: Vec<Held> = aliases
                    .iter()
                    .filter(|(at, ..)| at == path)
                    .map(|(_, language, entity_type, entity_id)| Held {
                        language: language.clone(),
                        entity_type: Some(entity_type.clone()),
                        entity_id: Some(*entity_id),
                    })
                    .collect();
                held.extend(
                    redirects
                        .iter()
                        .filter(|(at, _)| at == path)
                        .map(|(_, language)| Held {
                            language: language.clone(),
                            entity_type: None,
                            entity_id: None,
                        }),
                );
                if crosses(&held) {
                    held.sort();
                    found.push(Collision {
                        path: path.clone(),
                        held,
                    });
                }
            }
            if found.len() >= MAX_COLLISIONS as usize {
                found.truncate(MAX_COLLISIONS as usize);
                break;
            }
        }
        Ok(found)
    }

    pub async fn alias(&self, id: Uuid) -> Result<Option<Alias>> {
        let row: Option<AliasRow> = self
            .db
            .fetch_optional(&alias_select().and_where(Expr::col("id").eq(id)).to_owned())
            .await?;
        Ok(row.map(Alias::from))
    }

    /// Aliases whose path contains `search` (all when empty), by path.
    pub async fn list_aliases(
        &self,
        search: &str,
        offset: u64,
        limit: u64,
    ) -> Result<Listing<Alias>> {
        let mut select = alias_select();
        let mut count = Query::select()
            .expr(Func::count(Expr::col("id")))
            .from(ALIASES)
            .to_owned();
        if !search.is_empty() {
            select.and_where(contains(self.db.dialect(), "path", search)?);
            count.and_where(contains(self.db.dialect(), "path", search)?);
        }
        let rows: Vec<AliasRow> = self
            .db
            .fetch_all(
                &select
                    .order_by("path", Order::Asc)
                    .limit(limit.clamp(1, 200))
                    .offset(offset)
                    .to_owned(),
            )
            .await?;
        let (total,): (i64,) = self.db.fetch_one(&count).await?;
        Ok(Listing {
            items: rows.into_iter().map(Alias::from).collect(),
            total: u64::try_from(total).unwrap_or(0),
        })
    }

    /// The redirect answering `source` (canonical) in `language`.
    pub async fn redirect_at(&self, language: &str, source: &str) -> Result<Option<Redirect>> {
        let row: Option<RedirectRow> = self
            .db
            .fetch_optional(&redirect_at_query(language, source))
            .await?;
        row.map(redirect).transpose()
    }

    pub async fn redirect(&self, id: Uuid) -> Result<Option<Redirect>> {
        let row: Option<RedirectRow> = self
            .db
            .fetch_optional(
                &redirect_select()
                    .and_where(Expr::col("id").eq(id))
                    .to_owned(),
            )
            .await?;
        row.map(redirect).transpose()
    }

    /// Redirects whose source or target contains `search` (all when empty), newest first.
    pub async fn list_redirects(
        &self,
        search: &str,
        offset: u64,
        limit: u64,
    ) -> Result<Listing<Redirect>> {
        let mut select = redirect_select();
        let mut count = Query::select()
            .expr(Func::count(Expr::col("id")))
            .from(REDIRECTS)
            .to_owned();
        if !search.is_empty() {
            let dialect = self.db.dialect();
            let filter = || -> Result<Cond> {
                Ok(Cond::any()
                    .add(contains(dialect, "source", search)?)
                    .add(contains(dialect, "target", search)?))
            };
            select.cond_where(filter()?);
            count.cond_where(filter()?);
        }
        let rows: Vec<RedirectRow> = self
            .db
            .fetch_all(
                &select
                    .order_by("created_at", Order::Desc)
                    .order_by("source", Order::Asc)
                    .limit(limit.clamp(1, 200))
                    .offset(offset)
                    .to_owned(),
            )
            .await?;
        let (total,): (i64,) = self.db.fetch_one(&count).await?;
        Ok(Listing {
            items: rows.into_iter().map(redirect).collect::<Result<_>>()?,
            total: u64::try_from(total).unwrap_or(0),
        })
    }

    /// The page metadata an item set for itself.
    pub async fn metadata(&self, id: Uuid) -> Result<Option<ItemMeta>> {
        Ok(self.db.fetch_optional(&metadata_of(id)).await?.map(meta))
    }

    /// Which of `ids` asked not to be indexed.
    pub async fn noindexed(&self, ids: &[Uuid]) -> Result<HashSet<Uuid>> {
        let mut found = HashSet::new();
        for chunk in ids.chunks(500) {
            let rows: Vec<(Uuid,)> = self
                .db
                .fetch_all(
                    &Query::select()
                        .column("entity_id")
                        .from(METADATA)
                        .and_where(Expr::col("noindex").eq(true))
                        .and_where(Expr::col("entity_id").is_in(chunk.iter().copied()))
                        .to_owned(),
                )
                .await?;
            found.extend(rows.into_iter().map(|(id,)| id));
        }
        Ok(found)
    }

    /// Add counted uses to redirects: `hits` more, used last at the given time (batched by
    /// the caller, so a busy redirect costs one write per batch, not per request).
    pub async fn record_hits(&self, hits: &[(Uuid, u64, DateTime<Utc>)]) -> Result<()> {
        for (id, count, at) in hits {
            let count = i64::try_from(*count).unwrap_or(i64::MAX);
            self.db
                .execute(
                    &Query::update()
                        .table(REDIRECTS)
                        .value("hits", Expr::col("hits").add(count))
                        .value("last_used_at", Timestamp::saturating(*at))
                        .and_where(Expr::col("id").eq(*id))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}

/// An alias to give an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasRequest {
    pub entity_type: String,
    pub entity_id: Uuid,
    pub language: String,
    /// Clean and not reserved (the caller checked).
    pub path: String,
    /// The author chose it (a title change keeps it).
    pub manual: bool,
    /// The items whose titles the path names besides its own item's — a term's parents, top
    /// first; empty for every pattern without `{parents}` — so it answers only while each of
    /// them may still be named publicly (twentieth review L1). They belong to the path text
    /// (twenty-second review N2): a manual request that keeps the current path with none keeps
    /// the stored ones.
    pub sources: Vec<Uuid>,
    /// Leave an automatic redirect at the previous path. It keeps the previous alias's
    /// sources, so it answers only while they may be named, and holds its path meanwhile
    /// (twenty-second review N4).
    pub leave_redirect: bool,
    /// May take a path where another item's automatic redirect answers, deleting it (an
    /// explicit alias of someone who manages redirects; twentieth review L3). Otherwise such a
    /// path is taken, and the next free suffix is chosen.
    pub displace: bool,
    /// How many automatic redirects the item keeps in this slot, the newest (twentieth
    /// review L4).
    pub keep_redirects: u32,
}

/// At most how many collisions [`PathStore::collisions`] reports.
pub const MAX_COLLISIONS: u32 = 500;

/// One path that names more than one thing in slots that reach one another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Collision {
    pub path: String,
    pub held: Vec<Held>,
}

/// Who holds a colliding path: an alias (its item) or a manually managed redirect (no item).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Held {
    pub language: String,
    pub entity_type: Option<String>,
    pub entity_id: Option<Uuid>,
}

/// Whether two of `held` (one path) collide: different holders in the same slot, or in a
/// language's slot and the site-wide one ([`reaching`]).
fn crosses(held: &[Held]) -> bool {
    held.iter().enumerate().any(|(at, one)| {
        held.iter().skip(at + 1).any(|other| {
            let reach = one.language == other.language
                || one.language == NO_LANGUAGE
                || other.language == NO_LANGUAGE;
            let same_item = one.entity_id.is_some()
                && one.entity_id == other.entity_id
                && one.entity_type == other.entity_type;
            reach && !same_item
        })
    })
}

/// What [`assign_alias`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasChange {
    pub previous: Option<Alias>,
    pub current: Alias,
    /// Other items' automatic redirects the alias took the path of, in every slot the path
    /// reaches ([`AliasRequest::displace`]; twenty-second review N10).
    pub displaced: Vec<Redirect>,
    /// The sources of the item's automatic redirects the cap pushed out (the oldest), so
    /// whoever caused it can record it (twenty-second review N4).
    pub evicted: Vec<String>,
}

impl AliasChange {
    /// The path changed (a redirect was left at the old one).
    pub fn moved(&self) -> bool {
        self.previous
            .as_ref()
            .is_some_and(|previous| previous.path != self.current.path)
    }
}

/// The slots a path in slot `language` answers in, or is answered for by (thirteenth review
/// D4): a language's own slot and the site-wide one (a request in a language falls back to the
/// site-wide alias, and language aliases are resolved first); the site-wide slot answers in
/// every language. `None`: every slot.
fn reaching(language: &str) -> Option<[&str; 2]> {
    (language != NO_LANGUAGE).then_some([language, NO_LANGUAGE])
}

/// Whether one path given to two items, in the slots `one` and `other`, would name both in some
/// request: then only one of them can have it.
pub fn slots_meet(one: &str, other: &str) -> bool {
    reaching(one).is_none_or(|slots| slots.contains(&other))
}

/// `language IN (<slots reaching language>)`, or nothing (every slot).
fn in_reaching(select: &mut SelectStatement, language: &str) {
    if let Some(slots) = reaching(language) {
        select.and_where(Expr::col("language").is_in(slots));
    }
}

/// Wait for every other write that takes a path, and hold them off until `tx` ends (see the
/// module documentation). Run first in the transaction, before anything is read.
pub async fn lock_writes(tx: &mut Tx) -> Result<()> {
    let locked = tx
        .execute(
            &Query::update()
                .table(WRITE_LOCK)
                .value("writes", Expr::col("writes").add(1))
                .and_where(Expr::col("id").eq(1))
                .to_owned(),
        )
        .await?;
    if locked != 1 {
        return Err(Error::internal("the path write lock row is missing"));
    }
    Ok(())
}

/// Whether [`assign_alias`] would give `request` its very path, with no number behind it.
/// Read-only: nothing is locked, so only the assignment itself decides.
pub async fn is_free(tx: &mut Tx, request: &AliasRequest) -> Result<bool> {
    if let Some(prefix) = under_language(tx, &request.path).await? {
        return Err(language_problem("path.alias", &prefix));
    }
    let held: Option<AliasRow> = tx
        .fetch_optional(&alias_of_query(
            &request.entity_type,
            request.entity_id,
            &request.language,
        ))
        .await?;
    if held.is_some_and(|row| Alias::from(row).path == request.path) {
        return Ok(true);
    }
    let taken = taken(
        tx,
        &request.language,
        &request.entity_type,
        request.entity_id,
        request.displace,
        std::slice::from_ref(&request.path),
    )
    .await?;
    Ok(taken.is_empty())
}

/// The candidates among `candidates` that another item's alias, a manually managed redirect
/// or — unless `displace` — another item's automatic redirect (twentieth review L3: an old
/// address keeps leading where it led) already holds — in slot `language` or in any slot a
/// request reaches it from or through (one path names one item across the site-wide slot and
/// every language's; thirteenth review D4) — or that a claim covers ([`Claim`]: a listing or a
/// language answers them first, in every language). The one answer of every writer to "is
/// this path taken".
async fn taken(
    tx: &mut Tx,
    language: &str,
    entity_type: &str,
    entity_id: Uuid,
    displace: bool,
    candidates: &[String],
) -> Result<HashSet<String>> {
    let mut aliases = Query::select()
        .columns(["path", "entity_type", "entity_id"])
        .from(ALIASES)
        .and_where(Expr::col("path").is_in(candidates.iter().map(String::as_str)))
        .to_owned();
    in_reaching(&mut aliases, language);
    let aliases: Vec<(String, String, Uuid)> = tx.fetch_all(&aliases).await?;
    let held = if displace {
        Cond::all().add(Expr::col("automatic").eq(false))
    } else {
        // Every redirect but the item's own automatic ones (its old addresses are its own).
        Cond::any()
            .add(Expr::col("automatic").eq(false))
            .add(Expr::col("target_kind").ne("item"))
            .add(Expr::col("entity_type").ne(entity_type))
            .add(Expr::col("entity_id").ne(entity_id))
    };
    let mut redirects = Query::select()
        .column("source")
        .from(REDIRECTS)
        .cond_where(held)
        .and_where(Expr::col("source").is_in(candidates.iter().map(String::as_str)))
        .to_owned();
    in_reaching(&mut redirects, language);
    let redirects: Vec<(String,)> = tx.fetch_all(&redirects).await?;
    let claimed = claimed(tx, candidates, None).await?;
    Ok(aliases
        .into_iter()
        .filter(|(_, kind, id)| !(kind == entity_type && *id == entity_id))
        .map(|(path, _, _)| path)
        .chain(redirects.into_iter().map(|(source,)| source))
        .chain(claimed)
        .collect())
}

/// A part of the site that answers paths before aliases: a listing's page (`path` itself,
/// every path one segment below it but `<path>/feed` when `parameter`, and `<path>/feed`
/// when `feed`), or a language's URL prefix (`below`: `path` and every path under it — a
/// request there is read in that language, so no address may start with it; twentieth review
/// L5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// Canonical. A claim `below` a path is one segment (`/fr`).
    pub path: String,
    pub parameter: bool,
    pub feed: bool,
    pub below: bool,
}

/// The owner prefix of the languages' claims (`language.<code>`).
pub const LANGUAGE_CLAIMS: &str = "language.";

/// The last segment of a feed's address.
pub const FEED_SEGMENT: &str = "feed";

impl Claim {
    /// Whether this claim answers the canonical path `candidate`.
    pub fn covers(&self, candidate: &str) -> bool {
        if candidate == self.path {
            return true;
        }
        if self.below
            && candidate
                .strip_prefix(self.path.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        {
            return true;
        }
        let Some(segment) = candidate
            .strip_prefix(self.path.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .filter(|segment| !segment.is_empty() && !segment.contains('/'))
        else {
            return false;
        };
        if segment == FEED_SEGMENT {
            self.feed
        } else {
            self.parameter
        }
    }

    /// Whether this claim and `other` answer a path in common.
    pub fn overlaps(&self, other: &Self) -> bool {
        // A path under a claim is covered by it, whatever lies below that path.
        self.covers(&other.path)
            || other.covers(&self.path)
            || (self.feed && other.covers(&format!("{}/{FEED_SEGMENT}", self.path)))
            || (other.feed && self.covers(&format!("{}/{FEED_SEGMENT}", other.path)))
            || (self.parameter && other.parameter && self.path == other.path)
    }
}

/// The parent of a canonical path (`/a/b` → `/a`), if it has one.
fn parent(path: &str) -> Option<&str> {
    let cut = path.rfind('/')?;
    (cut > 0).then(|| &path[..cut])
}

/// The first segment of a canonical path (`/a/b` → `/a`).
fn first_segment(path: &str) -> &str {
    match path.get(1..).and_then(|rest| rest.find('/')) {
        Some(cut) => &path[..=cut],
        None => path,
    }
}

/// The stored claims that may cover one of `candidates` (at a candidate, its parent or its
/// first segment), other than `except`'s (an owner's own).
async fn claims_near(
    tx: &mut Tx,
    candidates: &[String],
    except: Option<&str>,
) -> Result<Vec<Claim>> {
    let bases: HashSet<&str> = candidates
        .iter()
        .flat_map(|candidate| {
            std::iter::once(candidate.as_str())
                .chain(parent(candidate))
                .chain(std::iter::once(first_segment(candidate)))
        })
        .collect();
    if bases.is_empty() {
        return Ok(Vec::new());
    }
    let mut select = Query::select()
        .columns(["path", "parameter", "feed", "below"])
        .from(CLAIMS)
        .and_where(Expr::col("path").is_in(bases))
        .to_owned();
    if let Some(owner) = except {
        select.and_where(Expr::col("owner").ne(owner));
    }
    Ok(tx
        .fetch_all::<(String, bool, bool, bool)>(&select)
        .await?
        .into_iter()
        .map(|(path, parameter, feed, below)| Claim {
            path,
            parameter,
            feed,
            below,
        })
        .collect())
}

/// The candidates a stored claim covers, other than `except`'s (an owner's own).
async fn claimed(tx: &mut Tx, candidates: &[String], except: Option<&str>) -> Result<Vec<String>> {
    let claims = claims_near(tx, candidates, except).await?;
    Ok(candidates
        .iter()
        .filter(|candidate| claims.iter().any(|claim| claim.covers(candidate)))
        .cloned()
        .collect())
}

/// The language URL prefix (a claim [`below`](Claim::below) a path, without its `/`) that
/// `path` is at or under, if any: no address there is reachable, whatever its suffix.
async fn under_language(tx: &mut Tx, path: &str) -> Result<Option<String>> {
    let candidates = [path.to_owned()];
    Ok(claims_near(tx, &candidates, None)
        .await?
        .into_iter()
        .find(|claim| claim.below && claim.covers(path))
        .map(|claim| claim.path.trim_start_matches('/').to_owned()))
}

/// The refusal of an address at or under a language's URL prefix, keyed `key`.
fn language_problem(key: &str, prefix: &str) -> Error {
    Error::invalid(key, msg!("paths-alias-language", prefix = prefix))
}

/// The first stored alias (`ALIASES`, `path`) or redirect (`REDIRECTS`, `source`) at a path
/// `claim` covers, in any slot (a claim answers in every language).
fn covered_select(
    dialect: Dialect,
    claim: &Claim,
    table: &'static str,
    column: &'static str,
) -> Result<SelectStatement> {
    let feed = format!("{}/{FEED_SEGMENT}", claim.path);
    let mut covered = Cond::any().add(Expr::col(column).eq(claim.path.as_str()));
    if claim.feed {
        covered = covered.add(Expr::col(column).eq(feed.as_str()));
    }
    if claim.below {
        covered = covered.add(starts_with(dialect, column, &format!("{}/", claim.path))?);
    } else if claim.parameter {
        let below = format!("{}/", claim.path);
        covered = covered.add(
            Cond::all()
                .add(one_segment_below(dialect, column, &below)?)
                .add(Expr::col(column).ne(feed.as_str())),
        );
    }
    Ok(Query::select()
        .column(column)
        .from(table)
        .cond_where(covered)
        .limit(1)
        .to_owned())
}

/// The problems of `claim` with what `found` (the first alias and the first redirect
/// [`covered_select`] read) holds.
fn covered_problems(claim: &Claim, alias: Option<String>, redirect: Option<String>) -> Vec<Text> {
    let mut problems = Vec::new();
    match alias.filter(|path| claim.covers(path)) {
        Some(path) if path == claim.path => problems.push(msg!("paths-claim-is-alias").into()),
        Some(path) => problems.push(msg!("paths-claim-shadows-alias", path = path).into()),
        None => {}
    }
    match redirect.filter(|source| claim.covers(source)) {
        Some(source) if source == claim.path => {
            problems.push(msg!("paths-claim-is-redirect").into());
        }
        Some(source) => problems.push(msg!("paths-claim-shadows-redirect", source = source).into()),
        None => {}
    }
    problems
}

impl PathStore {
    /// The stored claims whose owner starts with `owners`, by owner.
    pub async fn claims_of(&self, owners: &str) -> Result<Vec<(String, Claim)>> {
        let select = Query::select()
            .columns(["owner", "path", "parameter", "feed", "below"])
            .from(CLAIMS)
            .and_where(starts_with(self.db.dialect(), "owner", owners)?)
            .order_by("owner", Order::Asc)
            .to_owned();
        let rows: Vec<(String, String, bool, bool, bool)> = self.db.fetch_all(&select).await?;
        Ok(rows
            .into_iter()
            .map(|(owner, path, parameter, feed, below)| {
                let claim = Claim {
                    path,
                    parameter,
                    feed,
                    below,
                };
                (owner, claim)
            })
            .collect())
    }

    /// Why `claim` would shadow a stored alias or redirect (see [`claim_paths`]), if it would.
    pub async fn claim_problems(&self, claim: &Claim) -> Result<Vec<Text>> {
        let dialect = self.db.dialect();
        let alias: Option<(String,)> = self
            .db
            .fetch_optional(&covered_select(dialect, claim, ALIASES, "path")?)
            .await?;
        let redirect: Option<(String,)> = self
            .db
            .fetch_optional(&covered_select(dialect, claim, REDIRECTS, "source")?)
            .await?;
        Ok(covered_problems(
            claim,
            alias.map(|(path,)| path),
            redirect.map(|(source,)| source),
        ))
    }
}

/// Why `claim` cannot be `owner`'s, if it cannot: an alias or redirect (any slot: a claim
/// answers in every language) at a path it covers, or another owner's claim it overlaps.
async fn claim_problems(tx: &mut Tx, owner: &str, claim: &Claim) -> Result<Vec<Text>> {
    let dialect = tx.dialect();
    let alias: Option<(String,)> = tx
        .fetch_optional(&covered_select(dialect, claim, ALIASES, "path")?)
        .await?;
    let redirect: Option<(String,)> = tx
        .fetch_optional(&covered_select(dialect, claim, REDIRECTS, "source")?)
        .await?;
    let mut problems = covered_problems(
        claim,
        alias.map(|(path,)| path),
        redirect.map(|(source,)| source),
    );
    let others: Vec<(String, bool, bool, bool)> = tx
        .fetch_all(
            &Query::select()
                .columns(["path", "parameter", "feed", "below"])
                .from(CLAIMS)
                .and_where(Expr::col("owner").ne(owner))
                .to_owned(),
        )
        .await?;
    for (path, parameter, feed, below) in others {
        let other = Claim {
            path,
            parameter,
            feed,
            below,
        };
        if !claim.overlaps(&other) {
            continue;
        }
        let problem = if other.below {
            msg!(
                "paths-claim-under-language",
                prefix = other.path.trim_start_matches('/')
            )
            .into()
        } else {
            overlaps_a_listing()
        };
        if !problems.contains(&problem) {
            problems.push(problem);
        }
    }
    Ok(problems)
}

/// Why a claim overlapping another listing's is refused.
pub fn overlaps_a_listing() -> Text {
    msg!("paths-claim-overlaps-listing").into()
}

/// Store `claim` as `owner`'s, replacing its previous one (`None`: release it), under the path
/// write lock taken here: refused, keyed `page.path`, when [`claim_problems`] has any.
pub async fn claim_paths(tx: &mut Tx, owner: &str, claim: Option<&Claim>) -> Result<()> {
    lock_writes(tx).await?;
    if let Some(claim) = claim {
        let problems = claim_problems(tx, owner, claim).await?;
        if !problems.is_empty() {
            let mut errors = corlith_core::ValidationErrors::new();
            for problem in problems {
                errors.add("page.path", problem);
            }
            return Err(Error::Validation(errors));
        }
    }
    tx.execute(
        &Query::delete()
            .from_table(CLAIMS)
            .and_where(Expr::col("owner").eq(owner))
            .to_owned(),
    )
    .await?;
    if let Some(claim) = claim {
        insert_claim(tx, owner, claim).await?;
    }
    Ok(())
}

async fn insert_claim(tx: &mut Tx, owner: &str, claim: &Claim) -> Result<()> {
    tx.execute(
        &Query::insert()
            .into_table(CLAIMS)
            .columns(["path", "owner", "parameter", "feed", "below"])
            .values([
                claim.path.as_str().into(),
                owner.into(),
                claim.parameter.into(),
                claim.feed.into(),
                claim.below.into(),
            ])
            .map_err(Error::internal)?
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Replace every claim whose owner starts with `owners` (`listing.`, `language.`) with
/// `claims` (owner, claim), under the path write lock. `checked`: each is refused like
/// [`claim_paths`] (what a configuration import ends with); otherwise they are stored as they
/// are, the first of two at one path winning (adopting what was stored before claims existed,
/// at startup: `corlith db check-paths` reports what they shadow). Returns the owners left
/// without their claim.
pub async fn replace_claims(
    tx: &mut Tx,
    owners: &str,
    claims: &[(String, Claim)],
    checked: bool,
) -> Result<Vec<String>> {
    lock_writes(tx).await?;
    let dialect = tx.dialect();
    tx.execute(
        &Query::delete()
            .from_table(CLAIMS)
            .and_where(starts_with(dialect, "owner", owners)?)
            .to_owned(),
    )
    .await?;
    let mut stored: Vec<Claim> = tx
        .fetch_all::<(String, bool, bool, bool)>(
            &Query::select()
                .columns(["path", "parameter", "feed", "below"])
                .from(CLAIMS)
                .to_owned(),
        )
        .await?
        .into_iter()
        .map(|(path, parameter, feed, below)| Claim {
            path,
            parameter,
            feed,
            below,
        })
        .collect();
    let mut left_out = Vec::new();
    for (owner, claim) in claims {
        if checked {
            claim_paths(tx, owner, Some(claim)).await?;
            continue;
        }
        if stored.iter().any(|other| other.path == claim.path) {
            left_out.push(owner.clone());
            continue;
        }
        insert_claim(tx, owner, claim).await?;
        stored.push(claim.clone());
    }
    Ok(left_out)
}

/// Leave an automatic redirect at `source` (an alias of the item that was `sources`'s), then
/// keep only the item's newest `keep` automatic redirects in slot `language`. Returns the
/// sources of those pushed out.
async fn insert_automatic_redirect(
    tx: &mut Tx,
    language: &str,
    source: &str,
    entity_type: &str,
    entity_id: Uuid,
    sources: &[Uuid],
    keep: u32,
) -> Result<Vec<String>> {
    tx.execute(
        &Query::delete()
            .from_table(REDIRECTS)
            .and_where(Expr::col("language").eq(language))
            .and_where(Expr::col("source").eq(source))
            .to_owned(),
    )
    .await?;
    let target = StoredTarget::Item {
        entity_type: entity_type.to_owned(),
        id: entity_id,
    };
    insert_redirect(
        tx,
        Uuid::now_v7(),
        language,
        source,
        &target,
        Status::Moved,
        Some(sources),
    )
    .await?;
    cap_automatic(tx, entity_type, entity_id, language, keep).await
}

/// Delete item `entity_id`'s automatic redirects in slot `language` but the newest `keep`
/// (twentieth review L4: a title changed again and again leaves a bounded history). Returns
/// the sources of those deleted.
pub async fn cap_automatic(
    tx: &mut Tx,
    entity_type: &str,
    entity_id: Uuid,
    language: &str,
    keep: u32,
) -> Result<Vec<String>> {
    let rows: Vec<(Uuid, String)> = tx
        .fetch_all(
            &Query::select()
                .columns(["id", "source"])
                .from(REDIRECTS)
                .and_where(Expr::col("automatic").eq(true))
                .and_where(Expr::col("target_kind").eq("item"))
                .and_where(Expr::col("entity_type").eq(entity_type))
                .and_where(Expr::col("entity_id").eq(entity_id))
                .and_where(Expr::col("language").eq(language))
                .order_by("created_at", Order::Desc)
                .order_by("id", Order::Desc)
                .to_owned(),
        )
        .await?;
    let (dropped, sources): (Vec<Uuid>, Vec<String>) = rows
        .into_iter()
        .skip(usize::try_from(Ord::max(keep, 1)).unwrap_or(usize::MAX))
        .unzip();
    if dropped.is_empty() {
        return Ok(Vec::new());
    }
    tx.execute(
        &Query::delete()
            .from_table(REDIRECTS)
            .and_where(Expr::col("id").is_in(dropped))
            .to_owned(),
    )
    .await?;
    Ok(sources)
}

/// Insert a redirect: automatic (left by an alias whose sources were `sources`) when
/// `sources` is `Some`, else manually managed.
async fn insert_redirect(
    tx: &mut Tx,
    id: Uuid,
    language: &str,
    source: &str,
    target: &StoredTarget,
    status: Status,
    automatic: Option<&[Uuid]>,
) -> Result<()> {
    let (kind, value, entity_type, entity_id) = target.columns();
    let at = now();
    tx.execute(
        &Query::insert()
            .into_table(REDIRECTS)
            .columns([
                "id",
                "language",
                "source",
                "target_kind",
                "target",
                "entity_type",
                "entity_id",
                "status",
                "automatic",
                "hits",
                "created_at",
                "updated_at",
                "sources",
            ])
            .values([
                id.into(),
                language.into(),
                source.into(),
                kind.into(),
                value.into(),
                entity_type.into(),
                entity_id.into(),
                i32::from(status.code()).into(),
                automatic.is_some().into(),
                0_i64.into(),
                at.into(),
                at.into(),
                sources_text(automatic.unwrap_or_default())?.into(),
            ])
            .map_err(Error::internal)?
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Give an item the alias `request.path`, or the first free suffixed form of it (see the
/// module documentation). The previous path, if it differs, redirects to the item (unless
/// [`AliasRequest::leave_redirect`] is unset). A path at or under a language's URL prefix is
/// refused, keyed `path.alias`: no suffix makes it reachable.
pub async fn assign_alias(tx: &mut Tx, request: &AliasRequest) -> Result<AliasChange> {
    assign_alias_unless(tx, request, &|_| false).await
}

/// [`assign_alias`] with every path that `promised` names taken as well: one that another item is
/// about to be given, and that the store does not hold yet.
pub async fn assign_alias_unless(
    tx: &mut Tx,
    request: &AliasRequest,
    promised: &(dyn Fn(&str) -> bool + Send + Sync),
) -> Result<AliasChange> {
    lock_writes(tx).await?;
    if let Some(prefix) = under_language(tx, &request.path).await? {
        return Err(language_problem("path.alias", &prefix));
    }
    let previous: Option<Alias> = tx
        .fetch_optional::<AliasRow>(&alias_of_query(
            &request.entity_type,
            request.entity_id,
            &request.language,
        ))
        .await?
        .map(Alias::from);
    let at = now();
    if let Some(current) = &previous
        && current.path == request.path
    {
        // The path text names what it named (twenty-second review N2): a manual request that
        // keeps it, saying nothing of its sources, keeps the stored ones.
        let wanted = if request.manual && request.sources.is_empty() {
            &current.sources
        } else {
            &request.sources
        };
        if current.manual != request.manual || current.sources != *wanted {
            tx.execute(
                &Query::update()
                    .table(ALIASES)
                    .value("manual", request.manual)
                    .value("sources", sources_text(wanted)?)
                    .value("updated_at", at)
                    .and_where(Expr::col("id").eq(current.id))
                    .to_owned(),
            )
            .await?;
        }
        let mut updated = current.clone();
        updated.manual = request.manual;
        updated.sources.clone_from(wanted);
        return Ok(AliasChange {
            previous,
            current: updated,
            displaced: Vec::new(),
            evicted: Vec::new(),
        });
    }
    let sources = sources_text(&request.sources)?;
    // The first free candidate: the path itself, then `-2`, `-3`, … in batches.
    let mut chosen = None;
    let mut start = 1;
    while chosen.is_none() && start <= MAX_SUFFIX {
        let end = Ord::min(start + 49, MAX_SUFFIX);
        let candidates: Vec<String> = (start..=end)
            .map(|n| {
                if n == 1 {
                    request.path.clone()
                } else {
                    with_suffix(&request.path, n)
                }
            })
            .collect();
        let taken = taken(
            tx,
            &request.language,
            &request.entity_type,
            request.entity_id,
            request.displace,
            &candidates,
        )
        .await?;
        chosen = candidates
            .into_iter()
            .find(|path| !taken.contains(path) && !promised(path));
        start = end + 1;
    }
    let Some(path) = chosen else {
        return Err(Error::invalid("path.alias", msg!("paths-alias-exhausted")));
    };
    // A redirect at the chosen path stops: the path is a page again. In its own slot that is
    // the item's own automatic redirect or — only with `displace` — another item's; with
    // `displace`, another item's automatic redirect in any slot the path reaches goes too
    // (twenty-second review N10: `taken` ignored them all). Others' are reported.
    let own = StoredTarget::Item {
        entity_type: request.entity_type.clone(),
        id: request.entity_id,
    };
    let mut here = redirect_select()
        .and_where(Expr::col("source").eq(path.as_str()))
        .to_owned();
    in_reaching(&mut here, &request.language);
    let here: Vec<Redirect> = tx
        .fetch_all::<RedirectRow>(&here)
        .await?
        .into_iter()
        .map(redirect)
        .collect::<Result<_>>()?;
    let gone: Vec<Redirect> = here
        .into_iter()
        .filter(|redirect| {
            redirect.language == request.language
                || (request.displace && redirect.automatic && redirect.target != own)
        })
        .collect();
    if !gone.is_empty() {
        tx.execute(
            &Query::delete()
                .from_table(REDIRECTS)
                .and_where(Expr::col("id").is_in(gone.iter().map(|redirect| redirect.id)))
                .to_owned(),
        )
        .await?;
    }
    let displaced: Vec<Redirect> = gone
        .into_iter()
        .filter(|redirect| redirect.target != own)
        .collect();
    let mut evicted = Vec::new();
    let current = match &previous {
        Some(old) => {
            tx.execute(
                &Query::update()
                    .table(ALIASES)
                    .value("path", path.as_str())
                    .value("manual", request.manual)
                    .value("sources", sources.as_str())
                    .value("updated_at", at)
                    .and_where(Expr::col("id").eq(old.id))
                    .to_owned(),
            )
            .await?;
            // Not where it stays: an item with a number behind its address is given the same again
            // at each save, which would redirect to itself and push an old address out.
            if request.leave_redirect && old.path != path {
                evicted = insert_automatic_redirect(
                    tx,
                    &request.language,
                    &old.path,
                    &request.entity_type,
                    request.entity_id,
                    &old.sources,
                    request.keep_redirects,
                )
                .await?;
            }
            Alias {
                path,
                manual: request.manual,
                sources: request.sources.clone(),
                updated_at: at.as_datetime(),
                ..old.clone()
            }
        }
        None => {
            let id = Uuid::now_v7();
            tx.execute(
                &Query::insert()
                    .into_table(ALIASES)
                    .columns(ALIAS_COLUMNS)
                    .values([
                        id.into(),
                        request.language.as_str().into(),
                        path.as_str().into(),
                        request.entity_type.as_str().into(),
                        request.entity_id.into(),
                        request.manual.into(),
                        sources.as_str().into(),
                        at.into(),
                        at.into(),
                    ])
                    .map_err(Error::internal)?
                    .to_owned(),
            )
            .await?;
            Alias {
                id,
                language: request.language.clone(),
                path,
                entity_type: request.entity_type.clone(),
                entity_id: request.entity_id,
                manual: request.manual,
                sources: request.sources.clone(),
                created_at: at.as_datetime(),
                updated_at: at.as_datetime(),
            }
        }
    };
    Ok(AliasChange {
        previous,
        current,
        displaced,
        evicted,
    })
}

/// Remove an item's alias in `language`; with `redirect` (`Some(keep)`), its path redirects to
/// the item (now shown at its internal path), and the item keeps its newest `keep` automatic
/// redirects there. Returns the removed alias and the sources of the redirects the cap pushed
/// out (as [`AliasChange::evicted`]).
pub async fn remove_alias(
    tx: &mut Tx,
    entity_type: &str,
    entity_id: Uuid,
    language: &str,
    redirect: Option<u32>,
) -> Result<(Option<Alias>, Vec<String>)> {
    let previous: Option<Alias> = tx
        .fetch_optional::<AliasRow>(&alias_of_query(entity_type, entity_id, language))
        .await?
        .map(Alias::from);
    if let Some(old) = &previous {
        tx.execute(
            &Query::delete()
                .from_table(ALIASES)
                .and_where(Expr::col("id").eq(old.id))
                .to_owned(),
        )
        .await?;
        if let Some(keep) = redirect {
            let evicted = insert_automatic_redirect(
                tx,
                language,
                &old.path,
                entity_type,
                entity_id,
                &old.sources,
                keep,
            )
            .await?;
            return Ok((previous, evicted));
        }
    }
    Ok((previous, Vec::new()))
}

/// Mark item `entity_id`'s alias in `language` held ([`HELD_SOURCES`]) if its sources are
/// unknown ([`UNKNOWN_SOURCES`]): a regeneration looked at it and could not make it again (its
/// version is held back, or the pattern gives nothing), so it answers like an unknown path as
/// before, but [`PathStore::unknown_sources`] no longer lists it for regeneration (twenty-third
/// review P8). The next write of the item's alias replaces it. Returns how many were marked.
pub async fn hold_unknown(
    tx: &mut Tx,
    entity_type: &str,
    entity_id: Uuid,
    language: &str,
) -> Result<u64> {
    tx.execute(
        &Query::update()
            .table(ALIASES)
            .value("sources", HELD_SOURCES)
            .and_where(Expr::col("entity_type").eq(entity_type))
            .and_where(Expr::col("entity_id").eq(entity_id))
            .and_where(Expr::col("language").eq(language))
            .and_where(Expr::col("sources").eq(UNKNOWN_SOURCES))
            .to_owned(),
    )
    .await
}

/// What [`forget_item`] removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Forgotten {
    /// The item's aliases, by language.
    pub aliases: Vec<Alias>,
    /// How many redirects led to it.
    pub redirects: u64,
    /// Whether it had page metadata of its own.
    pub metadata: bool,
}

impl Forgotten {
    /// Nothing was there.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Forget an item: its aliases, the redirects to it and its metadata (it was deleted).
pub async fn forget_item(tx: &mut Tx, entity_type: &str, entity_id: Uuid) -> Result<Forgotten> {
    let aliases: Vec<Alias> = tx
        .fetch_all::<AliasRow>(
            &alias_select()
                .and_where(Expr::col("entity_type").eq(entity_type))
                .and_where(Expr::col("entity_id").eq(entity_id))
                .order_by("language", Order::Asc)
                .to_owned(),
        )
        .await?
        .into_iter()
        .map(Alias::from)
        .collect();
    tx.execute(
        &Query::delete()
            .from_table(ALIASES)
            .and_where(Expr::col("entity_type").eq(entity_type))
            .and_where(Expr::col("entity_id").eq(entity_id))
            .to_owned(),
    )
    .await?;
    let redirects = tx
        .execute(
            &Query::delete()
                .from_table(REDIRECTS)
                .and_where(Expr::col("target_kind").eq("item"))
                .and_where(Expr::col("entity_id").eq(entity_id))
                .to_owned(),
        )
        .await?;
    let metadata = tx
        .execute(
            &Query::delete()
                .from_table(METADATA)
                .and_where(Expr::col("entity_id").eq(entity_id))
                .to_owned(),
        )
        .await?;
    Ok(Forgotten {
        aliases,
        redirects,
        metadata: metadata > 0,
    })
}

/// A redirect to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectWrite {
    /// `None` creates one.
    pub id: Option<Uuid>,
    pub language: String,
    /// Canonical, not reserved (the caller checked).
    pub source: String,
    pub target: StoredTarget,
    pub status: Status,
}

/// A redirect by its slot and source.
type Place = (String, String);

/// Where a visitor sent to a stored target arrives.
struct Arrival {
    /// The address as the visitor has it, canonical.
    shown: String,
    /// The redirects that may answer there, in the order they are asked.
    places: Vec<Place>,
}

/// Every language's URL prefix (`/fr`) and code, as claimed.
async fn language_prefixes(tx: &mut Tx) -> Result<Vec<(String, String)>> {
    let rows: Vec<(String, String)> = tx
        .fetch_all(
            &Query::select()
                .columns(["path", "owner"])
                .from(CLAIMS)
                .and_where(Expr::col("below").eq(true))
                .to_owned(),
        )
        .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(path, owner)| {
            let code = owner.strip_prefix(LANGUAGE_CLAIMS)?.to_owned();
            Some((path, code))
        })
        .collect())
}

/// Where the redirect in slot `language` to the path `target` leads, spelled as sources are:
/// targets are stored encoded (`/caf%C3%A9`), with their query and with a language's prefix;
/// sources decoded, without a query but the number of an entry of another site, and without a
/// prefix, since a request for `/fr/x` is one for `/x` in French (tenth review A12,
/// seventy-eighth review). `unprefixed` is the code of the language that has no prefix, when
/// the caller knows it: a request for a path without one is in that language, whichever slot
/// the redirect that sent there is in (BS17).
fn arrival(
    prefixes: &[(String, String)],
    unprefixed: Option<&str>,
    language: &str,
    target: &str,
) -> Arrival {
    let whole = target.split('#').next().unwrap_or(target);
    let (path, query) = whole
        .split_once('?')
        .map_or((whole, None), |(path, query)| (path, Some(query)));
    let path = crate::canonical::canonicalise(path).unwrap_or_else(|| path.to_owned());
    let prefixed = prefixes.iter().find_map(|(prefix, code)| {
        let rest = path.strip_prefix(prefix.as_str())?;
        (rest.is_empty() || rest.starts_with('/')).then_some((code.as_str(), rest))
    });
    let (slot, inner) = match prefixed {
        Some((code, "")) => (code, "/"),
        Some((code, rest)) => (code, rest),
        None if unprefixed.is_some() => (unprefixed.unwrap_or(NO_LANGUAGE), path.as_str()),
        // Without a prefix only the language that has none is known to be asked for.
        None if prefixes.iter().any(|(_, code)| code == language) => (NO_LANGUAGE, path.as_str()),
        None => (language, path.as_str()),
    };
    let number = query.and_then(crate::canonical::number_in);
    let mut places = Vec::new();
    for source in number
        .map(|number| crate::canonical::numbered(inner, number))
        .into_iter()
        .chain([inner.to_owned()])
    {
        if slot != NO_LANGUAGE {
            places.push((slot.to_owned(), source.clone()));
        }
        places.push((NO_LANGUAGE.to_owned(), source));
    }
    Arrival {
        shown: number.map_or_else(
            || path.clone(),
            |number| crate::canonical::numbered(&path, number),
        ),
        places,
    }
}

/// Follow `target` through the stored redirects from a redirect at `source`, as a visitor
/// would go: a loop back to `source` (or any cycle) or a chain longer than allowed, counted
/// with the redirects that already lead to `source`, is refused (errors keyed `target`).
/// `unprefixed` names the language that has no URL prefix, if the site's languages are known.
pub async fn check_chain(
    tx: &mut Tx,
    unprefixed: Option<&str>,
    language: &str,
    source: &str,
    target: &StoredTarget,
) -> Result<()> {
    let StoredTarget::Path { path } = target else {
        return Ok(());
    };
    let refused = |error: ChainError| Error::invalid("target", error.message());
    let prefixes = language_prefixes(tx).await?;
    let own: Place = (language.to_owned(), source.to_owned());
    let mut walk = ChainWalk::new(source);
    let mut next = arrival(&prefixes, unprefixed, language, path);
    loop {
        let mut hop = None;
        for place in &next.places {
            if *place == own {
                // Two spellings of one address are both named.
                if next.shown != source {
                    walk.step(&next.shown).map_err(refused)?;
                }
                return walk.step(source).map_err(refused);
            }
            let row: Option<RedirectRow> = tx
                .fetch_optional(&redirect_at_query(&place.0, &place.1))
                .await?;
            if let Some(row) = row {
                hop = Some(redirect(row)?);
                break;
            }
        }
        walk.step(&next.shown).map_err(refused)?;
        match hop {
            Some(Redirect {
                language,
                target: StoredTarget::Path { path },
                ..
            }) => next = arrival(&prefixes, unprefixed, &language, &path),
            _ => break,
        }
    }
    // The new redirect may also continue a chain: the longest that ends at its source.
    let rows: Vec<(String, String, String)> = tx
        .fetch_all(
            &Query::select()
                .columns(["language", "source", "target"])
                .from(REDIRECTS)
                .and_where(Expr::col("target_kind").eq("path"))
                .to_owned(),
        )
        .await?;
    let known: HashSet<Place> = rows
        .iter()
        .map(|(slot, from, _)| (slot.clone(), from.clone()))
        .chain([own.clone()])
        .collect();
    let mut leading: std::collections::BTreeMap<Place, Vec<Place>> = Default::default();
    for (slot, from, to) in rows {
        let answers = arrival(&prefixes, unprefixed, &slot, &to)
            .places
            .into_iter()
            .find(|place| known.contains(place));
        if let Some(place) = answers {
            leading.entry(place).or_default().push((slot, from));
        }
    }
    let mut seen = HashSet::from([own.clone()]);
    let mut longest = vec![own];
    let mut level = vec![longest.clone()];
    while !level.is_empty() {
        let mut further = Vec::new();
        for chain in &level {
            for from in chain
                .first()
                .and_then(|first| leading.get(first))
                .into_iter()
                .flatten()
            {
                if seen.insert(from.clone()) {
                    let mut chain = chain.clone();
                    chain.insert(0, from.clone());
                    longest.clone_from(&chain);
                    further.push(chain);
                }
            }
        }
        level = further;
    }
    let before = longest.into_iter().map(|(_, source)| source).collect();
    if let Some(trail) = walk.joined(before) {
        return Err(refused(ChainError::TooLong(trail)));
    }
    Ok(())
}

/// Store a manually managed redirect (created or changed). Refused, keyed `source`: a path
/// that is an alias, or that another redirect already answers. Loops and long chains are
/// refused, keyed `target`.
pub async fn save_redirect(tx: &mut Tx, write: &RedirectWrite) -> Result<Redirect> {
    save_redirect_in(tx, None, write).await
}

/// [`save_redirect`] for a site whose language without a URL prefix is `unprefixed`, so that
/// a loop through that language's own redirects is seen.
pub async fn save_redirect_in(
    tx: &mut Tx,
    unprefixed: Option<&str>,
    write: &RedirectWrite,
) -> Result<Redirect> {
    lock_writes(tx).await?;
    // An alias in any slot a request for this source reaches answers before the redirect
    // (thirteenth review D4).
    let mut aliases = alias_select()
        .and_where(Expr::col("path").eq(write.source.as_str()))
        .limit(1)
        .to_owned();
    in_reaching(&mut aliases, &write.language);
    let alias: Option<AliasRow> = tx.fetch_optional(&aliases).await?;
    if alias.is_some() {
        return Err(Error::invalid("source", msg!("paths-source-is-alias")));
    }
    if let Some(prefix) = under_language(tx, &write.source).await? {
        return Err(Error::invalid(
            "source",
            msg!("paths-source-is-language", prefix = prefix),
        ));
    }
    if !claimed(tx, std::slice::from_ref(&write.source), None)
        .await?
        .is_empty()
    {
        return Err(Error::invalid("source", msg!("paths-source-is-listing")));
    }
    let existing: Option<RedirectRow> = tx
        .fetch_optional(&redirect_at_query(&write.language, &write.source))
        .await?;
    if let Some(existing) = existing.map(redirect).transpose()?
        && Some(existing.id) != write.id
    {
        return Err(Error::invalid("source", msg!("paths-source-redirects")));
    }
    check_chain(
        tx,
        unprefixed,
        &write.language,
        &write.source,
        &write.target,
    )
    .await?;
    let id = match write.id {
        Some(id) => {
            let (kind, value, entity_type, entity_id) = write.target.columns();
            let changed = tx
                .execute(
                    &Query::update()
                        .table(REDIRECTS)
                        .value("source", write.source.as_str())
                        .value("target_kind", kind)
                        .value("target", value)
                        .value("entity_type", entity_type)
                        .value("entity_id", entity_id)
                        .value("status", i32::from(write.status.code()))
                        .value("automatic", false)
                        .value("updated_at", now())
                        .and_where(Expr::col("id").eq(id))
                        .to_owned(),
                )
                .await?;
            if changed == 0 {
                return Err(Error::not_found("redirect"));
            }
            id
        }
        None => {
            let id = Uuid::now_v7();
            insert_redirect(
                tx,
                id,
                &write.language,
                &write.source,
                &write.target,
                write.status,
                None,
            )
            .await?;
            id
        }
    };
    let row: Option<RedirectRow> = tx
        .fetch_optional(
            &redirect_select()
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    row.map(redirect)
        .transpose()?
        .ok_or_else(|| Error::internal("a saved redirect is missing"))
}

/// Delete a redirect; returns it.
pub async fn delete_redirect(tx: &mut Tx, id: Uuid) -> Result<Option<Redirect>> {
    let row: Option<RedirectRow> = tx
        .fetch_optional(
            &redirect_select()
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    let found = row.map(redirect).transpose()?;
    if found.is_some() {
        tx.execute(
            &Query::delete()
                .from_table(REDIRECTS)
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await?;
    }
    Ok(found)
}

/// Delete an alias by id; its path redirects to the item with `redirect` (see
/// [`remove_alias`], whose answer it returns).
pub async fn delete_alias(
    tx: &mut Tx,
    id: Uuid,
    redirect: Option<u32>,
) -> Result<(Option<Alias>, Vec<String>)> {
    let row: Option<AliasRow> = tx
        .fetch_optional(&alias_select().and_where(Expr::col("id").eq(id)).to_owned())
        .await?;
    let Some(alias) = row.map(Alias::from) else {
        return Ok((None, Vec::new()));
    };
    remove_alias(
        tx,
        &alias.entity_type,
        alias.entity_id,
        &alias.language,
        redirect,
    )
    .await
}

/// What [`prune_automatic`] removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pruned {
    /// How many redirects.
    pub deleted: u64,
    /// The first of their source paths (at most the `listed` asked for), oldest first: the
    /// paths now free for anyone to take (twenty-fourth review Q7).
    pub sources: Vec<String>,
}

/// Delete automatic redirects not used since `cutoff` (never used: made before it), listing
/// the source paths of the first `listed` of them.
pub async fn prune_automatic(tx: &mut Tx, cutoff: DateTime<Utc>, listed: usize) -> Result<Pruned> {
    let cutoff = Timestamp::saturating(cutoff);
    let unused = || {
        Cond::all().add(Expr::col("automatic").eq(true)).add(
            Cond::any().add(Expr::col("last_used_at").lt(cutoff)).add(
                Cond::all()
                    .add(Expr::col("last_used_at").is_null())
                    .add(Expr::col("created_at").lt(cutoff)),
            ),
        )
    };
    let mut pruned = Pruned::default();
    loop {
        let rows: Vec<(Uuid, String)> = tx
            .fetch_all(
                &Query::select()
                    .columns(["id", "source"])
                    .from(REDIRECTS)
                    .cond_where(unused())
                    .order_by("created_at", Order::Asc)
                    .order_by("id", Order::Asc)
                    .limit(PRUNE_BATCH)
                    .to_owned(),
            )
            .await?;
        if rows.is_empty() {
            return Ok(pruned);
        }
        let ids: Vec<Uuid> = rows.iter().map(|(id, _)| *id).collect();
        pruned.deleted += tx
            .execute(
                &Query::delete()
                    .from_table(REDIRECTS)
                    .and_where(Expr::col("id").is_in(ids))
                    .to_owned(),
            )
            .await?;
        let room = listed.saturating_sub(pruned.sources.len());
        pruned
            .sources
            .extend(rows.into_iter().take(room).map(|(_, source)| source));
    }
}

/// How many redirects [`prune_automatic`] reads and deletes at once.
const PRUNE_BATCH: u64 = 500;

/// The statement that reads what `id` set for itself.
fn metadata_of(id: Uuid) -> corlith_db::sea_query::SelectStatement {
    Query::select()
        .columns(["title", "description", "noindex"])
        .from(METADATA)
        .and_where(Expr::col("entity_id").eq(id))
        .to_owned()
}

fn meta((title, description, noindex): (String, String, bool)) -> ItemMeta {
    ItemMeta {
        title,
        description,
        noindex,
    }
}

/// [`PathStore::metadata`] as `tx` sees it, before it writes anew.
pub async fn metadata_in(tx: &mut Tx, id: Uuid) -> Result<Option<ItemMeta>> {
    Ok(tx.fetch_optional(&metadata_of(id)).await?.map(meta))
}

/// Store the page metadata an item sets for itself (removed when it sets nothing).
pub async fn set_metadata(
    tx: &mut Tx,
    entity_type: &str,
    entity_id: Uuid,
    meta: &ItemMeta,
) -> Result<()> {
    if meta.is_empty() {
        return tx
            .execute(
                &Query::delete()
                    .from_table(METADATA)
                    .and_where(Expr::col("entity_id").eq(entity_id))
                    .to_owned(),
            )
            .await
            .map(drop);
    }
    tx.execute(
        &Query::insert()
            .into_table(METADATA)
            .columns([
                "entity_id",
                "entity_type",
                "title",
                "description",
                "noindex",
                "updated_at",
            ])
            .values([
                entity_id.into(),
                entity_type.into(),
                meta.title.as_str().into(),
                meta.description.as_str().into(),
                meta.noindex.into(),
                now().into(),
            ])
            .map_err(Error::internal)?
            .on_conflict(upsert(
                &["entity_id"],
                &[
                    "entity_type",
                    "title",
                    "description",
                    "noindex",
                    "updated_at",
                ],
            ))
            .to_owned(),
    )
    .await
    .map(drop)
}
