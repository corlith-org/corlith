//! The search schema, in the dialect-neutral DSL of `corlith_db::schema`, with each
//! database's own full-text index beside it.
//!
//! * `search_documents`: one row per indexed entity row ([`crate::Document`]): its item,
//!   type, subtype, language and revision, its bounded plain text and the index words of that
//!   text. `seq` is SQLite's link to its full-text table (an explicit number, since `VACUUM`
//!   may renumber implicit row ids).
//! * The full-text indexes over the index words: Postgres GIN indexes over `tsvector`
//!   expressions of the `simple` configuration (no stemming, no stopwords: the words are
//!   folded already), MySQL/MariaDB `FULLTEXT` indexes (InnoDB), SQLite an FTS5 table without
//!   content of its own (`search_fts`, its rowid the document's `seq`).
//! * `search_terms`: the bounded term table of the fallback index ([`crate::index::TermIndex`]),
//!   used where a database's facility does not fit (see [`crate::index::choose`]).

use corlith_db::schema::{Column, Index, Migration, Sql, Step, Table, Type};

/// The provider of the migrations.
pub const PROVIDER: &str = "search";
/// Table names.
pub const DOCUMENTS: &str = "search_documents";
pub const TERMS: &str = "search_terms";
/// SQLite's full-text table.
pub const FTS: &str = "search_fts";

const fn text(max: u32) -> Type {
    Type::Text { max: Some(max) }
}

const DOCUMENTS_TABLE: Table = Table::new(DOCUMENTS)
    .columns(&[
        Column::new("entity_id", Type::Uuid),
        Column::new("item_id", Type::Uuid),
        Column::new("entity_type", text(64)),
        Column::new("subtype", text(64)),
        Column::new("langcode", text(12)),
        Column::new("revision_id", Type::Uuid),
        Column::new("source_revision", Type::Uuid).nullable(),
        Column::new("fields", text(1024)),
        Column::new("title", Type::Text { max: None }),
        Column::new("body", Type::Text { max: None }),
        Column::new("title_terms", Type::Text { max: None }),
        Column::new("body_terms", Type::Text { max: None }),
        Column::new("seq", Type::BigInt).nullable(),
        Column::new("indexed_at", Type::Timestamp),
    ])
    .primary_key(&["entity_id"]);

const TERMS_TABLE: Table = Table::new(TERMS)
    .columns(&[
        Column::new("document_id", Type::Uuid),
        Column::new("term", text(64)),
        Column::new("in_title", Type::Bool),
        Column::new("in_body", Type::Bool),
    ])
    .primary_key(&["document_id", "term"]);

/// The migrations, in order.
pub const SCHEMA: &[Migration] = &[Migration::new(
    PROVIDER,
    "0001_create",
    &[
        Step::CreateTable(DOCUMENTS_TABLE),
        Step::CreateIndex(Index::new(
            "search_documents_scope_idx",
            DOCUMENTS,
            &["entity_type", "langcode", "subtype"],
        )),
        Step::CreateIndex(Index::new(
            "search_documents_item_idx",
            DOCUMENTS,
            &["item_id"],
        )),
        Step::CreateIndex(Index::new("search_documents_seq_key", DOCUMENTS, &["seq"]).unique()),
        Step::CreateIndex(Index::new(
            "search_documents_indexed_idx",
            DOCUMENTS,
            &["indexed_at"],
        )),
        Step::CreateTable(TERMS_TABLE),
        Step::CreateIndex(Index::new("search_terms_term_idx", TERMS, &["term"])),
        Step::Raw {
            postgres: Sql::Run(
                "CREATE INDEX search_documents_title_fts ON search_documents \
                 USING GIN (to_tsvector('simple'::regconfig, title_terms))",
            ),
            mysql: Sql::Run(
                "ALTER TABLE search_documents ADD FULLTEXT INDEX search_documents_title_fts \
                 (title_terms)",
            ),
            sqlite: Sql::Run(
                "CREATE VIRTUAL TABLE search_fts USING fts5(title_terms, body_terms, \
                 content='', contentless_delete=1, tokenize='unicode61 remove_diacritics 0')",
            ),
        },
        Step::Raw {
            postgres: Sql::Run(
                "CREATE INDEX search_documents_all_fts ON search_documents USING GIN \
                 ((to_tsvector('simple'::regconfig, title_terms) || \
                 to_tsvector('simple'::regconfig, body_terms)))",
            ),
            mysql: Sql::Run(
                "ALTER TABLE search_documents ADD FULLTEXT INDEX search_documents_all_fts \
                 (title_terms, body_terms)",
            ),
            sqlite: Sql::Skip,
        },
    ],
)];

#[cfg(test)]
mod tests {
    use corlith_db::Dialect;

    use super::*;

    #[test]
    fn the_schema_renders_on_every_dialect() {
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
            let statements = corlith_db::schema::render(SCHEMA, dialect).expect("renders");
            assert!(
                statements.iter().any(|s| s.contains(DOCUMENTS)),
                "{dialect:?}"
            );
        }
        let sqlite = corlith_db::schema::render(SCHEMA, Dialect::Sqlite).expect("renders");
        assert!(sqlite.iter().any(|s| s.contains("fts5")));
    }
}
