//! The mail schema, in the dialect-neutral DSL of `corlith_db::schema`.
//!
//! * `mail_deliveries`: one row per message the transport accepted, keyed by message id,
//!   so a retried job does not send the same message again.
//! * `mail_suppressions`: addresses that must not receive mail (bounces, complaints,
//!   manual), keyed by the lower-cased address.
//! * `mail_rate_counters`: fixed-window send counters per bucket (`global`, or a
//!   recipient's address digest), locked while a send is admitted.

use corlith_db::schema::{Check, Column, Migration, Step, Table, Type};

use crate::PROVIDER;

const fn text(max: u32) -> Type {
    Type::Text { max: Some(max) }
}

/// Message ids are at most 250 characters (see `Email::validate`).
pub(crate) const MESSAGE_ID_MAX: u32 = 255;
/// Lower-casing can lengthen an address up to three times; 768 `utf8mb4` characters are the
/// InnoDB key limit.
pub(crate) const ADDRESS_FOLDED_MAX: u32 = 768;

const DELIVERIES: Table = Table::new("mail_deliveries")
    .columns(&[
        Column::new("message_id", text(MESSAGE_ID_MAX)),
        Column::new("recipients", Type::Int),
        Column::new("sent_at", Type::Timestamp),
    ])
    .primary_key(&["message_id"]);

const SUPPRESSIONS: Table = Table::new("mail_suppressions")
    .columns(&[
        Column::new("address", text(ADDRESS_FOLDED_MAX)),
        Column::new("reason", text(16)),
        Column::new("created_at", Type::Timestamp),
    ])
    .primary_key(&["address"])
    .checks(&[Check::new(
        "mail_suppressions_reason_check",
        "reason IN ('bounce', 'complaint', 'manual')",
    )]);

const RATES: Table = Table::new("mail_rate_counters")
    .columns(&[
        Column::new("bucket", text(80)),
        Column::new("window_start", Type::Timestamp),
        Column::new("sent", Type::BigInt),
    ])
    .primary_key(&["bucket"]);

/// The mail schema. Apply with `Db::migrate` (after `corlith_jobs::SCHEMA`).
pub const SCHEMA: &[Migration] = &[Migration::new(
    PROVIDER,
    "0001_create_mail",
    &[
        Step::CreateTable(DELIVERIES),
        Step::CreateTable(SUPPRESSIONS),
        Step::CreateTable(RATES),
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
            assert_eq!(render(SCHEMA, dialect).expect("valid").len(), 3);
        }
    }
}
