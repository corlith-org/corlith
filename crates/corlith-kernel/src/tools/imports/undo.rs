//! A run rolled back: what it made goes, each thing only while it is as the import left it and
//! nothing else needs it. What was changed since, and what something else refers to, stays and
//! is listed; its record stays too, so a later import does not make it a second time.

use std::collections::BTreeMap;
use std::time::Duration;

use corlith_core::{Error, Result, Text};
use corlith_import::Kind;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::json;
use tokio::time::Instant;
use uuid::Uuid;

use super::super::{Reads, Writes};
use super::places::shown;
use crate::governance::actions;
use crate::imports::{Fate, Lease, RELEASED, Record, Run, State};

/// What goes first is what names other things.
const ORDER: [Kind; 6] = [
    Kind::MenuLink,
    Kind::Address,
    Kind::Entry,
    Kind::Term,
    Kind::File,
    Kind::Menu,
];
/// How many kept things are listed.
const MAX_LISTED: usize = 500;

/// Something a rollback leaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(super) struct Left {
    /// `entry`, `term`, `file`, `menu`, `menu_link` or `address`.
    pub kind: String,
    /// Its id in the old site.
    pub foreign_id: String,
    /// What it is here: an item's or a file's id, a menu's name.
    pub here: String,
    pub why: String,
}

#[derive(Debug, Default)]
pub(super) struct Undone {
    /// How many went, by kind.
    pub deleted: BTreeMap<String, u64>,
    pub kept: Vec<Left>,
    pub kept_count: u64,
}

impl Undone {
    fn deleted(&mut self, record: &Record) {
        *self.deleted.entry(record.kind.clone()).or_default() += 1;
    }

    fn kept(&mut self, record: &Record, why: &str) {
        self.kept_count += 1;
        if self.kept.len() < MAX_LISTED {
            self.kept.push(Left {
                kind: record.kind.clone(),
                foreign_id: shown(&record.foreign_id),
                here: shown(&record.target),
                why: why.to_owned(),
            });
        }
    }
}

pub(super) struct Plan {
    pub run: Uuid,
    pub would: Undone,
}

/// How often it is asked whether files may go that were in use a moment ago.
const ASKED_EVERY: Duration = Duration::from_secs(3);

/// The run `named`, or the newest that is not rolled back yet.
async fn run_of(site: &Reads<'_>, named: Option<Uuid>) -> Result<Run> {
    if let Some(id) = named {
        return site.import_run(id).await;
    }
    site.import_runs(100)
        .await?
        .into_iter()
        .find(|run| run.state != State::RolledBack.name())
        .ok_or_else(|| Error::not_found("import run to roll back"))
}

pub(super) async fn plan(site: &Reads<'_>, named: Option<Uuid>) -> Result<Plan> {
    if !site.by_operator() {
        return Err(Error::access_denied(super::ON_THE_SERVER));
    }
    let run = run_of(site, named).await?;
    run.refuse_if_alive()?;
    let run = run.id;
    let mut would = Undone::default();
    for kind in ORDER {
        let mut after = None;
        loop {
            let records = site.import_made(run, kind.name(), after).await?;
            let Some(last) = records.last() else {
                break;
            };
            after = Some(last.id);
            for record in &records {
                match site.import_fate(record).await? {
                    Fate::Gone => {}
                    Fate::Kept(why) | Fate::Needed(why) => would.kept(record, why),
                    Fate::Item(_) | Fate::Other => would.deleted(record),
                }
            }
        }
    }
    Ok(Plan { run, would })
}

pub(super) async fn undo(site: &Writes<'_>, run: Uuid) -> Result<Undone> {
    let lease = site.begin_import_rollback(run).await?;
    let mut done = Undone::default();
    let worked = Box::pin(work(site, &lease, &mut done)).await;
    let state = if worked.is_ok() && done.kept_count == 0 {
        State::RolledBack
    } else {
        State::PartlyRolledBack
    };
    let summary = json!({ "deleted": done.deleted, "kept": done.kept_count });
    let ended = site
        .end_import(actions::IMPORT_ROLLBACK, &lease, state, None, summary)
        .await;
    worked?;
    ended?;
    Ok(done)
}

async fn work(site: &Writes<'_>, lease: &Lease, done: &mut Undone) -> Result<()> {
    let reads = site.reading();
    for kind in ORDER {
        // What was needed when it was asked may be free once the others have gone.
        let mut needed: Vec<(Record, &'static str)> = Vec::new();
        let mut after = None;
        loop {
            let records = reads.import_made(lease.run(), kind.name(), after).await?;
            let Some(last) = records.last() else {
                break;
            };
            after = Some(last.id);
            for record in records {
                if let Some(why) = one(site, lease, &record, done).await? {
                    needed.push((record, why));
                }
            }
        }
        // A file is kept a while longer than what showed it, which went just now: this waits that
        // long and no longer, so that a rollback ends whole (seventy-first review BL14).
        let until = Instant::now() + corlith_media::RECENT_CLAIM + ASKED_EVERY;
        loop {
            let before = needed.len();
            let mut still = Vec::new();
            for (record, _) in std::mem::take(&mut needed) {
                if let Some(why) = one(site, lease, &record, done).await? {
                    still.push((record, why));
                }
            }
            needed = still;
            if needed.iter().any(|(_, why)| *why == RELEASED) && Instant::now() < until {
                tokio::time::sleep(ASKED_EVERY).await;
            } else if needed.len() == before || needed.is_empty() {
                break;
            }
        }
        for (record, why) in &needed {
            done.kept(record, why);
        }
    }
    Ok(())
}

/// Undo one thing; why it is needed still, if it is.
async fn one(
    site: &Writes<'_>,
    lease: &Lease,
    record: &Record,
    done: &mut Undone,
) -> Result<Option<&'static str>> {
    lease.check().await?;
    match Box::pin(site.import_undo(record)).await? {
        Fate::Gone => {}
        Fate::Kept(why) => done.kept(record, why),
        Fate::Needed(why) => return Ok(Some(why)),
        Fate::Item(_) | Fate::Other => done.deleted(record),
    }
    Ok(None)
}

pub(super) fn run_id(text: Option<&str>) -> Result<Option<Uuid>> {
    text.map(|text| {
        Uuid::try_parse(text).map_err(|_| {
            Error::invalid(
                "run",
                Text::plain("the id of a run (corlith import status)"),
            )
        })
    })
    .transpose()
}
