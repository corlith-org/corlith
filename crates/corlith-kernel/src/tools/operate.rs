//! Running a site (ARCHITECTURE "Tools"): what it keeps for itself in its key/value store (the
//! operator's only: [`crate::state`]), its two logs, the jobs that are due, and the renditions
//! of its images.

use async_trait::async_trait;
use corlith_core::{Error, Result};
use corlith_tools::{CliShape, Definition, Effect, Front, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::defs::said;
use super::{AuditEntry, AuditQuery, Invoker, Reads, Source, Tools, Writes};
use crate::context::AppContext;
use crate::events::{EventQuery, Severity, StoredEvent};
use crate::governance::{JOBS_ADMINISTER, actions};
use crate::media::MEDIA_ADMINISTER;

/// Who administers configuration (declared by the administration module).
const CONFIG_ADMINISTER: &str = "config.administer";
/// What the pages of the logs need beside each log's own permission.
const ADMIN_ACCESS: &str = crate::items::ADMIN_ACCESS;

/// Every tool of this file, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry
        .with(StateList)?
        .with(StateGet)?
        .with_preview(StateSet)?
        .with_preview(StateDelete)?
        .with(LogList)?
        .with(LogShow)?
        .with(JobsRunDue)?
        .with_preview(RenditionsFlush)?
        .with_preview(RenditionsBuild)
}

// ---------------------------------------------------------------------------------------
// state.list, state.get, state.set, state.delete
// ---------------------------------------------------------------------------------------

/// Why the site's own store is reached from the command line only.
const OPERATOR_ONLY: &str =
    "what the site keeps for itself is repaired by the operator of its machine, not over the web";

const STATE_LIST_TOOL: Definition = Definition {
    name: "state.list",
    summary: "List the keys of a namespace of the site's key/value store that are read and written by hand.",
    permissions: &[CONFIG_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["namespace"],
        ..CliShape::words(&["state", "list"])
    },
    not_on: &[(Front::Api, OPERATOR_ONLY), (Front::Agent, OPERATOR_ONLY)],
};

const STATE_GET_TOOL: Definition = Definition {
    name: "state.get",
    summary: "Show what the site's key/value store holds under a key (never a secret, nor what something is allowed by).",
    cli: CliShape {
        positional: &["namespace", "key"],
        ..CliShape::words(&["state", "get"])
    },
    ..STATE_LIST_TOOL
};

const STATE_SET_TOOL: Definition = Definition {
    name: "state.set",
    summary: "Write a value into the site's key/value store, for a repair (never a secret, nor what something is allowed by).",
    effect: Effect::Write,
    audit: Some(actions::STATE_SET.name()),
    cli: CliShape {
        positional: &["namespace", "key", "value"],
        ..CliShape::words(&["state", "set"])
    },
    ..STATE_LIST_TOOL
};

