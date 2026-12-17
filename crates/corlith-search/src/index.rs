//! The index behind one trait ([`SearchIndex`]): what is stored for a row, and which rows a
//! query's terms may concern.
//!
//! An index only *proposes* rows ([`Candidates`]); whether a row is a result is decided by the
//! caller on the text the searcher may see (`crate::rank`), after the item's own view
//! decision. So an index may be generous (it may propose rows a check then refuses) but must
//! never miss one: every implementation finds every row whose index words hold each term as
//! the start of a word, which the shared tests check on every database.
//!
//! * [`NativeIndex`]: each database's own facility — Postgres `tsvector` with `to_tsquery`
//!   prefix terms (`term:*`), MySQL/MariaDB `FULLTEXT` in boolean mode (`+term*`), SQLite
//!   FTS5 (`"term"*`). Terms are letters and digits only and are bound as one value, so no
//!   operator of any query language can be written through them.
//! * [`TermIndex`]: a bounded table of each document's distinct words (at most
//!   [`MAX_DISTINCT_WORDS`](crate::document::MAX_DISTINCT_WORDS)), matched by prefix — where a
//!   database's facility does not fit ([`choose`]).
//!
//! A later index (an external engine, as a package) implements the same trait, returning the
//! pairs it found ([`Candidates::Pairs`]).

use std::fmt::Debug;
use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::{Error, Result, msg};
use corlith_db::sea_query::{
    Alias, Expr, ExprTrait, Func, LikeExpr, OnConflict, Order, Query, SelectStatement,
};
use corlith_db::{Backend, Db, Dialect, Timestamp, Tx, frag};
use uuid::Uuid;

use crate::document::Document;
use crate::schema::{DOCUMENTS, FTS, TERMS};
use crate::text::Terms;

/// Most pairs an index answering with [`Candidates::Pairs`] may give.
pub const MAX_PAIRS: usize = 1000;
/// Term rows written per statement.
const TERM_BATCH: usize = 200;

/// What one query looks in: the rows of one entity type, in some languages (every language
/// when `None`), of `open` subtypes (matched on title and body) and `title_only` subtypes.
#[derive(Debug, Clone, Copy)]
pub struct Scope<'a> {
    pub entity_type: &'a str,
    pub languages: Option<&'a [String]>,
    pub open: &'a [String],
    pub title_only: &'a [String],
}

/// The rows an index proposes.
#[derive(Debug, Clone)]
pub enum Candidates {
    /// A statement selecting `(entity_id, revision_id)` of the proposed rows, joined into the
    /// entity query (`EntityQuery::rows_at`), so that access restrictions apply in the same
    /// statement.
    Rows(Box<SelectStatement>),
    /// Proposed `(entity_id, revision_id)` pairs, at most [`MAX_PAIRS`] (an index outside the
    /// database).
    Pairs(Vec<(Uuid, Uuid)>),
}

/// A search index.
#[async_trait]
pub trait SearchIndex: Send + Sync + Debug {
    /// A short name for operators (`corlith search status`).
    fn name(&self) -> &'static str;

    /// Write `document` (replacing what the row had).
    async fn store(&self, db: &Db, document: &Document) -> Result<()>;

    /// Forget the rows `entity_ids`.
    async fn remove(&self, db: &Db, entity_ids: &[Uuid]) -> Result<()>;

