//! The tables of [`crate::plugin_visitors`], owned by [`crate::plugin_services`].

use corlith_db::schema::{Column, Index, Migration, Step, Table, Type};

use crate::plugin_services::PLUGIN_SERVICES_MODULE;

pub(super) const UPLOADS: &str = "plugin_uploads";
pub(super) const SUBMISSIONS: &str = "plugin_submissions";
pub(super) const SPENT: &str = "plugin_spent";
pub(super) const GRANTS: &str = "plugin_file_grants";
pub(super) const LINKS: &str = "plugin_short_links";
pub(super) const RULES: &str = "plugin_site_rules";

const fn text(max: u32) -> Type {
    Type::Text { max: Some(max) }
}

const PLUGIN: Column = Column::new("plugin", text(64));
/// A keyed digest of an address ([`super::Keys::digest`]).
const CLIENT: Column = Column::new("client", text(32));

/// Files visitors sent. The row is there before the bytes and goes after them, so no stored
/// object is ever without one.
const UPLOADS_TABLE: Table = Table::new(UPLOADS)
    .columns(&[
        Column::new("id", Type::Uuid),
        PLUGIN,
        CLIENT,
        Column::new("name", Type::Text { max: None }),
        Column::new("media_type", text(100)),
        Column::new("backend", text(64)),
        Column::new("bytes", Type::BigInt),
        // Whether its bytes are there to be read: false before they are and once they go.
        Column::new("stored", Type::Bool),
        Column::new("kept", Type::Bool),
        Column::new("sent_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

/// Forms sent to a package, for a day.
const SUBMISSIONS_TABLE: Table = Table::new(SUBMISSIONS)
    .columns(&[
        Column::new("id", Type::Uuid),
        PLUGIN,
        CLIENT,
        Column::new("sent_at", Type::Timestamp),
    ])
    .primary_key(&["id"]);

/// What works once: challenges answered, guests who signed in.
const SPENT_TABLE: Table = Table::new(SPENT)
    .columns(&[
        Column::new("digest", text(64)),
        // Of the request that spent it.
        Column::new("claim", Type::Uuid),
        Column::new("until", Type::Timestamp),
    ])
    .primary_key(&["digest"]);

const GRANTS_TABLE: Table = Table::new(GRANTS)
    .columns(&[
        Column::new("id", Type::Uuid),
        PLUGIN,
        Column::new("file_id", Type::Uuid),
        // `account:<id>` or `guest:<id>`.
        Column::new("holder", text(160)),
        Column::new("downloads", Type::BigInt),
        Column::new("until", Type::Timestamp),
    ])
    .primary_key(&["id"]);

pub(crate) const MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0005_visitors",
    &[
        Step::CreateTable(UPLOADS_TABLE),
        Step::CreateIndex(Index::new(
            "plugin_uploads_client_idx",
            UPLOADS,
            &["plugin", "client", "sent_at"],
        )),
        Step::CreateIndex(Index::new("plugin_uploads_sent_idx", UPLOADS, &["sent_at"])),
        Step::CreateTable(SUBMISSIONS_TABLE),
        Step::CreateIndex(Index::new(
            "plugin_submissions_client_idx",
            SUBMISSIONS,
            &["plugin", "client", "sent_at"],
        )),
        Step::CreateIndex(Index::new(
            "plugin_submissions_sent_idx",
            SUBMISSIONS,
            &["sent_at"],
        )),
        Step::CreateTable(SPENT_TABLE),
        Step::CreateIndex(Index::new("plugin_spent_until_idx", SPENT, &["until"])),
        Step::CreateTable(GRANTS_TABLE),
        Step::CreateIndex(Index::new(
            "plugin_file_grants_holder_idx",
            GRANTS,
            &["holder"],
        )),
        Step::CreateIndex(Index::new(
            "plugin_file_grants_until_idx",
            GRANTS,
            &["until"],
        )),
    ],
);

/// Whose it is, `account:<id>` or `guest:<id>`, where that was known: what finds it when somebody
/// asks for their data.
pub(crate) const HOLDER: Column = Column::new("holder", text(160)).nullable();

pub(crate) const HOLDERS_MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0008_holders",
    &[
        Step::AddColumn {
            table: UPLOADS,
            column: HOLDER,
        },
        Step::CreateIndex(Index::new(
            "plugin_uploads_holder_idx",
            UPLOADS,
            &["holder"],
        )),
        Step::AddColumn {
            table: SUBMISSIONS,
            column: HOLDER,
        },
        Step::CreateIndex(Index::new(
            "plugin_submissions_holder_idx",
            SUBMISSIONS,
            &["holder"],
        )),
        // Of a file that was an upload: also one whose sender nobody knew (`visitor`).
        Step::AddColumn {
            table: crate::plugin_media::PLUGIN_MEDIA,
            column: HOLDER,
        },
        Step::CreateIndex(Index::new(
            "plugin_media_holder_idx",
            crate::plugin_media::PLUGIN_MEDIA,
            &["holder"],
        )),
    ],
);

const LINKS_TABLE: Table = Table::new(LINKS)
    .columns(&[
        // Of the path, which is longer than a key may be.
        Column::new("digest", text(64)),
        PLUGIN,
        Column::new("path", Type::Text { max: None }),
        Column::new("target", Type::Text { max: None }),
        Column::new("status", Type::BigInt),
        Column::new("sponsored", Type::Bool),
        Column::new("set_at", Type::Timestamp),
    ])
    .primary_key(&["digest"]);

pub(crate) const LINKS_MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0017_short_links",
    &[
        Step::CreateTable(LINKS_TABLE),
        Step::CreateIndex(Index::new(
            "plugin_short_links_plugin_idx",
            LINKS,
            &["plugin"],
        )),
    ],
);

/// What each package set for the whole site, one document per kind: its gate rules.
const RULES_TABLE: Table = Table::new(RULES)
    .columns(&[
        PLUGIN,
        Column::new("kind", text(32)),
        // JSON as text.
        Column::new("value", Type::Text { max: None }),
        Column::new("set_at", Type::Timestamp),
    ])
    .primary_key(&["plugin", "kind"]);

pub const RULES_MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0018_site_rules",
    &[Step::CreateTable(RULES_TABLE)],
);
