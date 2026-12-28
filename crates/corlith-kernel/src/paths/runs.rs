//! The audit record of a bulk run over addresses (a regeneration, a follow job): one record that
//! counts what the run changed, not one for each address.
//!
//! **The count is written with each change, in its transaction** (eighty-fourth review BZ5): the
//! run keeps one row among the records that wait for the audit log ([`crate::revisions`]), and
//! every change counts itself there. A run that is stopped half-way — its time is up, the process
//! ends — has recorded what it changed until then, and the next attempt counts its own, so the
//! records of all attempts add up to what was changed.
//!
//! This process carries the row into the log once the run ended, or is gone ([`Run`] dropped):
//! one record for the run. Another instance does not know that the run goes on and may carry the
//! row earlier. It reads such a row under its lock ([`waiting`]); the run's next change then finds
//! no row, and begins another with what has not been counted yet.

use std::sync::{Mutex, PoisonError};

use corlith_core::Result;
use corlith_db::Tx;
use corlith_db::sea_query::{Expr, ExprTrait, Query, SelectStatement};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::follow_ups::{self, Wake, record_row};
use super::generated::MAX_AUDITED_EVICTIONS;
use crate::context::AppContext;
use crate::governance::{Actor, AuditAction};

/// What a run has counted in its row.
#[derive(Debug, Clone, Default)]
pub(crate) struct Counted {
    /// Whether the row was written.
    there: bool,
    changed: u64,
    /// Old addresses the redirect cap pushed out, free again (the first of them).
    evicted: Vec<String>,
    evicted_count: u64,
}

/// One attempt of a bulk run.
#[derive(Debug)]
pub(crate) struct Run {
    /// Its row among the waiting records.
    row: Uuid,
    wake: Wake,
    action: AuditAction,
    /// What the run covers, as its record's target.
    target: String,
    state: Mutex<(Map<String, Value>, Counted)>,
}

impl Run {
    /// A run recorded as `action` of `target`; `about` is what its record says besides counts.
    pub(crate) fn new(ctx: &AppContext, action: AuditAction, target: String, about: Value) -> Self {
        let about = match about {
            Value::Object(about) => about,
            _ => Map::new(),
        };
        let (row, wake) = (Uuid::now_v7(), ctx.paths.follow_ups().clone());
        wake.keep(row);
        Self {
            row,
            wake,
            action,
            target,
            state: Mutex::new((about, Counted::default())),
        }
    }

    fn state(&self) -> (Map<String, Value>, Counted) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The run has come so far (`name`: `done`, `refreshed`, `failed`): in its record from its
    /// next change, or its end, on.
    pub(crate) fn reached(&self, name: &str, count: u64) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.0.insert(name.to_owned(), json!(count));
    }

    /// Count in `tx`, the transaction of one change of an address, that change and the old
    /// addresses it pushed out. [`Self::committed`] takes the answer once `tx` is committed.
    pub(crate) async fn count_in(&self, tx: &mut Tx, evicted: &[String]) -> Result<Counted> {
        let (about, before) = self.state();
        let add = |mut counted: Counted| {
            counted.changed += 1;
            counted.evicted_count += evicted.len() as u64;
            let room = MAX_AUDITED_EVICTIONS.saturating_sub(counted.evicted.len());
            counted.evicted.extend(evicted.iter().take(room).cloned());
            counted
        };
        let counted = add(before);
        if self.rewrite(tx, &about, &counted).await? {
            return Ok(counted);
        }
        // No row yet, or it was carried: what it said is in the log.
        let counted = add(Counted {
            there: true,
            ..Counted::default()
        });
        let written = self.written(&about, &counted);
        follow_ups::insert_record(tx, self.row, self.action, Uuid::nil(), written).await?;
        Ok(counted)
    }

    pub(crate) fn committed(&self, counted: Counted) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).1 = counted;
    }

    /// The run ended, well or not: its row says how far it came, and is carried into the log
    /// before this answers (or, when the gate is not to be had, by the next try).
    pub(crate) async fn ended(&self, ctx: &AppContext) -> Result<()> {
        let (about, counted) = self.state();
        if !counted.there {
            return Ok(());
        }
        let mut tx = ctx.paths.store().db().begin_write().await?;
        // Carried already: what it counted is in the log.
        self.rewrite(&mut tx, &about, &counted).await?;
        tx.commit().await?;
        self.wake.let_go(self.row);
        if let Err(error) = follow_ups::carry_out_detached(ctx.downgrade(), || false).await {
            tracing::warn!(%error, "the record of a run over addresses is not in the audit log yet");
        }
        Ok(())
    }

    fn written(&self, about: &Map<String, Value>, counted: &Counted) -> Value {
        let mut summary = about.clone();
        summary.insert("changed".to_owned(), json!(counted.changed));
        summary.insert("evicted".to_owned(), json!(counted.evicted));
        summary.insert("evicted_count".to_owned(), json!(counted.evicted_count));
        json!({ "summary": summary, "by": Actor::system().recorded(), "target": self.target })
    }

    /// Write `counted` into its row; whether that is still there.
    async fn rewrite(
        &self,
        tx: &mut Tx,
        about: &Map<String, Value>,
        counted: &Counted,
    ) -> Result<bool> {
        if !counted.there {
            return Ok(false);
        }
        let update = Query::update()
            .table(crate::revisions::RECORDS_TABLE)
            .value("summary", self.written(about, counted))
            .and_where(Expr::col("id").eq(self.row))
            .to_owned();
        Ok(tx.execute(&update).await? > 0)
    }
}

/// Stopped or ended: what the run has counted is carried now.
impl Drop for Run {
    fn drop(&mut self) {
        self.wake.let_go(self.row);
        if self.state().1.there {
            self.wake.wake();
        }
    }
}

/// Row `id` of a run, read to be carried: locked until the carry commits, so that a change counted
/// meanwhile is either in what is read or finds the row gone.
pub(super) fn waiting(id: Uuid) -> SelectStatement {
    record_row(id).lock_exclusive().to_owned()
}