    /// The rows of `scope` whose words may hold every term of `terms` (never empty).
    async fn candidates(&self, db: &Db, terms: &Terms, scope: &Scope<'_>) -> Result<Candidates>;
}

/// The index that fits `db`: its own facility where it holds every index word, else the term
/// table. MySQL and MariaDB fit when they index words of three characters
/// (`innodb_ft_min_token_size` at most 3) with no stopword table of their own (their default
/// stopwords are never index words); SQLite when it has FTS5 (the bundled library does).
pub async fn choose(db: &Db) -> Result<Arc<dyn SearchIndex>> {
    let native: Arc<dyn SearchIndex> = Arc::new(NativeIndex {
        backend: db.backend(),
    });
    let fits = match db.backend() {
        Backend::Postgres => true,
        Backend::Sqlite => db.table_exists(FTS).await?,
        Backend::MySql | Backend::MariaDb => {
            let (size, server, user): (i64, String, String) = db
                .fetch_one(
                    &Query::select()
                        .expr(frag(
                            Dialect::MySql,
                            "CAST(@@innodb_ft_min_token_size AS SIGNED)",
                            Vec::<i64>::new(),
                        )?)
                        .expr(frag(
                            Dialect::MySql,
                            "CAST(COALESCE(@@innodb_ft_server_stopword_table, '') AS CHAR)",
                            Vec::<i64>::new(),
                        )?)
                        .expr(frag(
                            Dialect::MySql,
                            "CAST(COALESCE(@@innodb_ft_user_stopword_table, '') AS CHAR)",
                            Vec::<i64>::new(),
                        )?)
                        .to_owned(),
                )
                .await?;
            let fits =
                size <= crate::text::MIN_TERM_CHARS as i64 && server.is_empty() && user.is_empty();
            if !fits {
                tracing::warn!(
                    min_token_size = size,
                    "the database's full-text configuration does not index every search word; \
                     search uses its own term table"
                );
            }
            fits
        }
    };
    Ok(if fits { native } else { Arc::new(TermIndex) })
}

// ---------------------------------------------------------------------------------------
// Documents (shared by every index in the database)
// ---------------------------------------------------------------------------------------

/// A document as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub entity_id: Uuid,
    pub revision_id: Uuid,
    pub source_revision: Option<Uuid>,
    pub fields: String,
    pub title: String,
    pub body: String,
    pub title_terms: String,
    pub body_terms: String,
}

type StoredRow = (
    Uuid,
    Uuid,
    Option<Uuid>,
    String,
    String,
    String,
    String,
    String,
);

/// The stored documents of `entity_ids` (those that have one).
pub async fn documents(db: &Db, entity_ids: &[Uuid]) -> Result<Vec<Stored>> {
    if entity_ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<StoredRow> = db
        .fetch_all(
            &Query::select()
                .columns([
                    "entity_id",
                    "revision_id",
                    "source_revision",
                    "fields",
                    "title",
                    "body",
                    "title_terms",
                    "body_terms",
                ])
                .from(DOCUMENTS)
                .and_where(Expr::col("entity_id").is_in(entity_ids.iter().copied()))
                .to_owned(),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(
            |(
                entity_id,
                revision_id,
                source_revision,
                fields,
                title,
                body,
                title_terms,
                body_terms,
            )| {
                Stored {
                    entity_id,
                    revision_id,
                    source_revision,
                    fields,
                    title,
                    body,
                    title_terms,
                    body_terms,
                }
            },
        )
        .collect())
}

/// How many documents are stored.
pub async fn count(db: &Db) -> Result<u64> {
    let (count,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col("entity_id")))
                .from(DOCUMENTS)
                .to_owned(),
        )
        .await?;
    Ok(u64::try_from(count).unwrap_or_default())
}

