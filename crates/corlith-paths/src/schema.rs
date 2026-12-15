//! The paths schema, in the dialect-neutral DSL of `corlith_db::schema`.
//!
//! * `path_aliases`: one canonical alias per item and language slot (`langcode`, `und`
//!   until translations exist), unique per path and language; `manual` records that the
//!   author chose it, so a title change does not replace it.
//! * `path_redirects`: a source path (canonical, unique per language) answered with a
//!   redirect to an internal path, an external URL or a content item (`item`: resolved to the
//!   item's alias when served, so an alias that changes twice never makes a chain).
//!   `automatic` marks those made when an alias changed; `hits` and `last_used_at` are
//!   updated in batches.
//! * `page_metadata`: the page title, description and `noindex` an item sets for itself.
//! * `path_write_lock`: one row every alias and redirect write updates first, inside its own
//!   transaction, so writes that check whether a path is free and then take it are serialized
//!   across processes on every backend (fourteenth review E7: a path is unique across the
//!   site-wide slot and the language slot it reaches, which no single unique key expresses).
//! * `path_claims`: the paths another part of the site answers before aliases — a listing's
//!   page path, one segment below it when it takes an address parameter, `<path>/feed` when it
//!   has a feed (`crate::store::Claim`) — written under the same lock, so no alias, redirect or
//!   other claim is stored at a path a claim covers (fifteenth review F7).

use corlith_db::schema::{
    Check, Column, ColumnDefault, Index, Migration, Sql, Step, Table, Type, Unique,
};

use crate::PROVIDER;

const fn text(max: u32) -> Type {
    Type::Text { max: Some(max) }
}

/// Table names.
pub const ALIASES: &str = "path_aliases";
pub const REDIRECTS: &str = "path_redirects";
pub const METADATA: &str = "page_metadata";
pub const WRITE_LOCK: &str = "path_write_lock";
pub const CLAIMS: &str = "path_claims";

/// The language slot of everything until translations exist.
pub const NO_LANGUAGE: &str = "und";

/// The unique constraints a duplicate is reported by.
pub const ALIAS_PATH_KEY: &str = "path_aliases_path_key";
pub const ALIAS_ITEM_KEY: &str = "path_aliases_item_key";
pub const REDIRECT_SOURCE_KEY: &str = "path_redirects_source_key";

const ALIAS_TABLE: Table = Table::new(ALIASES)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("langcode", text(12)),
        Column::new("path", text(255)),
        Column::new("entity_type", text(64)),
        Column::new("entity_id", Type::Uuid),
        Column::new("manual", Type::Bool).default(ColumnDefault::Bool(false)),
        Column::new("created_at", Type::Timestamp),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["id"])
    .uniques(&[
        Unique::new(ALIAS_PATH_KEY, &["langcode", "path"]),
        Unique::new(ALIAS_ITEM_KEY, &["entity_type", "entity_id", "langcode"]),
    ]);

const REDIRECT_TABLE: Table = Table::new(REDIRECTS)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("langcode", text(12)),
        Column::new("source", text(255)),
        Column::new("target_kind", text(8)),
        Column::new("target", text(2048)),
        Column::new("entity_type", text(64)).nullable(),
        Column::new("entity_id", Type::Uuid).nullable(),
        Column::new("status", Type::Int),
        Column::new("automatic", Type::Bool).default(ColumnDefault::Bool(false)),
        Column::new("hits", Type::BigInt).default(ColumnDefault::Int(0)),
        Column::new("last_used_at", Type::Timestamp).nullable(),
        Column::new("created_at", Type::Timestamp),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["id"])
    .uniques(&[Unique::new(REDIRECT_SOURCE_KEY, &["langcode", "source"])])
    .checks(&[
        Check::new(
            "path_redirects_kind_check",
            "target_kind IN ('path', 'url', 'item')",
        ),
        Check::new(
            "path_redirects_status_check",
            "status IN (301, 302, 307, 308)",
        ),
    ]);

const METADATA_TABLE: Table = Table::new(METADATA)
    .columns(&[
        Column::new("entity_id", Type::Uuid),
        Column::new("entity_type", text(64)),
        Column::new("title", text(255)),
        Column::new("description", text(500)),
        Column::new("noindex", Type::Bool).default(ColumnDefault::Bool(false)),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["entity_id"]);

const WRITE_LOCK_TABLE: Table = Table::new(WRITE_LOCK)
    .columns(&[
        Column::new("id", Type::Int),
        Column::new("writes", Type::BigInt),
    ])
    .primary_key(&["id"])
    .checks(&[Check::new("path_write_lock_single_row", "id = 1")]);

const CLAIM_TABLE: Table = Table::new(CLAIMS)
    .columns(&[
        Column::new("path", text(255)),
        Column::new("owner", text(128)),
        Column::new("parameter", Type::Bool).default(ColumnDefault::Bool(false)),
        Column::new("feed", Type::Bool).default(ColumnDefault::Bool(false)),
    ])
    .primary_key(&["path"])
    .uniques(&[Unique::new("path_claims_owner_key", &["owner"])]);

/// The lock row exists from the start, so locking is a plain row update everywhere.
const SEED_WRITE_LOCK: &str = "INSERT INTO path_write_lock (id, writes) VALUES (1, 0)";

/// The paths schema.
pub const SCHEMA: &[Migration] = &[
    Migration::new(
        PROVIDER,
        "0001_create_paths",
        &[
            Step::CreateTable(ALIAS_TABLE),
            Step::CreateTable(REDIRECT_TABLE),
            Step::CreateTable(METADATA_TABLE),
            Step::CreateIndex(Index::new(
                "path_redirects_entity_idx",
                REDIRECTS,
                &["entity_id"],
            )),
        ],
    ),
    Migration::new(
        PROVIDER,
        "0002_path_write_lock",
        &[
            Step::CreateTable(WRITE_LOCK_TABLE),
            Step::Raw {
                postgres: Sql::Run(SEED_WRITE_LOCK),
                mysql: Sql::Run(SEED_WRITE_LOCK),
                sqlite: Sql::Run(SEED_WRITE_LOCK),
            },
        ],
    ),
    Migration::new(
        PROVIDER,
        "0003_path_claims",
        &[Step::CreateTable(CLAIM_TABLE)],
    ),
];

#[cfg(test)]
mod tests {
    use corlith_db::Dialect;
    use corlith_db::schema::render;

    use super::*;

    #[test]
    fn schema_renders_on_every_dialect() {
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
            // Four statements for the tables, two for the write lock and its row, one for the
            // path claims.
            assert_eq!(render(SCHEMA, dialect).expect("valid").len(), 7);
        }
    }
}
