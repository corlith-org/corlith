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

use corlith_db::schema::{
    Check, Column, ColumnDefault, Index, Migration, Step, Table, Type, Unique,
};

use crate::PROVIDER;

const fn text(max: u32) -> Type {
    Type::Text { max: Some(max) }
}

/// Table names.
pub const ALIASES: &str = "path_aliases";
pub const REDIRECTS: &str = "path_redirects";
pub const METADATA: &str = "page_metadata";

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

/// The paths schema.
pub const SCHEMA: &[Migration] = &[Migration::new(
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
)];

#[cfg(test)]
mod tests {
    use corlith_db::Dialect;
    use corlith_db::schema::render;

    use super::*;

    #[test]
    fn schema_renders_on_every_dialect() {
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
            assert_eq!(render(SCHEMA, dialect).expect("valid").len(), 4);
        }
    }
}
