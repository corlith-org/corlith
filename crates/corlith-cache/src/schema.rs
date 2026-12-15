//! This crate's tables, in the dialect-neutral DSL of `corlith_db::schema`.

use corlith_db::schema::{Column, Index, Migration, Sql, Step, Table, Type};

use crate::PROVIDER;

/// One row per entry. `id` is the SHA-256 of the caller's key, so keys of any length and
/// content fit a bounded, binary-safe primary key. `value` is base64 text (the schema DSL
/// has no binary type); `NULL` marks a negative entry.
const ENTRIES: Table = Table::new("cache_entries")
    .columns(&[
        Column::new("bin", Type::Text { max: Some(64) }),
        Column::new("id", Type::Text { max: Some(64) }),
        Column::new("value", Type::Text { max: None }).nullable(),
        Column::new("tags", Type::Json),
        Column::new("stamp", Type::BigInt),
        Column::new("size", Type::BigInt),
        Column::new("expires_at", Type::Timestamp).nullable(),
        Column::new("created_at", Type::Timestamp),
    ])
    .primary_key(&["bin", "id"]);

/// The version (invalidation sequence number) at which each tag was last invalidated.
const TAGS: Table = Table::new("cache_tags")
    .columns(&[
        Column::new("tag", Type::Text { max: Some(255) }),
        Column::new("version", Type::BigInt),
        Column::new("invalidated_at", Type::Timestamp),
    ])
    .primary_key(&["tag"]);

/// One row (`id = 1`): the invalidation sequence and the floor below which every entry is
/// invalid (raised when old tag rows are compacted away).
const STATE: Table = Table::new("cache_state")
    .columns(&[
        Column::new("id", Type::Int),
        Column::new("seq", Type::BigInt),
        Column::new("floor", Type::BigInt),
    ])
    .primary_key(&["id"]);

/// Per-bin usage, locked by every write to the bin so quotas hold under concurrency.
const BINS: Table = Table::new("cache_bins")
    .columns(&[
        Column::new("bin", Type::Text { max: Some(64) }),
        Column::new("entries", Type::BigInt),
        Column::new("bytes", Type::BigInt),
    ])
    .primary_key(&["bin"]);

const SEED_STATE: &str = "INSERT INTO cache_state (id, seq, floor) VALUES (1, 0, 0)";

/// The cache tables. Apply with `Db::migrate`.
pub const SCHEMA: &[Migration] = &[Migration::new(
    PROVIDER,
    "0001_create",
    &[
        Step::CreateTable(ENTRIES),
        Step::CreateIndex(Index::new(
            "cache_entries_expires",
            "cache_entries",
            &["expires_at"],
        )),
        Step::CreateIndex(Index::new(
            "cache_entries_stamp",
            "cache_entries",
            &["bin", "stamp"],
        )),
        Step::CreateTable(TAGS),
        Step::CreateIndex(Index::new("cache_tags_version", "cache_tags", &["version"])),
        Step::CreateIndex(Index::new(
            "cache_tags_invalidated",
            "cache_tags",
            &["invalidated_at"],
        )),
        Step::CreateTable(STATE),
        Step::Raw {
            postgres: Sql::Run(SEED_STATE),
            mysql: Sql::Run(SEED_STATE),
            sqlite: Sql::Run(SEED_STATE),
        },
        Step::CreateTable(BINS),
    ],
)];

#[cfg(test)]
mod tests {
    use corlith_db::Dialect;
    use corlith_db::schema::render;

    use super::*;

    #[test]
    fn the_schema_is_valid_on_every_dialect() {
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
            let statements = render(SCHEMA, dialect).expect("the schema is valid");
            assert_eq!(statements.len(), 9, "{dialect:?}");
        }
    }
}
