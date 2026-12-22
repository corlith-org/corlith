//! This crate's tables, in the dialect-neutral DSL of `corlith_db::schema`.

use corlith_db::schema::{
    Check, Column, ForeignKey, Index, Migration, OnDelete, Step, Table, Type,
};

use crate::PROVIDER;

const NAME: Type = Type::Text { max: Some(64) };
const KEY: Type = Type::Text { max: Some(512) };
const MIME: Type = Type::Text { max: Some(127) };

/// One row per stored file.
const FILES: Table = Table::new("files")
    .columns(&[
        Column::new("id", Type::Uuid),
        // The storage backend holding the bytes, and the key inside it.
        Column::new("backend", NAME),
        Column::new("storage_key", KEY),
        Column::new("size", Type::BigInt),
        // SHA-256 of the stored bytes, hex.
        Column::new("sha256", Type::Text { max: Some(64) }),
        // The sniffed type: the only type ever served.
        Column::new("mime", MIME),
        // The sanitized display name (never a path).
        Column::new("filename", Type::Text { max: Some(255) }),
        Column::new("owner_id", Type::Uuid).nullable(),
        Column::new("visibility", Type::Text { max: Some(16) }),
        Column::new("status", Type::Text { max: Some(16) }),
        Column::new("width", Type::Int).nullable(),
        Column::new("height", Type::Int).nullable(),
        Column::new("created_at", Type::Timestamp),
        Column::new("updated_at", Type::Timestamp),
    ])
    .primary_key(&["id"])
    .checks(&[
        Check::new("files_status_check", "status IN ('temporary', 'permanent')"),
        Check::new(
            "files_visibility_check",
            "visibility IN ('public', 'private')",
        ),
        Check::new("files_size_check", "size >= 0"),
    ]);

/// Which entity field references which file: the usage that keeps files permanent.
const REFERENCES: Table = Table::new("file_references")
    .columns(&[
        Column::new("file_id", Type::Uuid),
        Column::new("entity_id", Type::Uuid),
        Column::new("entity_type", NAME),
        Column::new("field_name", NAME),
    ])
    .primary_key(&["file_id", "entity_id", "field_name"])
    .foreign_keys(&[ForeignKey::new(
        "file_references_file_id_fkey",
        &["file_id"],
        "files",
        &["id"],
    )
    .on_delete(OnDelete::Cascade)]);

/// Generated image derivatives, so they are removed with their file.
const DERIVATIVES: Table = Table::new("file_derivatives")
    .columns(&[
        Column::new("file_id", Type::Uuid),
        Column::new("rendition", NAME),
        Column::new("digest", Type::Text { max: Some(16) }),
        Column::new("backend", NAME),
        Column::new("storage_key", KEY),
        Column::new("mime", MIME),
        Column::new("size", Type::BigInt),
        Column::new("created_at", Type::Timestamp),
    ])
    .primary_key(&["file_id", "rendition", "digest"])
    .foreign_keys(&[ForeignKey::new(
        "file_derivatives_file_id_fkey",
        &["file_id"],
        "files",
        &["id"],
    )
    .on_delete(OnDelete::Cascade)]);

/// Usage per quota scope (`site`, `user:<id>`), locked by every write that changes it.
const QUOTA: Table = Table::new("file_quota")
    .columns(&[
        Column::new("scope", NAME),
        Column::new("files", Type::BigInt),
        Column::new("bytes", Type::BigInt),
    ])
    .primary_key(&["scope"]);

