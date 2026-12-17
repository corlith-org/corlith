//! The paths schema, in the dialect-neutral DSL of `corlith_db::schema`.
//!
//! * `path_aliases`: one canonical alias per item and language slot (`language`, `und`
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
//!   other claim is stored at a path a claim covers (fifteenth review F7); `below` marks a
//!   claim of every path under it too (a language's URL prefix: twentieth review L5).
//! * `sources` (aliases and redirects): the items whose titles a generated address names
//!   besides its own item's (a term's parents, top first, comma-separated ids), so an address
//!   naming one that is no longer public answers like an unknown path (twentieth review L1).
//!   A redirect left by an alias keeps the alias's sources. Addresses of terms stored before
//!   sources existed were generated from patterns that may have named parents: migration
//!   `0005_unknown_sources` marks them [`UNKNOWN_SOURCES`], read as an item nobody may name,
//!   so they answer like an unknown path until regenerated (twenty-second review N5).
//! * `path_follow_ups`: what is to follow a write, recorded in that write's own transaction
//!   and carried out after it (twenty-fourth review Q1, Q2): `follow` after a change through
//!   the authority gate that may change what visitors see (the term sets naming their parents
//!   are queued again), `evict` after an address write that pushed old addresses out of an
//!   item's history (the audit record listing them). A plain insert with a fresh key: nothing
//!   else can make it wait or refuse it, so it never holds back the write it follows.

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
pub const FOLLOW_UPS: &str = "path_follow_ups";

/// The language slot of everything until translations exist.
pub const NO_LANGUAGE: &str = "und";

/// The unique constraints a duplicate is reported by.
pub const ALIAS_PATH_KEY: &str = "path_aliases_path_key";
pub const ALIAS_ITEM_KEY: &str = "path_aliases_item_key";
pub const REDIRECT_SOURCE_KEY: &str = "path_redirects_source_key";

const ALIAS_TABLE: Table = Table::new(ALIASES)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("language", text(12)),
        Column::new("path", text(255)),
        Column::new("entity_type", text(64)),
        Column::new("entity_id", Type::Uuid),
        Column::new("manual", Type::Bool).default(ColumnDefault::Bool(false)),
        Column::new("created_at", Type::Timestamp),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["id"])
    .uniques(&[
        Unique::new(ALIAS_PATH_KEY, &["language", "path"]),
        Unique::new(ALIAS_ITEM_KEY, &["entity_type", "entity_id", "language"]),
    ]);

const REDIRECT_TABLE: Table = Table::new(REDIRECTS)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("language", text(12)),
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
    .uniques(&[Unique::new(REDIRECT_SOURCE_KEY, &["language", "source"])])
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

const FOLLOW_UP_TABLE: Table = Table::new(FOLLOW_UPS)
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("kind", text(16)),
        Column::new("summary", Type::Json),
        Column::new("created_at", Type::Timestamp),
    ])
    .primary_key(&["id"])
    .checks(&[Check::new(
        "path_follow_ups_kind_check",
        "kind IN ('follow', 'evict')",
    )]);

/// The lock row exists from the start, so locking is a plain row update everywhere.
const SEED_WRITE_LOCK: &str = "INSERT INTO path_write_lock (id, writes) VALUES (1, 0)";

/// Longest `sources` value: at most [`MAX_SOURCES`] ids and their separators.
const SOURCES_CHARS: u32 = 37 * 10;
/// Most items one address may name besides its own (`terms::MAX_DEPTH` parents fit; the
/// kernel asserts it at compile time). More is refused, never cut short.
pub const MAX_SOURCES: usize = 10;

/// The `sources` of an address stored before sources existed, whose sources are unknown.
pub const UNKNOWN_SOURCES: &str = "unknown";

/// The `sources` of an address whose sources were unknown and that a regeneration could not
/// make again (its version held back): read as unknown too, but not queued again at every
/// start (twenty-third review P8).
pub const HELD_SOURCES: &str = "held";

/// Terms are the routed type whose addresses name other items (their parents, `{parents}`):
/// their generated aliases and automatic redirects stored before `sources` existed are
/// unknown. Manual aliases, manually managed redirects and other types' addresses named
/// nobody, as `''` says.
const UNKNOWN_ALIASES: &str = "UPDATE path_aliases SET sources = 'unknown' \
     WHERE entity_type = 'term' AND NOT manual AND sources = ''";
const UNKNOWN_REDIRECTS: &str = "UPDATE path_redirects SET sources = 'unknown' \
     WHERE entity_type = 'term' AND automatic AND sources = ''";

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
    Migration::new(
        PROVIDER,
        "0004_address_sources",
        &[
            Step::AddColumn {
                table: ALIASES,
                column: Column::new("sources", text(SOURCES_CHARS))
                    .default(ColumnDefault::Text("")),
            },
            Step::AddColumn {
                table: REDIRECTS,
                column: Column::new("sources", text(SOURCES_CHARS))
                    .default(ColumnDefault::Text("")),
            },
            Step::AddColumn {
                table: CLAIMS,
                column: Column::new("below", Type::Bool).default(ColumnDefault::Bool(false)),
            },
        ],
    ),
    Migration::new(
        PROVIDER,
        "0005_unknown_sources",
        &[
            Step::Raw {
                postgres: Sql::Run(UNKNOWN_ALIASES),
                mysql: Sql::Run(UNKNOWN_ALIASES),
                sqlite: Sql::Run(UNKNOWN_ALIASES),
            },
            Step::Raw {
                postgres: Sql::Run(UNKNOWN_REDIRECTS),
                mysql: Sql::Run(UNKNOWN_REDIRECTS),
                sqlite: Sql::Run(UNKNOWN_REDIRECTS),
            },
        ],
    ),
    Migration::new(
        PROVIDER,
        "0006_follow_ups",
        &[Step::CreateTable(FOLLOW_UP_TABLE)],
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
            // path claims, three for the address sources and claims below a path, two marking
            // the sources of older terms' addresses unknown, one for the follow-ups.
            assert_eq!(render(SCHEMA, dialect).expect("valid").len(), 13);
        }
    }

    #[test]
    fn the_migration_marks_what_the_store_reads_as_unknown() {
        for statement in [UNKNOWN_ALIASES, UNKNOWN_REDIRECTS] {
            assert!(statement.contains(&format!("'{UNKNOWN_SOURCES}'")));
        }
    }
}
