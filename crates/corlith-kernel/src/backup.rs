//! What backups (`corlith-backup`) need of the kernel: the audit record of one, and what
//! migrations leave in a database beside their tables.

use corlith_core::{Error, Result};
use corlith_db::schema::{Sql, Step};
use serde_json::Value;

use crate::AppContext;
use crate::governance::audit::actions;
use crate::governance::{self, Actor};

pub mod schedule;

/// What was done with the whole site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Everything was copied into a backup.
    Create,
    /// A copy without personal data was made.
    Sanitise,
    /// Everything was replaced with what a backup holds.
    Restore,
}

/// Record in the audit log that `actor`, who must be the command-line operator, did `act`, with
/// `detail`: never a name, an address or a key.
pub async fn record(ctx: &AppContext, actor: &Actor, act: Act, detail: Value) -> Result<()> {
    if !actor.is_operator() {
        return Err(Error::access_denied(
            "only the operator backs up a site and restores one",
        ));
    }
    let action = match act {
        Act::Create => actions::BACKUP_CREATE,
        Act::Sanitise => actions::BACKUP_SANITISE,
        Act::Restore => actions::BACKUP_RESTORE,
    };
    governance::record_backup(ctx, actor, action, detail).await
}

/// Takes away what the escape-hatch steps of the migrations make that does not go with a table:
/// run before the migrations are applied anew ([`corlith_db::Db::begin_replacement`]).
pub const UNDO_RAW_STEPS: &[Step] = &[
    Step::Raw {
        postgres: Sql::Skip,
        mysql: Sql::Skip,
        sqlite: Sql::Run("DROP TABLE IF EXISTS search_fts"),
    },
    Step::Raw {
        postgres: Sql::Run("DROP FUNCTION IF EXISTS plugin_ledger_append_only()"),
        mysql: Sql::Skip,
        sqlite: Sql::Skip,
    },
    Step::Raw {
        postgres: Sql::Run("DROP FUNCTION IF EXISTS authority_audit_append_only()"),
        mysql: Sql::Skip,
        sqlite: Sql::Skip,
    },
];
