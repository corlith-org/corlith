//! What the administration's page of imports shows (`/admin/imports`): the runs and their messages.
//! It rolls one back with [`crate::tools::roll_back_import`]; a run begins on the command line only
//! (ARCHITECTURE "Importers").

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use corlith_core::Result;
use serde::Serialize;
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{self, Actor};
use crate::imports::{self, IMPORT_ADMINISTER, State};

/// The runs the page lists: the newest.
const RUNS_SHOWN: u64 = 100;

/// What a run counted of one kind of thing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Counted {
    pub found: u64,
    pub new: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub used: u64,
    pub kept: u64,
    pub not_imported: u64,
}

/// A run of an import, for a person who administers them.
#[derive(Debug, Clone, Serialize)]
pub struct RunShown {
    pub id: Uuid,
    /// `running`, `rolling_back`, `stopped`, `limited`, `completed`, `rolled_back` or
    /// `partly_rolled_back`; `interrupted` for one that says it works and gives no sign of life.
    pub state: String,
    /// It works now.
    pub works: bool,
    pub source: String,
    pub site: String,
    pub file: String,
    pub started_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub counts: BTreeMap<String, Counted>,
}

fn shown(run: imports::Run, now: corlith_db::Timestamp) -> RunShown {
    let works = run.works(now).is_some();
    let says_so = [State::Running, State::RollingBack]
        .iter()
        .any(|state| state.name() == run.state);
    RunShown {
        id: run.id,
        state: if says_so && !works {
            "interrupted".to_owned()
        } else {
            run.state
        },
        works,
        source: run.source,
        site: run.site,
        file: run.file,
        started_at: run.started_at.into(),
        updated_at: run.updated_at.into(),
        counts: serde_json::from_value(run.counts).unwrap_or_default(),
    }
}

/// A message of a run.
#[derive(Debug, Clone, Serialize)]
pub struct MessageShown {
    pub id: Uuid,
    pub level: String,
    pub kind: String,
    pub foreign_id: String,
    pub title: String,
    pub message: String,
}

/// The newest runs, for an actor with `import.administer`.
pub async fn runs(ctx: &AppContext, actor: &Actor) -> Result<Vec<RunShown>> {
    imports::by_a_person(actor)?;
    governance::require_now(ctx, actor, IMPORT_ADMINISTER).await?;
    let now = imports::clock(&ctx.db).await?;
    let runs = imports::runs(&ctx.db, RUNS_SHOWN).await?;
    Ok(runs.into_iter().map(|run| shown(run, now)).collect())
}

/// Run `id`, for an actor with `import.administer`.
pub async fn run(ctx: &AppContext, actor: &Actor, id: Uuid) -> Result<RunShown> {
    imports::by_a_person(actor)?;
    governance::require_now(ctx, actor, IMPORT_ADMINISTER).await?;
    let now = imports::clock(&ctx.db).await?;
    Ok(shown(imports::run(&ctx.db, id).await?, now))
}

/// The levels messages have.
pub fn levels() -> [&'static str; 4] {
    imports::LEVELS
}

/// The messages of run `id` after `after`, at most `limit`, and whether there are more; for an
/// actor with `import.administer`.
pub async fn messages(
    ctx: &AppContext,
    actor: &Actor,
    id: Uuid,
    level: Option<&str>,
    after: Option<Uuid>,
    limit: u64,
) -> Result<(Vec<MessageShown>, bool)> {
    imports::by_a_person(actor)?;
    governance::require_now(ctx, actor, IMPORT_ADMINISTER).await?;
    let stored = imports::messages(&ctx.db, id, level, after, limit.saturating_add(1)).await?;
    let more = stored.len() as u64 > limit;
    let shown = stored
        .into_iter()
        .take(usize::try_from(limit).unwrap_or(usize::MAX))
        .map(|message| MessageShown {
            id: message.id,
            level: message.level,
            kind: message.kind,
            foreign_id: message.foreign_id,
            title: message.title,
            message: message.text,
        })
        .collect();
    Ok((shown, more))
}