/// Inside a subtype rename (on its transaction's handle): the documents of `entity_type`'s
/// subtype `from` belong to subtype `to` from now on, like the rows they index.
pub async fn rename_subtype(db: &Db, entity_type: &str, from: &str, to: &str) -> Result<()> {
    db.execute(
        &Query::update()
            .table(DOCUMENTS)
            .value("subtype", to)
            .and_where(Expr::col("entity_type").eq(entity_type))
            .and_where(Expr::col("subtype").eq(from))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// Up to `limit` rows whose document was written before `before` (what a rebuild that
/// started at `before` did not write: rows that no longer exist or are no longer searched).
pub async fn written_before(db: &Db, before: Timestamp, limit: u64) -> Result<Vec<Uuid>> {
    let rows: Vec<(Uuid,)> = db
        .fetch_all(
            &Query::select()
                .column("entity_id")
                .from(DOCUMENTS)
                .and_where(Expr::col("indexed_at").lt(before))
                .order_by("entity_id", Order::Asc)
                .limit(limit)
                .to_owned(),
        )
        .await?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// Every document row of `entity_ids` (rows of no document are skipped): remove them from
/// SQLite's full-text table, the term table and the documents.
async fn remove_everywhere(tx: &mut Tx, backend: Backend, entity_ids: &[Uuid]) -> Result<()> {
    if entity_ids.is_empty() {
        return Ok(());
    }
    if backend == Backend::Sqlite {
        let seqs: Vec<(Option<i64>,)> = tx
            .fetch_all(
                &Query::select()
                    .column("seq")
                    .from(DOCUMENTS)
                    .and_where(Expr::col("entity_id").is_in(entity_ids.iter().copied()))
                    .to_owned(),
            )
            .await?;
        let seqs: Vec<i64> = seqs.into_iter().filter_map(|(seq,)| seq).collect();
        if !seqs.is_empty() && tx_table_exists(tx).await? {
            tx.execute(
                &Query::delete()
                    .from_table(FTS)
                    .and_where(Expr::col("rowid").is_in(seqs))
                    .to_owned(),
            )
            .await?;
        }
    }
    tx.execute(
        &Query::delete()
            .from_table(TERMS)
            .and_where(Expr::col("document_id").is_in(entity_ids.iter().copied()))
            .to_owned(),
    )
    .await?;
    tx.execute(
        &Query::delete()
            .from_table(DOCUMENTS)
            .and_where(Expr::col("entity_id").is_in(entity_ids.iter().copied()))
            .to_owned(),
    )
    .await?;
    Ok(())
}

/// Whether SQLite's full-text table exists (it does wherever the migration ran).
async fn tx_table_exists(tx: &mut Tx) -> Result<bool> {
    let found: Option<(String,)> = tx
        .fetch_optional(
            &Query::select()
                .column("name")
                .from("sqlite_master")
                .and_where(Expr::col("name").eq(FTS))
                .to_owned(),
        )
        .await?;
    Ok(found.is_some())
}

/// Write `document`'s row (its `seq` given), replacing the row's earlier one.
async fn write_document(tx: &mut Tx, document: &Document, seq: Option<i64>) -> Result<()> {
    let columns = [
        "entity_id",
        "item_id",
        "entity_type",
        "subtype",
        "language",
        "revision_id",
        "source_revision",
        "fields",
        "title",
        "body",
        "title_terms",
        "body_terms",
        "seq",
        "indexed_at",
    ];
    tx.execute(
        &Query::insert()
            .into_table(DOCUMENTS)
            .columns(columns)
            .values([
                document.entity_id.into(),
                document.item_id.into(),
                document.entity_type.as_str().into(),
                document.subtype.as_str().into(),
                document.language.as_str().into(),
                document.revision_id.into(),
                document.source_revision.into(),
                document.fields.as_str().into(),
                document.title.as_str().into(),
                document.body.as_str().into(),
                document.title_terms.as_str().into(),
                document.body_terms.as_str().into(),
                seq.into(),
                Timestamp::now().into(),
            ])
            .map_err(Error::internal)?
            .on_conflict(
                OnConflict::column("entity_id")
                    .update_columns(columns.into_iter().filter(|c| *c != "entity_id"))
                    .to_owned(),
            )
            .to_owned(),
    )
    .await?;
    Ok(())
}

/// Every term of `terms` must match: `each` builds one term's test.
fn all_terms(terms: &Terms, each: impl Fn(&str) -> Result<Expr>) -> Result<Expr> {
    let mut tests = terms.as_slice().iter().map(|term| each(term));
    let first = tests
        .next()
        .ok_or_else(|| Error::invalid("q", msg!("search-no-words")))??;
    tests.try_fold(first, |all, test| Ok(all.and(test?)))
}

/// The statement selecting `(entity_id, revision_id)` of `scope`'s documents for which
/// `open` (on open subtypes) or `title` (on title-only subtypes) holds.
fn select_documents(scope: &Scope<'_>, open: Expr, title: Expr) -> SelectStatement {
    let mut select = Query::select()
        .columns(["entity_id", "revision_id"])
        .from(DOCUMENTS)
        .and_where(Expr::col("entity_type").eq(scope.entity_type))
        .to_owned();
    if let Some(languages) = scope.languages {
        select.and_where(Expr::col("language").is_in(languages.iter().map(String::as_str)));
    }
    let subtypes = |names: &[String]| -> Expr {
        if names.is_empty() {
            Expr::val(false)
        } else {
            Expr::col("subtype").is_in(names.iter().map(String::as_str))
        }
    };
    select.and_where(
        subtypes(scope.open)
            .and(open)
            .or(subtypes(scope.title_only).and(title)),
    );
    select
}

// ---------------------------------------------------------------------------------------
// The database's own facility
// ---------------------------------------------------------------------------------------

/// Each database's own full-text facility (see the module documentation).
#[derive(Debug, Clone, Copy)]
pub struct NativeIndex {
    pub backend: Backend,
}

impl NativeIndex {
    /// The query text of `terms` in this database's syntax (every term, as a prefix), over
    /// the title only or every column.
    pub fn query_text(&self, terms: &Terms, title_only: bool) -> String {
        let words = terms.as_slice();
        match self.backend {
            Backend::Postgres => words
                .iter()
                .map(|t| format!("{t}:*"))
                .collect::<Vec<_>>()
                .join(" & "),
            Backend::MySql | Backend::MariaDb => words
                .iter()
                .map(|t| format!("+{t}*"))
                .collect::<Vec<_>>()
                .join(" "),
            Backend::Sqlite => words
                .iter()
                .map(|t| {
                    if title_only {
                        format!("{{title_terms}} : \"{t}\"*")
                    } else {
                        format!("\"{t}\"*")
                    }
                })
                .collect::<Vec<_>>()
                .join(" AND "),
        }
    }

    /// The statement of [`Candidates::Rows`] for `terms` in `scope`.
    pub fn statement(&self, terms: &Terms, scope: &Scope<'_>) -> Result<SelectStatement> {
        if terms.is_empty() {
            return Err(Error::invalid("q", msg!("search-no-words")));
        }
        let open = self.matches(terms, false)?;
        let title = self.matches(terms, true)?;
        Ok(select_documents(scope, open, title))
    }

    fn matches(&self, terms: &Terms, title_only: bool) -> Result<Expr> {
        let text = self.query_text(terms, title_only);
        match (self.backend, title_only) {
            (Backend::Postgres, true) => frag(
                Dialect::Postgres,
                "to_tsvector('simple'::regconfig, title_terms) @@ to_tsquery('simple'::regconfig, ?)",
                [text],
            ),
            (Backend::Postgres, false) => frag(
                Dialect::Postgres,
                "(to_tsvector('simple'::regconfig, title_terms) || \
                 to_tsvector('simple'::regconfig, body_terms)) @@ to_tsquery('simple'::regconfig, ?)",
                [text],
            ),
            (Backend::MySql | Backend::MariaDb, true) => frag(
                Dialect::MySql,
                "MATCH (title_terms) AGAINST (? IN BOOLEAN MODE)",
                [text],
            ),
            (Backend::MySql | Backend::MariaDb, false) => frag(
                Dialect::MySql,
                "MATCH (title_terms, body_terms) AGAINST (? IN BOOLEAN MODE)",
                [text],
            ),
            (Backend::Sqlite, _) => frag(
                Dialect::Sqlite,
                "seq IN (SELECT rowid FROM search_fts WHERE search_fts MATCH ?)",
                [text],
            ),
        }
    }
}

#[async_trait]
impl SearchIndex for NativeIndex {
    fn name(&self) -> &'static str {
        match self.backend {
            Backend::Postgres => "postgres-tsvector",
            Backend::MySql | Backend::MariaDb => "mysql-fulltext",
            Backend::Sqlite => "sqlite-fts5",
        }
    }

    async fn store(&self, db: &Db, document: &Document) -> Result<()> {
        let mut tx = db.begin_write().await?;
        let seq = if self.backend == Backend::Sqlite {
            // The row keeps its number; a new row takes the next (writes are serial on SQLite).
            let existing: Option<(Option<i64>,)> = tx
                .fetch_optional(
                    &Query::select()
                        .column("seq")
                        .from(DOCUMENTS)
                        .and_where(Expr::col("entity_id").eq(document.entity_id))
                        .to_owned(),
                )
                .await?;
            let seq = match existing.and_then(|(seq,)| seq) {
                Some(seq) => seq,
                None => {
                    let (next,): (i64,) = tx
                        .fetch_one(
                            &Query::select()
                                .expr(
                                    Func::coalesce([
                                        Func::max(Expr::col("seq")).into(),
                                        Expr::val(0_i64),
                                    ])
                                    .add(1_i64),
                                )
                                .from(DOCUMENTS)
                                .to_owned(),
                        )
                        .await?;
                    next
                }
            };
            tx.execute(
                &Query::delete()
                    .from_table(FTS)
                    .and_where(Expr::col("rowid").eq(seq))
                    .to_owned(),
            )
            .await?;
            tx.execute(
                &Query::insert()
                    .into_table(FTS)
                    .columns(["rowid", "title_terms", "body_terms"])
                    .values([
                        seq.into(),
                        document.title_terms.as_str().into(),
                        document.body_terms.as_str().into(),
                    ])
                    .map_err(Error::internal)?
                    .to_owned(),
            )
            .await?;
            Some(seq)
        } else {
            None
        };
        write_document(&mut tx, document, seq).await?;
        tx.commit().await
    }

    async fn remove(&self, db: &Db, entity_ids: &[Uuid]) -> Result<()> {
        let mut tx = db.begin_write().await?;
        remove_everywhere(&mut tx, self.backend, entity_ids).await?;
        tx.commit().await
    }

    async fn candidates(&self, _db: &Db, terms: &Terms, scope: &Scope<'_>) -> Result<Candidates> {
        Ok(Candidates::Rows(Box::new(self.statement(terms, scope)?)))
    }
}

// ---------------------------------------------------------------------------------------
// The term table
// ---------------------------------------------------------------------------------------

/// The bounded term table (see the module documentation).
#[derive(Debug, Clone, Copy, Default)]
pub struct TermIndex;

#[async_trait]
impl SearchIndex for TermIndex {
    fn name(&self) -> &'static str {
        "terms"
    }

    async fn store(&self, db: &Db, document: &Document) -> Result<()> {
        let mut tx = db.begin_write().await?;
        tx.execute(
            &Query::delete()
                .from_table(TERMS)
                .and_where(Expr::col("document_id").eq(document.entity_id))
                .to_owned(),
        )
        .await?;
        let words = document.distinct_words();
        for chunk in words.chunks(TERM_BATCH) {
            let mut insert = Query::insert()
                .into_table(TERMS)
                .columns(["document_id", "term", "in_title", "in_body"])
                .to_owned();
            for (word, in_title, in_body) in chunk {
                insert
                    .values([
                        document.entity_id.into(),
                        word.as_str().into(),
                        (*in_title).into(),
                        (*in_body).into(),
                    ])
                    .map_err(Error::internal)?;
            }
            tx.execute(&insert).await?;
        }
        write_document(&mut tx, document, None).await?;
        tx.commit().await
    }

    async fn remove(&self, db: &Db, entity_ids: &[Uuid]) -> Result<()> {
        let mut tx = db.begin_write().await?;
        remove_everywhere(&mut tx, db.backend(), entity_ids).await?;
        tx.commit().await
    }

    async fn candidates(&self, _db: &Db, terms: &Terms, scope: &Scope<'_>) -> Result<Candidates> {
        Ok(Candidates::Rows(Box::new(self.statement(terms, scope)?)))
    }
}

impl TermIndex {
    /// The statement of [`Candidates::Rows`] for `terms` in `scope`: a document holds a word
    /// starting with each term (in its title, for title-only subtypes).
    pub fn statement(&self, terms: &Terms, scope: &Scope<'_>) -> Result<SelectStatement> {
        let test = |title_only: bool| {
            all_terms(terms, |term| {
                let mut words = Query::select()
                    .column("document_id")
                    .from(TERMS)
                    .and_where(Expr::col("term").like(LikeExpr::new(format!("{term}%"))))
                    .to_owned();
                if title_only {
                    words.and_where(Expr::col("in_title").eq(true));
                }
                Ok(Expr::col((Alias::new(DOCUMENTS), Alias::new("entity_id"))).in_subquery(words))
            })
        };
        Ok(select_documents(scope, test(false)?, test(true)?))
    }
}

#[cfg(test)]
mod tests {
    use corlith_db::sea_query::{MysqlQueryBuilder, PostgresQueryBuilder, SqliteQueryBuilder};

    use super::*;

    fn render(backend: Backend, statement: &SelectStatement) -> (String, Vec<String>) {
        let (sql, values) = match backend {
            Backend::Postgres => statement.build(PostgresQueryBuilder),
            Backend::MySql | Backend::MariaDb => statement.build(MysqlQueryBuilder),
            Backend::Sqlite => statement.build(SqliteQueryBuilder),
        };
        (
            sql,
            values.0.iter().map(|value| format!("{value:?}")).collect(),
        )
    }

    #[test]
    fn query_text_is_each_databases_prefix_syntax() {
        let terms = Terms::parse("garden tools");
        let text = |backend, title| NativeIndex { backend }.query_text(&terms, title);
        assert_eq!(text(Backend::Postgres, false), "garden:* & tools:*");
        assert_eq!(text(Backend::MySql, false), "+garden* +tools*");
        assert_eq!(text(Backend::Sqlite, false), "\"garden\"* AND \"tools\"*");
        assert_eq!(
            text(Backend::Sqlite, true),
            "{title_terms} : \"garden\"* AND {title_terms} : \"tools\"*"
        );
    }

    #[test]
    fn hostile_input_never_reaches_the_statement_text() {
        let terms = Terms::parse("x'); DROP TABLE search_documents; -- \"a\" OR * NEAR(b) +c -d");
        // Terms of hostile input are letters and digits only.
        assert_eq!(
            terms.as_slice(),
            ["drop", "table", "search", "documents", "near"]
        );
        let languages = vec!["en".to_owned()];
        let open = vec!["article".to_owned()];
        let title_only = vec!["page".to_owned()];
        let scope = Scope {
            entity_type: "content",
            languages: Some(&languages),
            open: &open,
            title_only: &title_only,
        };
        for backend in Backend::ALL {
            for statement in [
                NativeIndex { backend }
                    .statement(&terms, &scope)
                    .expect("builds"),
                TermIndex.statement(&terms, &scope).expect("builds"),
            ] {
                let (sql, values) = render(backend, &statement);
                assert!(!sql.contains("DROP"), "{backend:?}: {sql}");
                assert!(!sql.contains("NEAR"), "{backend:?}: {sql}");
                assert!(!sql.contains("article"), "{backend:?}: {sql}");
                for value in &values {
                    assert!(!value.contains('\''), "{value}");
                    assert!(!value.contains('-'), "{value}");
                }
            }
        }
        assert!(
            NativeIndex {
                backend: Backend::Postgres
            }
            .statement(&Terms::default(), &scope)
            .is_err()
        );
    }

    #[test]
    fn a_query_without_terms_is_refused() {
        assert!(all_terms(&Terms::default(), |_| Ok(Expr::val(true))).is_err());
    }
}