/// Stored objects to remove (thirty-third review Z2): written in the transaction that deletes
/// a file's row — one per object, its original and every rendition, on whichever backend holds
/// it — and before any object is written (a hold: `holder` and `held_until`, from `0003_holds`;
/// earlier versions wrote a rendition's as `render`, held back until `next_attempt_at`).
/// A removal job deletes each object and marks it `removed_at` only once the store confirms it
/// is gone; a file's records go once every one of them is marked (after an erasure's
/// completion is audited). No foreign key: the file's row is gone first.
const REMOVALS: Table = Table::new("file_removals")
    .columns(&[
        Column::new("backend", NAME),
        Column::new("storage_key", KEY),
        Column::new("file_id", Type::Uuid),
        // `purge`, `delete`, `collect` or `render`.
        Column::new("cause", Type::Text { max: Some(16) }),
        Column::new("attempts", Type::Int),
        Column::new("requested_at", Type::Timestamp),
        Column::new("next_attempt_at", Type::Timestamp),
        Column::new("removed_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["backend", "storage_key"])
    .checks(&[Check::new(
        "file_removals_cause_check",
        "cause IN ('purge', 'delete', 'collect', 'render')",
    )]);

/// Thirty-ninth review AF8: the look at a stored object after a deletion of it was stopped while
/// it ran — when it is next due (`look_at`) and until when it is repeated (`look_until`) — and,
/// once an original a file's row names was found missing, since when (`lost_at`): kept until the
/// file goes, for the check command, the health endpoint and the dashboard. In the database, so
/// a restart neither drops the look nor forgets what it found. No foreign key: the file's row
/// may go first.
const LOOKS: Table = Table::new("file_removal_looks")
    .columns(&[
        Column::new("backend", NAME),
        Column::new("storage_key", KEY),
        Column::new("file_id", Type::Uuid),
        Column::new("look_at", Type::Timestamp),
        Column::new("look_until", Type::Timestamp),
        Column::new("lost_at", Type::Timestamp).nullable(),
    ])
    .primary_key(&["backend", "storage_key"]);

/// The media tables. Apply with `Db::migrate`.
pub const SCHEMA: &[Migration] = &[
    Migration::new(
        PROVIDER,
        "0001_create",
        &[
            Step::CreateTable(FILES),
            Step::CreateIndex(Index::new("files_sha256", "files", &["sha256", "owner_id"])),
            Step::CreateIndex(Index::new(
                "files_status",
                "files",
                &["status", "updated_at"],
            )),
            Step::CreateIndex(Index::new("files_owner", "files", &["owner_id"])),
            Step::CreateTable(REFERENCES),
            Step::CreateIndex(Index::new(
                "file_references_entity",
                "file_references",
                &["entity_id"],
            )),
            Step::CreateTable(DERIVATIVES),
            Step::CreateTable(QUOTA),
        ],
    ),
    Migration::new(
        PROVIDER,
        "0002_removals",
        &[
            Step::CreateTable(REMOVALS),
            Step::CreateIndex(Index::new(
                "file_removals_due",
                "file_removals",
                &["next_attempt_at"],
            )),
            Step::CreateIndex(Index::new(
                "file_removals_file",
                "file_removals",
                &["file_id"],
            )),
        ],
    ),
    // Thirty-fourth review AA1, AA2, AA7: the one hold on a stored object being written or
    // removed — the holder's token and the end of its lease. A deletion's record never
    // replaces them; a removal waits for them.
    Migration::new(
        PROVIDER,
        "0003_holds",
        &[
            Step::AddColumn {
                table: "file_removals",
                column: Column::new("holder", Type::Uuid).nullable(),
            },
            Step::AddColumn {
                table: "file_removals",
                column: Column::new("held_until", Type::Timestamp).nullable(),
            },
        ],
    ),
    // Thirty-fifth review AB1–AB3, AB5 (the state machine in ARCHITECTURE "Holds"): a removal's
    // own claim, apart from a writer's hold (`claimed_by`, `claimed_until`); the last pass over
    // a removed object (`verified_at`); an upload's row while its bytes are in flight
    // (`storing_since`, null once stored, and for every row stored before); and who introduced a
    // name recorded undecided (`introduced_by`: null for a name the pass that records what older
    // versions stored first recorded, the nil id when no account introduced it).
    Migration::new(
        PROVIDER,
        "0004_claims",
        &[
            Step::AddColumn {
                table: "file_removals",
                column: Column::new("claimed_by", Type::Uuid).nullable(),
            },
            Step::AddColumn {
                table: "file_removals",
                column: Column::new("claimed_until", Type::Timestamp).nullable(),
            },
            Step::AddColumn {
                table: "file_removals",
                column: Column::new("verified_at", Type::Timestamp).nullable(),
            },
            Step::AddColumn {
                table: "files",
                column: Column::new("storing_since", Type::Timestamp).nullable(),
            },
            Step::AddColumn {
                table: "file_references",
                column: Column::new("introduced_by", Type::Uuid).nullable(),
            },
        ],
    ),
    Migration::new(
        PROVIDER,
        "0005_looks",
        &[
            Step::CreateTable(LOOKS),
            Step::CreateIndex(Index::new(
                "file_removal_looks_due",
                "file_removal_looks",
                &["look_at"],
            )),
        ],
    ),
];

#[cfg(test)]
mod tests {
    use corlith_db::Dialect;
    use corlith_db::schema::render;

    use super::*;

    #[test]
    fn the_schema_is_valid_on_every_dialect() {
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
            let statements = render(SCHEMA, dialect).expect("the schema is valid");
            assert_eq!(statements.len(), 20, "{dialect:?}");
        }
    }
}