const STATE_DELETE_TOOL: Definition = Definition {
    name: "state.delete",
    summary: "Remove a key from the site's key/value store, for a repair.",
    effect: Effect::Destructive,
    audit: Some(actions::STATE_DELETE.name()),
    cli: CliShape {
        positional: &["namespace", "key"],
        ..CliShape::words(&["state", "delete"])
    },
    ..STATE_LIST_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct NamespaceInput {
    /// The namespace, e.g. `search`.
    namespace: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct StateKeys {
    namespace: String,
    keys: Vec<String>,
}

struct StateList;

#[async_trait]
impl Tool<AppContext, Invoker> for StateList {
    type Input = NamespaceInput;
    type Output = StateKeys;
    type Plan = StateKeys;

    fn definition(&self) -> &'static Definition {
        &STATE_LIST_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: NamespaceInput) -> Result<StateKeys> {
        Ok(StateKeys {
            keys: site.state_keys(&input.namespace).await?,
            namespace: input.namespace,
        })
    }

    async fn commit(&self, _: &Writes<'_>, keys: StateKeys) -> Result<StateKeys> {
        Ok(keys)
    }

    fn text(&self, output: &StateKeys) -> Vec<String> {
        if output.keys.is_empty() {
            vec![format!("{} holds nothing.", output.namespace)]
        } else {
            output.keys.clone()
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct KeyInput {
    /// The namespace, e.g. `search`.
    namespace: String,
    /// The key, e.g. `rebuild`.
    key: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct StateEntry {
    namespace: String,
    key: String,
    value: Value,
}

struct StateGet;

#[async_trait]
impl Tool<AppContext, Invoker> for StateGet {
    type Input = KeyInput;
    type Output = StateEntry;
    type Plan = StateEntry;

    fn definition(&self) -> &'static Definition {
        &STATE_GET_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: KeyInput) -> Result<StateEntry> {
        let value = site
            .state_entry(&input.namespace, &input.key)
            .await?
            .ok_or_else(|| Error::not_found(format!("`{}/{}`", input.namespace, input.key)))?;
        Ok(StateEntry {
            namespace: input.namespace,
            key: input.key,
            value,
        })
    }

    async fn commit(&self, _: &Writes<'_>, entry: StateEntry) -> Result<StateEntry> {
        Ok(entry)
    }

    fn text(&self, output: &StateEntry) -> Vec<String> {
        vec![output.value.to_string()]
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SetInput {
    /// The namespace, e.g. `search`.
    namespace: String,
    /// The key, e.g. `rebuild`.
    key: String,
    /// The value, as JSON (a text in its quotation marks).
    value: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub(super) struct StateChange {
    namespace: String,
    key: String,
    /// What it holds now (in a dry run: would hold); nothing after a removal.
    value: Option<Value>,
    changed: bool,
    /// Whether it was only a dry run: the store is as it was.
    dry_run: bool,
}

fn state_text(output: &StateChange) -> Vec<String> {
    let entry = format!("{}/{}", output.namespace, output.key);
    let line = match &output.value {
        Some(value) => format!("{entry} = {value}"),
        None if output.changed => format!("{entry} removed"),
        None => format!("{entry} holds nothing"),
    };
    said(vec![line], output.dry_run)
}

struct StateSet;

#[async_trait]
impl Tool<AppContext, Invoker> for StateSet {
    type Input = SetInput;
    type Output = StateChange;
    type Plan = StateChange;

    fn definition(&self) -> &'static Definition {
        &STATE_SET_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: SetInput) -> Result<StateChange> {
        let value: Value = serde_json::from_str(&input.value).map_err(|_| {
            Error::invalid(
                "value",
                "it is not JSON (a text goes in quotation marks: '\"text\"')",
            )
        })?;
        let held = site.state_entry(&input.namespace, &input.key).await?;
        Ok(StateChange {
            namespace: input.namespace,
            key: input.key,
            changed: held.as_ref() != Some(&value),
            value: Some(value),
            dry_run: false,
        })
    }

    async fn commit(&self, site: &Writes<'_>, change: StateChange) -> Result<StateChange> {
        let changed = site
            .put_state(&change.namespace, &change.key, change.value.as_ref())
            .await?;
        Ok(StateChange { changed, ..change })
    }

    fn text(&self, output: &StateChange) -> Vec<String> {
        state_text(output)
    }
}

impl Preview<AppContext, Invoker> for StateSet {
    fn preview(&self, change: &StateChange) -> StateChange {
        StateChange {
            dry_run: true,
            ..change.clone()
        }
    }
}

struct StateDelete;

#[async_trait]
impl Tool<AppContext, Invoker> for StateDelete {
    type Input = KeyInput;
    type Output = StateChange;
    type Plan = StateChange;

    fn definition(&self) -> &'static Definition {
        &STATE_DELETE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: KeyInput) -> Result<StateChange> {
        let held = site.state_entry(&input.namespace, &input.key).await?;
        Ok(StateChange {
            namespace: input.namespace,
            key: input.key,
            changed: held.is_some(),
            value: None,
            dry_run: false,
        })
    }

    async fn commit(&self, site: &Writes<'_>, change: StateChange) -> Result<StateChange> {
        let changed = site.put_state(&change.namespace, &change.key, None).await?;
        Ok(StateChange { changed, ..change })
    }

    fn text(&self, output: &StateChange) -> Vec<String> {
        state_text(output)
    }
}

impl Preview<AppContext, Invoker> for StateDelete {
    fn preview(&self, change: &StateChange) -> StateChange {
        StateChange {
            dry_run: true,
            ..change.clone()
        }
    }
}

// ---------------------------------------------------------------------------------------
// log.list, log.show
// ---------------------------------------------------------------------------------------

const LOG_LIST_TOOL: Definition = Definition {
    name: "log.list",
    summary: "List the records of the application log, or of the audit log, newest first (each needs its own page's permission, and an audit record shows what you may read of it).",
    permissions: &[ADMIN_ACCESS],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("records"),
        ..CliShape::words(&["log", "list"])
    },
    not_on: &[],
};

const LOG_SHOW_TOOL: Definition = Definition {
    name: "log.show",
    summary: "Show one record of the application log or of the audit log whole, as far as you may read it.",
    cli: CliShape {
        positional: &["id"],
        ..CliShape::words(&["log", "show"])
    },
    ..LOG_LIST_TOOL
};

/// The most records a page holds.
const MAX_RECORDS: u64 = 200;
/// Records a page holds unless asked.
const DEFAULT_RECORDS: u64 = 50;

/// Which log is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Log {
    Application,
    Audit,
}

impl Log {
    fn as_str(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Audit => "audit",
        }
    }

    fn named(name: Option<&str>) -> Result<Self> {
        match name {
            None | Some("application") => Ok(Self::Application),
            Some("audit") => Ok(Self::Audit),
            Some(other) => Err(Error::invalid(
                "log",
                format!("`{other}` is not a log: application or audit"),
            )),
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct LogInput {
    /// Which log: application (unless given) or audit.
    log: Option<String>,
    /// Only records of this severity: info, warning or error (the application log).
    severity: Option<String>,
    /// Only records from this source: a part of the site (`jobs`), or where a change of authority
    /// came from (`cli`).
    source: Option<String>,
    /// Only records of this action (`user.update`) or family of actions (`user.`; the audit log).
    action: Option<String>,
    /// Only records with this in their text (the audit log: in who did it, or to what).
    search: Option<String>,
    /// At most this many (50 unless given, 200 at most).
    limit: Option<u64>,
    /// Pass over this many first.
    offset: Option<u64>,
}

/// One record of either log, in short.
#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct LogRow {
    id: String,
    at: String,
    /// The application log's: info, warning or error.
    severity: Option<String>,
    source: String,
    /// What happened: a code (`job.dead`) or an action (`user.update`).
    what: String,
    /// The message, or who did it to what.
    message: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct LogPage {
    log: String,
    records: Vec<LogRow>,
    /// How many match in all.
    total: u64,
}

fn instant(at: chrono::DateTime<chrono::Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn event_row(event: StoredEvent) -> LogRow {
    LogRow {
        id: event.id.to_string(),
        at: instant(event.at),
        severity: Some(event.severity.as_str().to_owned()),
        source: event.source,
        what: event.code,
        message: event.message,
    }
}

fn audit_row(entry: AuditEntry) -> LogRow {
    let target = if entry.redacted {
        "(not shown to you)".to_owned()
    } else {
        format!("{} {}", entry.target_kind, entry.target)
    };
    LogRow {
        id: entry.id.to_string(),
        at: instant(entry.at),
        severity: None,
        source: entry.source,
        what: entry.action,
        message: format!("{}: {target}", entry.actor_name),
    }
}

/// Refused when `given`, a filter of the other log, was given.
fn only_of(log: Log, field: &'static str, given: bool) -> Result<()> {
    if given {
        return Err(Error::invalid(
            field,
            format!("the {} log has none", log.as_str()),
        ));
    }
    Ok(())
}

struct LogList;

#[async_trait]
impl Tool<AppContext, Invoker> for LogList {
    type Input = LogInput;
    type Output = LogPage;
    type Plan = LogPage;

    fn definition(&self) -> &'static Definition {
        &LOG_LIST_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: LogInput) -> Result<LogPage> {
        let log = Log::named(input.log.as_deref())?;
        let limit = input.limit.unwrap_or(DEFAULT_RECORDS).clamp(1, MAX_RECORDS);
        let offset = input.offset.unwrap_or(0);
        let (records, total) = match log {
            Log::Application => {
                only_of(log, "action", input.action.is_some())?;
                let severity = match &input.severity {
                    None => None,
                    Some(name) => Some(Severity::parse(name).ok_or_else(|| {
                        Error::invalid("severity", "it is info, warning or error")
                    })?),
                };
                let page = site
                    .application_log(&EventQuery {
                        severity,
                        source: input.source,
                        text: input.search,
                        limit,
                        offset,
                        ..EventQuery::default()
                    })
                    .await?;
                (page.items.into_iter().map(event_row).collect(), page.total)
            }
            Log::Audit => {
                only_of(log, "severity", input.severity.is_some())?;
                let source = match &input.source {
                    None => None,
                    Some(name) => Some(
                        Source::ALL
                            .into_iter()
                            .find(|source| source.as_str() == name)
                            .ok_or_else(|| {
                                Error::invalid(
                                    "source",
                                    format!(
                                        "it is one of {}",
                                        Source::ALL.map(Source::as_str).join(", ")
                                    ),
                                )
                            })?,
                    ),
                };
                let page = site
                    .audit_page(&AuditQuery {
                        action: input.action,
                        source,
                        search: input.search,
                        limit,
                        offset,
                    })
                    .await?;
                (
                    page.entries.into_iter().map(audit_row).collect(),
                    page.total,
                )
            }
        };
        Ok(LogPage {
            log: log.as_str().to_owned(),
            records,
            total,
        })
    }

    async fn commit(&self, _: &Writes<'_>, page: LogPage) -> Result<LogPage> {
        Ok(page)
    }

    fn text(&self, output: &LogPage) -> Vec<String> {
        output
            .records
            .iter()
            .map(|record| {
                let severity = record
                    .severity
                    .as_ref()
                    .map(|severity| format!("{severity} "))
                    .unwrap_or_default();
                format!(
                    "{} {} {severity}{} {} {}",
                    record.id, record.at, record.source, record.what, record.message
                )
            })
            .chain([format!("{} of {}", output.records.len(), output.total)])
            .collect()
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct LogId {
    /// The record's id, as `log.list` gives it.
    id: String,
    /// Which log: application (unless given) or audit.
    log: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct LogRecord {
    log: String,
    /// Everything recorded, each part as the log keeps it.
    record: Value,
}

struct LogShow;

#[async_trait]
impl Tool<AppContext, Invoker> for LogShow {
    type Input = LogId;
    type Output = LogRecord;
    type Plan = LogRecord;

    fn definition(&self) -> &'static Definition {
        &LOG_SHOW_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: LogId) -> Result<LogRecord> {
        let log = Log::named(input.log.as_deref())?;
        let id = Uuid::parse_str(input.id.trim())
            .map_err(|_| Error::invalid("id", "it is not the id of a record"))?;
        let record = match log {
            Log::Application => json!(site.application_record(id).await?),
            Log::Audit => json!(site.audit_record(id).await?),
        };
        Ok(LogRecord {
            log: log.as_str().to_owned(),
            record,
        })
    }

    async fn commit(&self, _: &Writes<'_>, record: LogRecord) -> Result<LogRecord> {
        Ok(record)
    }

    fn text(&self, output: &LogRecord) -> Vec<String> {
        output
            .record
            .as_object()
            .map(|members| {
                members
                    .iter()
                    .filter(|(_, value)| !value.is_null())
                    .map(|(name, value)| match value {
                        Value::String(text) => format!("{name}: {text}"),
                        other => format!("{name}: {other}"),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------------------
// jobs.run_due
// ---------------------------------------------------------------------------------------

/// Why due jobs are run from the command line only.
const RUNS_LONG: &str = "it runs until the due jobs have ended, however long, in the process that was asked: the operator's own";

const JOBS_RUN_DUE_TOOL: Definition = Definition {
    name: "jobs.run_due",
    summary: "Fire the schedules that are due and run the jobs that are due, one after another, then stop (for a site without a running worker).",
    permissions: &[JOBS_ADMINISTER],
    authority: false,
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::JOB_RUN_DUE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape::words(&["jobs", "run-due"]),
    not_on: &[(Front::Api, RUNS_LONG), (Front::Agent, RUNS_LONG)],
};

/// Jobs run at most unless asked.
const DEFAULT_JOBS: u64 = 1000;

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RunDueInput {
    /// Run at most this many jobs (1000 unless given).
    limit: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RanDue {
    /// Schedules fired.
    schedules: u64,
    succeeded: u64,
    /// Jobs that failed and are tried again later.
    again_later: u64,
    /// Jobs that failed for good, or were cancelled.
    ended: u64,
    /// Whether it stopped at the limit, with jobs that may still be due.
    more: bool,
}

struct JobsRunDue;

#[async_trait]
impl Tool<AppContext, Invoker> for JobsRunDue {
    type Input = RunDueInput;
    type Output = RanDue;
    type Plan = u64;

    fn definition(&self) -> &'static Definition {
        &JOBS_RUN_DUE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: RunDueInput) -> Result<u64> {
        site.require(JOBS_ADMINISTER).await?;
        Ok(input.limit.unwrap_or(DEFAULT_JOBS).max(1))
    }

    async fn commit(&self, site: &Writes<'_>, limit: u64) -> Result<RanDue> {
        let report = site.run_due_jobs(limit).await?;
        Ok(RanDue {
            schedules: report.schedules,
            succeeded: report.succeeded,
            again_later: report.again_later,
            ended: report.ended,
            more: report.more,
        })
    }

    fn text(&self, output: &RanDue) -> Vec<String> {
        let mut lines = vec![
            format!("Schedules fired: {}", output.schedules),
            format!(
                "Jobs: {} succeeded, {} to be tried again, {} failed or cancelled",
                output.succeeded, output.again_later, output.ended
            ),
        ];
        if output.more {
            lines.push("Stopped at the limit: more may be due.".to_owned());
        }
        lines
    }
}

// ---------------------------------------------------------------------------------------
// media.flush_renditions, media.build_renditions
// ---------------------------------------------------------------------------------------

const MEDIA_FLUSH_TOOL: Definition = Definition {
    name: "media.flush_renditions",
    summary: "Remove the made renditions of images (each is made again when a page shows it).",
    permissions: &[MEDIA_ADMINISTER],
    authority: false,
    effect: Effect::Write,
    idempotent: true,
    audit: Some(actions::MEDIA_RENDITIONS_FLUSH.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape::words(&["media", "renditions", "flush"]),
    not_on: &[],
};

const MEDIA_BUILD_TOOL: Definition = Definition {
    name: "media.build_renditions",
    summary: "Queue the making of the renditions images do not have yet, as background jobs (one that waits already is not queued again).",
    audit: Some(actions::MEDIA_RENDITIONS_BUILD.name()),
    cli: CliShape::words(&["media", "renditions", "build"]),
    ..MEDIA_FLUSH_TOOL
};

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RenditionInput {
    /// Only this rendition, by its name in the settings (every one unless given).
    rendition: Option<String>,
}

pub(super) struct RenditionPlan {
    rendition: Option<String>,
    images: u64,
    count: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Flushed {
    rendition: Option<String>,
    /// How many were (in a dry run: would be) removed.
    removed: u64,
    /// Whether it was only a dry run: nothing was removed.
    dry_run: bool,
}

struct RenditionsFlush;

#[async_trait]
impl Tool<AppContext, Invoker> for RenditionsFlush {
    type Input = RenditionInput;
    type Output = Flushed;
    type Plan = RenditionPlan;

    fn definition(&self) -> &'static Definition {
        &MEDIA_FLUSH_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: RenditionInput) -> Result<RenditionPlan> {
        site.require(MEDIA_ADMINISTER).await?;
        Ok(RenditionPlan {
            images: 0,
            count: site.renditions_made(input.rendition.as_deref()).await?,
            rendition: input.rendition,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: RenditionPlan) -> Result<Flushed> {
        Ok(Flushed {
            removed: site.flush_renditions(plan.rendition.as_deref()).await?,
            rendition: plan.rendition,
            dry_run: false,
        })
    }

    fn text(&self, output: &Flushed) -> Vec<String> {
        let verb = if output.dry_run {
            "would be removed"
        } else {
            "removed"
        };
        said(
            vec![format!("{} renditions {verb}", output.removed)],
            output.dry_run,
        )
    }
}

impl Preview<AppContext, Invoker> for RenditionsFlush {
    fn preview(&self, plan: &RenditionPlan) -> Flushed {
        Flushed {
            rendition: plan.rendition.clone(),
            removed: plan.count,
            dry_run: true,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Built {
    rendition: Option<String>,
    /// How many images the library has.
    images: u64,
    /// How many renditions were queued: those that waited already are not. In a dry run: how
    /// many are not made yet, those that wait already included.
    queued: u64,
    /// Whether it was only a dry run: nothing was queued.
    dry_run: bool,
}

struct RenditionsBuild;

#[async_trait]
impl Tool<AppContext, Invoker> for RenditionsBuild {
    type Input = RenditionInput;
    type Output = Built;
    type Plan = RenditionPlan;

    fn definition(&self) -> &'static Definition {
        &MEDIA_BUILD_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: RenditionInput) -> Result<RenditionPlan> {
        site.require(MEDIA_ADMINISTER).await?;
        let missing = site.renditions_missing(input.rendition.as_deref()).await?;
        Ok(RenditionPlan {
            rendition: input.rendition,
            images: missing.images,
            count: missing.renditions,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: RenditionPlan) -> Result<Built> {
        let built = site.build_renditions(plan.rendition.as_deref()).await?;
        Ok(Built {
            rendition: plan.rendition,
            images: built.images,
            queued: built.renditions,
            dry_run: false,
        })
    }

    fn text(&self, output: &Built) -> Vec<String> {
        let verb = if output.dry_run {
            "would be queued"
        } else {
            "queued"
        };
        said(
            vec![format!(
                "{} renditions of {} images {verb}",
                output.queued, output.images
            )],
            output.dry_run,
        )
    }
}

impl Preview<AppContext, Invoker> for RenditionsBuild {
    fn preview(&self, plan: &RenditionPlan) -> Built {
        Built {
            rendition: plan.rendition.clone(),
            images: plan.images,
            queued: plan.count,
            dry_run: true,
        }
    }
}
