//! `log.undo` (ARCHITECTURE "The approval inbox and undo"): a recorded change taken back, through
//! the gate's own function for the change. It declares authority, whatever the record: it always
//! takes the step-up and is never an API token's.

use async_trait::async_trait;
use corlith_core::{Error, Result};
use corlith_tools::{CliShape, Definition, Effect, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::{Invoker, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::governance::actions;
use crate::governance::undo::Undo;

/// Who reads the audit log.
const AUDIT_VIEW: &str = "audit.view";

/// The tool of this file, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry.with_preview(LogUndo)
}

const LOG_UNDO_TOOL: Definition = Definition {
    name: "log.undo",
    summary: "Undo a recorded change from its audit record: put back what the record says was there, if nothing changed it since, with the permission the change itself needs. A dry run shows what would change, or what is in the way.",
    permissions: &[AUDIT_VIEW],
    authority: true,
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::AUDIT_UNDO.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["id"],
        ..CliShape::words(&["log", "undo"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RecordId {
    /// The audit record's id, as `log.list --log audit` gives it.
    id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Undone {
    /// The record that is undone.
    record: String,
    action: String,
    target: String,
    /// What was there.
    before: Value,
    /// What is there after it.
    after: Value,
    /// The languages whose translations come back with it, by code.
    translations: Vec<String>,
    /// What does not come back with it, and why.
    left: Vec<String>,
    /// Nothing was changed: this is what would be.
    dry_run: bool,
}

fn undone(found: &Undo, dry_run: bool) -> Undone {
    Undone {
        record: found.record.id.to_string(),
        action: found.record.action.clone(),
        target: found.record.target.clone(),
        before: found.now.clone(),
        after: found.then.clone(),
        translations: found.translations.clone(),
        left: found.left.clone(),
        dry_run,
    }
}

struct LogUndo;

#[async_trait]
impl Tool<AppContext, Invoker> for LogUndo {
    type Input = RecordId;
    type Output = Undone;
    type Plan = Undo;

    fn definition(&self) -> &'static Definition {
        &LOG_UNDO_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: RecordId) -> Result<Undo> {
        let id = Uuid::try_parse(input.id.trim())
            .map_err(|_| Error::invalid("id", "it is not the id of a record"))?;
        let found = site.undoable(id).await?;
        found.change()?;
        Ok(found)
    }

    async fn commit(&self, site: &Writes<'_>, plan: Undo) -> Result<Undone> {
        // What came back is what the change found, not what the plan did.
        let done = site.undo(plan.record.id).await?;
        let mut undone = undone(&plan, false);
        (undone.translations, undone.left) = (done.translations, done.left);
        Ok(undone)
    }

    fn text(&self, output: &Undone) -> Vec<String> {
        let what = format!("{} of {}", output.action, output.target);
        let mut lines = vec![
            if output.dry_run {
                format!("Dry run: {what} would be undone; nothing was changed.")
            } else {
                format!("Undone: {what}.")
            },
            format!("before: {}", output.before),
            format!("after: {}", output.after),
        ];
        if !output.translations.is_empty() {
            lines.push(format!("translations: {}", output.translations.join(", ")));
        }
        lines.extend(output.left.iter().cloned());
        lines
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for LogUndo {
    fn preview(&self, plan: &Undo) -> Undone {
        undone(plan, true)
    }

    async fn rehearse(&self, site: &Reads<'_>, plan: &Undo) -> Result<()> {
        site.rehearse_undo(plan).await
    }
}
