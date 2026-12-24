//! The import tools (ARCHITECTURE "Importers"): `import.inspect`, `import.run`,
//! `import.status`, `import.messages` and `import.rollback`, and the rollback of the
//! administration's page ([`page`]). What a file holds is `corlith-import`'s to read;
//! what became of it is `crate::imports`' to record; these decide where things go and save them
//! through the handles every tool writes with.
//!
//! * **The file is data.** It is read three times: what it holds, what a run would do, and the
//!   run. It must read whole, and every value named in the mapping file must exist here, before
//!   anything is written; a file that changed in between ends the run.
//! * **One thing, one save.** An entry or a term and the record of what it became commit
//!   together. A run that is killed goes on when it is called again with the same file.
//! * **People before files.** What someone changed or deleted here since an import is neither
//!   changed, made again nor rolled back; it is said.

use std::collections::BTreeMap;

use async_trait::async_trait;
use corlith_core::{Error, Result, Text};
use corlith_tools::{CliShape, Definition, Effect, Front, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::{Invoker, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::governance::actions;
use crate::imports::{IMPORT_ADMINISTER, LEVELS, Run};

mod custom;
mod entry;
mod inspect;
mod links;
mod places;
mod plan;
mod run;
mod undo;

pub(super) use undo::carry_out;

use plan::{Count, Tally};

/// Why the tools that write are the command line's only.
const ON_THE_SERVER: &str =
    "it reads a file on the server, which only the site's operator names on the command line";
const BY_THE_OPERATOR: &str =
    "it deletes much at once, which only the site's operator does, on the command line";

pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry
        .with(inspect::ImportInspect)?
        .with_preview(ImportRun)?
        .with(ImportStatus)?
        .with(ImportMessages)?
        .with_preview(ImportRollback)
}

// ---------------------------------------------------------------------------------------
// import.run
// ---------------------------------------------------------------------------------------

const RUN_TOOL: Definition = Definition {
    name: "import.run",
    summary: "Import posts, pages, terms, menus and old addresses from a WordPress export file (the XML file its own export screen writes). Run it with --dry-run first: it says what would come, what has no place here and which addresses clash. Running it again goes on where a run ended, brings what is new or different in the file and never makes anything twice; what was changed here since is left as it is. Files of the old site are fetched only with --fetch-media, and only from the hosts named with --media-host. No accounts are made. The operator's only; recorded in the audit log.",
    permissions: &[IMPORT_ADMINISTER, crate::content_files::SET_DATES],
    authority: false,
    effect: Effect::Write,
    idempotent: true,
    audit: Some(actions::IMPORT_RUN.name()),
    revisions: true,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["export_file"],
        renamed: &[("media_hosts", "media-host")],
        ..CliShape::words(&["import", "run"])
    },
    not_on: &[(Front::Api, ON_THE_SERVER), (Front::Agent, ON_THE_SERVER)],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RunInput {
    /// The export file, on the machine the site runs on.
    export_file: String,
    /// A mapping file (YAML): which account an author is, and which type, field, term set and
    /// menu things go to. Without it, by the names the site uses.
    #[serde(default)]
    map: Option<String>,
    /// Stop after this many entries were made or changed; the next run goes on from there.
    #[serde(default)]
    limit: Option<u64>,
    /// Fetch the files that entries show from the old site.
    #[serde(default)]
    fetch_media: bool,
    /// A host files may be fetched from (`old.example.com`); repeat it for more.
    #[serde(default)]
    media_hosts: Vec<String>,
    /// What wrote the file (default: `wordpress-export`, the only one yet).
    #[serde(default)]
    source: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Imported {
    /// The run; none for a dry run.
    run: Option<String>,
    /// `completed`, or `limited` when it ended at its limit; `dry_run`.
    state: String,
    /// The address of the old site.
    site: String,
    counts: BTreeMap<String, Count>,
    /// What does not come, and why.
    without: Vec<String>,
    /// What comes otherwise than it was, and in how many entries.
    changes: BTreeMap<String, u64>,
    /// Old addresses that cannot lead to what they led to (the first of them).
    clashes: Vec<String>,
    /// How many there are.
    clashed: u64,
    /// How many messages the run kept (`import messages`).
    messages: u64,
    /// Nothing was changed: this is what would be.
    dry_run: bool,
}

fn imported(plan: &plan::Plan, tally: &Tally) -> Imported {
    Imported {
        run: None,
        state: "dry_run".to_owned(),
        site: places::shown(&plan.survey.site.address),
        counts: tally.counts.clone(),
        without: plan.without.clone(),
        changes: tally.changes.clone(),
        clashes: tally.clashes.clone(),
        clashed: tally.clashed,
        messages: 0,
        dry_run: true,
    }
}

struct ImportRun;

#[async_trait]
impl Tool<AppContext, Invoker> for ImportRun {
    type Input = RunInput;
    type Output = Imported;
    type Plan = plan::Plan;

    fn definition(&self) -> &'static Definition {
        &RUN_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: RunInput) -> Result<plan::Plan> {
        Box::pin(plan::plan(site, input)).await
    }

    async fn commit(&self, site: &Writes<'_>, plan: plan::Plan) -> Result<Imported> {
        let done = Box::pin(run::run(site, &plan)).await?;
        Ok(Imported {
            run: Some(done.run.to_string()),
            state: done.state.name().to_owned(),
            messages: done.messages,
            dry_run: false,
            ..imported(&plan, &done.tally)
        })
    }

    fn text(&self, output: &Imported) -> Vec<String> {
        let mut lines = vec![match &output.run {
            None => format!("Dry run: nothing was changed. From {}:", output.site),
            Some(run) => format!("Import {run} from {}: {}.", output.site, output.state),
        }];
        for (what, count) in &output.counts {
            lines.push(format!("  {what}: {}", counted(count, output.dry_run)));
        }
        let mut told = |head: &str, all: Vec<String>| {
            if !all.is_empty() {
                lines.push(head.to_owned());
                lines.extend(all.into_iter().map(|line| format!("  {line}")));
            }
        };
        told("What does not come:", output.without.clone());
        told(
            "What comes otherwise than it was (in how many entries):",
            output
                .changes
                .iter()
                .map(|(what, count)| format!("{count}: {what}"))
                .collect(),
        );
        told("Old addresses that clash:", output.clashes.clone());
        let more = output.clashed.saturating_sub(output.clashes.len() as u64);
        if more > 0 {
            lines.push(format!("  and {more} more"));
        }
        if output.state == crate::imports::State::Limited.name() {
            lines.push("Stopped at the limit: run it again to go on.".to_owned());
        }
        if output.messages > 0 {
            lines.push(format!(
                "{} messages: corlith import messages",
                output.messages
            ));
        }
        lines
    }
}

impl Preview<AppContext, Invoker> for ImportRun {
    fn preview(&self, plan: &plan::Plan) -> Imported {
        imported(plan, &plan.tally)
    }
}

/// `found 3: 2 new, 1 not imported`.
fn counted(count: &Count, dry_run: bool) -> String {
    let parts = [
        (count.new, "new"),
        (count.updated, "changed in the file"),
        (count.unchanged, "here already"),
        (count.used, "here before, used"),
        (count.kept, "changed or deleted here, left"),
        (count.not_imported, "not imported"),
    ];
    let parts: Vec<String> = parts
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!("{count} {what}"))
        .collect();
    let tense = if dry_run { "holds" } else { "held" };
    if parts.is_empty() {
        format!("the file {tense} {}", count.found)
    } else {
        format!("the file {tense} {}: {}", count.found, parts.join(", "))
    }
}

