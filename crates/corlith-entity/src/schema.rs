//! This crate's schema, in the dialect-neutral DSL of `corlith_db::schema`.
//!
//! [`SCHEMA`] is what `Db::migrate` applies on every backend.

use corlith_db::schema::{
    Column, ColumnDefault, ForeignKey, Index, Migration, OnDelete, Sql, Step, Table, Type,
};

use crate::PROVIDER;

/// Longest identifier (entity type, subtype, field, namespace).
const NAME: Type = Type::Text { max: Some(64) };

const CONFIG: Table = Table::new("config")
    .columns(&[
        // Dotted identifiers: `subtype.<type>.<subtype>` is at most 136 characters.
        Column::new("name", Type::Text { max: Some(255) }),
        Column::new("data", Type::Json),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["name"]);

const KV: Table = Table::new("kv")
    .columns(&[
        Column::new("namespace", NAME),
        Column::new("key", Type::Text { max: Some(512) }),
        Column::new("value", Type::Json),
        // Bytes the entry counts against its namespace quota (key plus JSON value).
        Column::new("size", Type::BigInt),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["namespace", "key"]);

/// Per-namespace usage, locked by every write so quotas hold under concurrency.
const KV_NAMESPACES: Table = Table::new("kv_namespaces")
    .columns(&[
        Column::new("namespace", NAME),
        Column::new("keys", Type::BigInt),
        Column::new("bytes", Type::BigInt),
    ])
    .primary_key(&["namespace"]);

const ENTITIES: Table = Table::new("entities")
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("entity_type", NAME),
        Column::new("subtype", NAME),
        Column::new("title", Type::Text { max: Some(255) }),
        // `title` folded in Rust (lower case can grow a character into three).
        Column::new("title_folded", Type::Text { max: Some(1024) }),
        Column::new("status", Type::Bool).default(ColumnDefault::Bool(false)),
        // Users live in corlith-auth; no foreign key so this crate stays independent of it.
        Column::new("owner_id", Type::Uuid).nullable(),
        Column::new("language", Type::Text { max: Some(12) }).default(ColumnDefault::Text("und")),
        Column::new("fields", Type::Json).default(ColumnDefault::Json("{}")),
        // `fields` with every string value folded in Rust, for case-insensitive search.
        Column::new("fields_search", Type::Json).default(ColumnDefault::Json("{}")),
        Column::new("revision_id", Type::Uuid),
        Column::new("created_at", Type::Timestamp),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

const REVISIONS: Table = Table::new("entity_revisions")
    .columns(&[
        Column::new("id", Type::Uuid),
        Column::new("entity_id", Type::Uuid),
        Column::new("title", Type::Text { max: Some(255) }),
        Column::new("status", Type::Bool),
        Column::new("fields", Type::Json),
        Column::new("author_id", Type::Uuid).nullable(),
        Column::new("log", Type::Text { max: None }).default(ColumnDefault::Text("")),
        Column::new("created_at", Type::Timestamp),
    ])
    .primary_key(&["id"])
    .foreign_keys(&[ForeignKey::new(
        "entity_revisions_entity_id_fkey",
        &["entity_id"],
        "entities",
        &["id"],
    )
    .on_delete(OnDelete::Cascade)]);

/// Reverse index of entity reference field values: one row per referencing value, so "who
/// references this entity?" is an index lookup. Maintained by the entity service in the
/// same transaction as the entity row; rows go with their source entity.
const REFERENCES: Table = Table::new("entity_references")
    .columns(&[
        Column::new("source_id", Type::Uuid),
        Column::new("field_name", NAME),
        Column::new("delta", Type::Int),
        Column::new("target_id", Type::Uuid),
    ])
    .primary_key(&["source_id", "field_name", "delta"])
    .foreign_keys(&[ForeignKey::new(
        "entity_references_source_id_fkey",
        &["source_id"],
        "entities",
        &["id"],
    )
    .on_delete(OnDelete::Cascade)]);

/// The reference index of pending versions (`0004_pending_references`): the same rows as
/// [`REFERENCES`] for what an item's pending version references, so reference integrity and
/// file usage count them (sixteenth review G3, G15). Replaced with each pending save, emptied
/// by the promotion, gone with the item.
const PENDING_REFERENCES: Table = Table::new("entity_pending_references")
    .columns(&[
        Column::new("source_id", Type::Uuid),
        Column::new("field_name", NAME),
        Column::new("delta", Type::Int),
        Column::new("target_id", Type::Uuid),
    ])
    .primary_key(&["source_id", "field_name", "delta"])
    .foreign_keys(&[ForeignKey::new(
        "entity_pending_references_source_id_fkey",
        &["source_id"],
        "entities",
        &["id"],
    )
    .on_delete(OnDelete::Cascade)]);

/// The unique index of a translation's slot: one per original and language (a duplicate is
/// reported as a conflict naming it, on every backend).
pub const TRANSLATION_SLOT: &str = "entities_translation";

/// Schema for config, key/value, entities, revisions and the reference index; then the
/// translation link (`0002_translations`): a translation of an item is a row of its own whose
/// `translation_of` names the original (`NULL` for originals), at most one per language.
pub const SCHEMA: &[Migration] = &[
    Migration::new(
        PROVIDER,
        "0001_create",
        &[
            Step::CreateTable(CONFIG),
            Step::CreateTable(KV),
            Step::CreateTable(KV_NAMESPACES),
            Step::CreateTable(ENTITIES),
            Step::CreateIndex(Index::new(
                "entities_type_subtype",
                "entities",
                &["entity_type", "subtype"],
            )),
            Step::CreateIndex(Index::new(
                "entities_type_status",
                "entities",
                &["entity_type", "status"],
            )),
            Step::CreateIndex(Index::new("entities_owner", "entities", &["owner_id"])),
            Step::CreateIndex(Index::new(
                "entities_created",
                "entities",
                &["entity_type", "created_at"],
            )),
            Step::CreateIndex(Index::new(
                "entities_updated",
                "entities",
                &["entity_type", "updated_at"],
            )),
            // Field conditions are indexed on Postgres only (see the multi-database design,
            // "Gaps we could not close").
            Step::Raw {
                postgres: Sql::Run("CREATE INDEX entities_fields ON entities USING GIN (fields)"),
                mysql: Sql::Skip,
                sqlite: Sql::Skip,
            },
            Step::CreateTable(REVISIONS),
            Step::CreateIndex(Index::new(
                "entity_revisions_entity",
                "entity_revisions",
                &["entity_id", "created_at"],
            )),
            Step::CreateTable(REFERENCES),
            Step::CreateIndex(Index::new(
                "entity_references_target",
                "entity_references",
                &["target_id"],
            )),
        ],
    ),
    Migration::new(
        PROVIDER,
        "0002_translations",
        &[
            Step::AddColumn {
                table: "entities",
                column: Column::new("translation_of", Type::Uuid).nullable(),
            },
            // One translation per original and language (originals hold `NULL`, which no
            // backend counts as equal to another `NULL` in a unique index).
            Step::CreateIndex(
                Index::new(
                    TRANSLATION_SLOT,
                    "entities",
                    &["translation_of", "language"],
                )
                .unique(),
            ),
        ],
    ),
    // Review stages (`0003_stages`): every row and revision may carry a stage label (opaque to
    // this crate; the kernel's `stages` module gives it meaning), a revision names the revision
    // it was made from (`parent_id`), and an item may hold one **pending** revision — newer
    // than the row, not shown by it — whose id and stage the row records. The row stays what
    // is current; the pending revision is the latest.
    Migration::new(
        PROVIDER,
        "0003_stages",
        &[
            Step::AddColumn {
                table: "entities",
                column: Column::new("stage", STAGE).nullable(),
            },
            Step::AddColumn {
                table: "entities",
                column: Column::new("pending_revision_id", Type::Uuid).nullable(),
            },
            Step::AddColumn {
                table: "entities",
                column: Column::new("pending_stage", STAGE).nullable(),
            },
            Step::AddColumn {
                table: "entity_revisions",
                column: Column::new("stage", STAGE).nullable(),
            },
            Step::AddColumn {
                table: "entity_revisions",
                column: Column::new("parent_id", Type::Uuid).nullable(),
            },
            Step::CreateIndex(Index::new(
                "entities_type_stage",
                "entities",
                &["entity_type", "stage"],
            )),
            Step::CreateIndex(Index::new(
                "entities_type_pending_stage",
                "entities",
                &["entity_type", "pending_stage"],
            )),
        ],
    ),
    Migration::new(
        PROVIDER,
        "0004_pending_references",
        &[
            Step::CreateTable(PENDING_REFERENCES),
            Step::CreateIndex(Index::new(
                "entity_pending_references_target",
                "entity_pending_references",
                &["target_id"],
            )),
        ],
    ),
    // The record of a save (`0005_revision_record`; forty-first review, content tools): who
    // made each revision beyond its account — the actor's kind, its API token's id, the front,
    // the source and the tool —, when on the database's clock, and the item's hash chain
    // (`crate::chain`). Nullable: revisions written before it carry none, and are legal only
    // before an item's first hashed revision.
    Migration::new(
        PROVIDER,
        "0005_revision_record",
        &[
            Step::AddColumn {
                table: "entity_revisions",
                column: Column::new("actor_kind", Type::Text { max: Some(16) }).nullable(),
            },
            Step::AddColumn {
                table: "entity_revisions",
                column: Column::new("actor_token", Type::Uuid).nullable(),
            },
            Step::AddColumn {
                table: "entity_revisions",
                column: Column::new("actor_front", Type::Text { max: Some(16) }).nullable(),
            },
            Step::AddColumn {
                table: "entity_revisions",
                column: Column::new("actor_source", Type::Text { max: Some(32) }).nullable(),
            },
            Step::AddColumn {
                table: "entity_revisions",
                column: Column::new("actor_tool", Type::Text { max: Some(64) }).nullable(),
            },
            Step::AddColumn {
                table: "entity_revisions",
                column: Column::new("recorded_at", Type::Timestamp).nullable(),
            },
            Step::AddColumn {
                table: "entity_revisions",
                column: Column::new("hash", Type::Text { max: Some(64) }).nullable(),
            },
            Step::AddColumn {
                table: "entity_revisions",
                column: Column::new("previous_hash", Type::Text { max: Some(64) }).nullable(),
            },
        ],
    ),
    // Each revision's place in its item's chain (`0006_revision_place`; forty-second review AI4):
    // assigned under the item's row lock and covered by the revision's hash, so the order of an
    // item's history is the chain's and not an instance's clock. Nullable: revisions written
    // before it have none.
    Migration::new(
        PROVIDER,
        "0006_revision_place",
        &[Step::AddColumn {
            table: "entity_revisions",
            column: Column::new("seq", Type::BigInt).nullable(),
        }],
    ),
    // One revision per place in an item's chain (`0007_revision_place_unique`; forty-third
    // review AJ15): a future path that skipped the item's row lock fails instead of forking the
    // chain. Revisions written before places existed hold `NULL`, which no backend counts as
    // equal to another `NULL`.
    Migration::new(
        PROVIDER,
        "0007_revision_place_unique",
        &[Step::CreateIndex(
            Index::new(
                "entity_revisions_place",
                "entity_revisions",
                &["entity_id", "seq"],
            )
            .unique(),
        )],
    ),
    // The revisions in the order the database recorded them (`0008_revision_time`; fifty-ninth
    // review AZ8): the kernel reads again what was saved since its last look
    // (`corlith_kernel::file_uses`), whatever the clock of the instance that gave a revision its id.
    Migration::new(
        PROVIDER,
        "0008_revision_time",
        &[Step::CreateIndex(Index::new(
            "entity_revisions_recorded",
            "entity_revisions",
            &["recorded_at", "id"],
        ))],
    ),
    // The agent that made a revision (ARCHITECTURE "Agents as principals"): null for every other
    // maker, and for every revision before it.
    Migration::new(
        PROVIDER,
        "0009_revision_agent",
        &[Step::AddColumn {
            table: "entity_revisions",
            column: Column::new("actor_agent", Type::Uuid).nullable(),
        }],
    ),
    // The approval request a revision's change was asked for in: null for every other, and for
    // every revision before it.
    Migration::new(
        PROVIDER,
        "0010_revision_approval",
        &[Step::AddColumn {
            table: "entity_revisions",
            column: Column::new("actor_approval", Type::Uuid).nullable(),
        }],
    ),
];

/// A stage label: an identifier.
const STAGE: Type = Type::Text { max: Some(64) };

#[cfg(test)]
mod tests {
    use corlith_db::Dialect;
    use corlith_db::schema::render;

    use super::*;

    #[test]
    fn the_schema_is_valid_on_every_dialect() {
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
            let statements = render(SCHEMA, dialect).expect("the schema is valid");
            // The GIN index exists on Postgres only.
            let expected = if dialect == Dialect::Postgres { 38 } else { 37 };
            assert_eq!(statements.len(), expected, "{dialect:?}");
        }
    }
}