// ---------------------------------------------------------------------------------------
// import.status
// ---------------------------------------------------------------------------------------

const STATUS_TOOL: Definition = Definition {
    name: "import.status",
    summary: "The imports that ran, newest first: what each read, how it stands and what it counted. No agent reads it: it speaks of what is not published.",
    permissions: &[IMPORT_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("runs"),
        ..CliShape::words(&["import", "status"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StatusInput {
    /// One run, by its id.
    #[serde(default)]
    run: Option<String>,
    /// At most this many runs (default 20, at most 200).
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RunRow {
    id: String,
    /// `running` and `rolling_back` (it works, or was killed: at work, `updated` is never more
    /// than some seconds old), `stopped` (by an error), `limited`, `completed`, `rolled_back` or
    /// `partly_rolled_back`.
    state: String,
    source: String,
    site: String,
    file: String,
    started: String,
    updated: String,
    counts: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Status {
    runs: Vec<RunRow>,
}

fn row(run: Run) -> RunRow {
    let at = |at: corlith_db::Timestamp| {
        chrono::DateTime::<chrono::Utc>::from(at).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    RunRow {
        id: run.id.to_string(),
        state: run.state,
        source: run.source,
        site: run.site,
        file: run.file,
        started: at(run.started_at),
        updated: at(run.updated_at),
        counts: run.counts,
    }
}

struct ImportStatus;

#[async_trait]
impl Tool<AppContext, Invoker> for ImportStatus {
    type Input = StatusInput;
    type Output = Status;
    type Plan = StatusInput;

    fn definition(&self) -> &'static Definition {
        &STATUS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: StatusInput) -> Result<StatusInput> {
        site.require(IMPORT_ADMINISTER).await?;
        undo::run_id(input.run.as_deref())?;
        Ok(input)
    }

    async fn commit(&self, site: &Writes<'_>, input: StatusInput) -> Result<Status> {
        let reads = site.reading();
        let runs = match undo::run_id(input.run.as_deref())? {
            Some(id) => vec![reads.import_run(id).await?],
            None => {
                reads
                    .import_runs(input.limit.unwrap_or(20).clamp(1, 200))
                    .await?
            }
        };
        Ok(Status {
            runs: runs.into_iter().map(row).collect(),
        })
    }

    fn text(&self, output: &Status) -> Vec<String> {
        if output.runs.is_empty() {
            return vec!["Nothing was imported yet.".to_owned()];
        }
        let mut lines = Vec::new();
        for run in &output.runs {
            lines.push(format!(
                "{} {} {} from {} ({}), last at {}",
                run.id, run.state, run.file, run.site, run.source, run.updated
            ));
            let counts: BTreeMap<String, CountRead> =
                serde_json::from_value(run.counts.clone()).unwrap_or_default();
            for (what, count) in counts {
                lines.push(format!(
                    "  {what}: {} found, {} new, {} changed, {} not imported",
                    count.found, count.new, count.updated, count.not_imported
                ));
            }
        }
        lines
    }
}

/// A [`Count`] as a run stored it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CountRead {
    found: u64,
    new: u64,
    updated: u64,
    not_imported: u64,
}

// ---------------------------------------------------------------------------------------
// import.messages
// ---------------------------------------------------------------------------------------

const MESSAGES_TOOL: Definition = Definition {
    name: "import.messages",
    summary: "What an import said of single things: those it did not bring and why, those that came otherwise than they were, and those it left as they are here. No agent reads it: it names what is not published.",
    permissions: &[IMPORT_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("messages"),
        ..CliShape::words(&["import", "messages"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MessagesInput {
    /// The run, by its id (default: the newest).
    #[serde(default)]
    run: Option<String>,
    /// Only `not_imported`, `changed`, `note`, or `kept` (what a rollback left).
    #[serde(default)]
    level: Option<String>,
    /// Those after this message, by its id: the next page.
    #[serde(default)]
    after: Option<String>,
    /// At most this many (default 100, at most 1000).
    #[serde(default)]
    limit: Option<u64>,
}

struct MessagesPlan {
    run: Option<Uuid>,
    level: Option<String>,
    after: Option<Uuid>,
    limit: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
struct MessageRow {
    id: String,
    level: String,
    /// `entry`, `term`, `file`, `menu`, `menu_link` or `address`.
    kind: String,
    /// Its id in the old site; empty for what is of the file as a whole (`kind` `file`).
    foreign_id: String,
    title: String,
    message: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Messages {
    run: Option<String>,
    messages: Vec<MessageRow>,
    /// What `after` takes for the next page, when there may be one.
    next: Option<String>,
}

struct ImportMessages;

#[async_trait]
impl Tool<AppContext, Invoker> for ImportMessages {
    type Input = MessagesInput;
    type Output = Messages;
    type Plan = MessagesPlan;

    fn definition(&self) -> &'static Definition {
        &MESSAGES_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: MessagesInput) -> Result<MessagesPlan> {
        site.require(IMPORT_ADMINISTER).await?;
        if let Some(level) = &input.level
            && !LEVELS.contains(&level.as_str())
        {
            return Err(Error::invalid(
                "level",
                Text::plain(format!("one of: {}", LEVELS.join(", "))),
            ));
        }
        let after = input
            .after
            .as_deref()
            .map(Uuid::try_parse)
            .transpose()
            .map_err(|_| Error::invalid("after", Text::plain("the id of a message")))?;
        let run = match undo::run_id(input.run.as_deref())? {
            Some(id) => Some(site.import_run(id).await?.id),
            None => site.import_runs(1).await?.first().map(|run| run.id),
        };
        Ok(MessagesPlan {
            run,
            level: input.level,
            after,
            limit: input.limit.unwrap_or(100).clamp(1, 1000),
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: MessagesPlan) -> Result<Messages> {
        let stored = match plan.run {
            Some(run) => {
                site.reading()
                    .import_messages(run, plan.level.as_deref(), plan.after, plan.limit)
                    .await?
            }
            None => Vec::new(),
        };
        let next = stored
            .last()
            .filter(|_| stored.len() as u64 == plan.limit)
            .map(|message| message.id.to_string());
        let messages = stored
            .into_iter()
            .map(|message| MessageRow {
                id: message.id.to_string(),
                level: message.level,
                kind: message.kind,
                foreign_id: message.foreign_id,
                title: message.title,
                message: message.text,
            })
            .collect();
        Ok(Messages {
            run: plan.run.map(|run| run.to_string()),
            messages,
            next,
        })
    }

    fn text(&self, output: &Messages) -> Vec<String> {
        let mut lines: Vec<String> = output
            .messages
            .iter()
            .map(|message| {
                let of = if message.foreign_id.is_empty() {
                    String::new()
                } else {
                    format!(
                        " {} {} `{}`",
                        message.kind, message.foreign_id, message.title
                    )
                };
                format!("[{}]{of}: {}", message.level, message.message)
            })
            .collect();
        if lines.is_empty() {
            lines.push("No messages.".to_owned());
        }
        if let Some(next) = &output.next {
            lines.push(format!("More: --after {next}"));
        }
        lines
    }
}

// ---------------------------------------------------------------------------------------
// import.rollback
// ---------------------------------------------------------------------------------------

pub(super) const ROLLBACK_TOOL: Definition = Definition {
    name: "import.rollback",
    summary: "Delete what an import made: entries, terms, files, menus, links and redirects, each only while it is as the import left it and nothing else needs it. What was changed since is listed and kept; what was here before the import is not touched, and what the import changed of an earlier one's is not changed back. Files go two minutes after the entries that showed them, so it may wait that long. Run it with --dry-run first. The operator's only; each deletion recorded in the audit log. Destructive: confirmed.",
    permissions: &[IMPORT_ADMINISTER],
    authority: false,
    effect: Effect::Destructive,
    idempotent: true,
    audit: Some(actions::IMPORT_ROLLBACK.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape::words(&["import", "rollback"]),
    not_on: &[
        (Front::Api, BY_THE_OPERATOR),
        (Front::Agent, BY_THE_OPERATOR),
    ],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RollbackInput {
    /// The run, by its id (default: the newest that is not rolled back).
    #[serde(default)]
    run: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RolledBack {
    run: String,
    /// How many were deleted, by kind.
    deleted: BTreeMap<String, u64>,
    /// What was kept, and why (the first of them).
    kept: Vec<undo::Left>,
    /// How many were kept.
    kept_count: u64,
    /// Nothing was changed: this is what would be.
    dry_run: bool,
}

struct ImportRollback;

#[async_trait]
impl Tool<AppContext, Invoker> for ImportRollback {
    type Input = RollbackInput;
    type Output = RolledBack;
    type Plan = undo::Plan;

    fn definition(&self) -> &'static Definition {
        &ROLLBACK_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: RollbackInput) -> Result<undo::Plan> {
        let run = undo::run_id(input.run.as_deref())?;
        Box::pin(undo::plan(site, run)).await
    }

    async fn commit(&self, site: &Writes<'_>, plan: undo::Plan) -> Result<RolledBack> {
        let done = Box::pin(undo::undo(site, plan.run)).await?;
        Ok(RolledBack {
            run: plan.run.to_string(),
            deleted: done.deleted,
            kept: done.kept,
            kept_count: done.kept_count,
            dry_run: false,
        })
    }

    fn text(&self, output: &RolledBack) -> Vec<String> {
        let deleted: Vec<String> = output
            .deleted
            .iter()
            .map(|(kind, count)| format!("{kind}: {count}"))
            .collect();
        let deleted = if deleted.is_empty() {
            "nothing".to_owned()
        } else {
            deleted.join(", ")
        };
        let mut lines = vec![if output.dry_run {
            format!(
                "Dry run: nothing was changed. Of import {}, would delete {deleted}.",
                output.run
            )
        } else {
            format!("Import {} rolled back: deleted {deleted}.", output.run)
        }];
        if output.kept_count > 0 {
            lines.push(format!("Kept {}:", output.kept_count));
            lines.extend(output.kept.iter().map(|left| {
                format!(
                    "  {} {} ({}): {}",
                    left.kind, left.foreign_id, left.here, left.why
                )
            }));
        }
        lines
    }
}

impl Preview<AppContext, Invoker> for ImportRollback {
    fn preview(&self, plan: &undo::Plan) -> RolledBack {
        RolledBack {
            run: plan.run.to_string(),
            deleted: plan.would.deleted.clone(),
            kept: plan.would.kept.clone(),
            kept_count: plan.would.kept_count,
            dry_run: true,
        }
    }
}
