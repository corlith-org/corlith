//! The tools an operator runs a site with (ARCHITECTURE "Maintenance and deploys"): maintenance
//! mode, the health check, reading, comparing and changing configuration, the cache, and deploys.

use std::collections::BTreeMap;

use async_trait::async_trait;
use corlith_core::{Error, Result};
use corlith_tools::{CliShape, Definition, Effect, Files, Front, Preview, Ran, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::defs::{CONFIG_ADMINISTER, Imported, Nothing, SITE_STATUS, import_text, imported};
use super::{Invoker, Reads, Tools, Writes};
use crate::config_transfer::{
    ChangedValue, Difference, DocumentDifference, Documents, Edit, EditChange, value_at,
};
use crate::context::AppContext;
use crate::deploy::{self, Done, How, Phase, SITE_DEPLOY, State, StepState, StepStatus};
use crate::doctor::{Check, Outcome};
use crate::governance::{CACHE_ADMINISTER, ImportScope, actions};
use crate::maintenance::{DEFAULT_RETRY_AFTER, Maintenance, SITE_MAINTENANCE};

pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry
        .with(MaintenanceOn)?
        .with(MaintenanceOff)?
        .with(MaintenanceStatus)?
        .with(Doctor)?
        .with(ConfigCompare { values: false })?
        .with(ConfigCompare { values: true })?
        .with(ConfigGet)?
        .with_preview(ConfigSet)?
        .with_preview(ConfigDelete)?
        .with(CacheInvalidate)?
        .with(CacheBins)?
        .with(CacheWarm)?
        .with(DeployRun)?
        .with(DeployStatus)?
        .with(DeployMark)
}

// ---------------------------------------------------------------------------------------
// maintenance.on, maintenance.off, maintenance.status
// ---------------------------------------------------------------------------------------

const MAINTENANCE_ON_TOOL: Definition = Definition {
    name: "maintenance.on",
    summary: "Turn maintenance mode on: everyone but the signed-in accounts that may use the site during it gets “503 Service Unavailable”.",
    permissions: &[SITE_MAINTENANCE],
    authority: true,
    effect: Effect::Write,
    idempotent: true,
    audit: Some(actions::MAINTENANCE_SET.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape::words(&["maintenance", "on"]),
    not_on: &[],
};

const MAINTENANCE_OFF_TOOL: Definition = Definition {
    name: "maintenance.off",
    summary: "Turn maintenance mode off, whoever turned it on (a deploy's too).",
    cli: CliShape::words(&["maintenance", "off"]),
    ..MAINTENANCE_ON_TOOL
};

const MAINTENANCE_STATUS_TOOL: Definition = Definition {
    name: "maintenance.status",
    summary: "Whether the site is in maintenance mode, and since when.",
    permissions: &[SITE_STATUS],
    authority: false,
    effect: Effect::Read,
    audit: None,
    cli: CliShape::words(&["maintenance", "status"]),
    ..MAINTENANCE_ON_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToTurnOn {
    /// When visitors and programs are told to come back, in seconds (300 when not given; at most
    /// a day).
    #[serde(default)]
    retry_after: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct MaintenanceState {
    /// Whether the site is in maintenance mode.
    on: bool,
    /// Since when (RFC 3339, UTC); none too when it is on and what is stored of it cannot be
    /// read.
    since: Option<String>,
    /// What `Retry-After` says, in seconds.
    retry_after: Option<u32>,
    /// Whether a deploy turned it on, which turns it off when it ends well.
    by_deploy: bool,
}

impl From<Option<Maintenance>> for MaintenanceState {
    fn from(state: Option<Maintenance>) -> Self {
        Self {
            on: state.is_some(),
            by_deploy: state.as_ref().is_some_and(|state| state.deploy.is_some()),
            retry_after: state.as_ref().map(|state| state.retry_after),
            since: state.and_then(|state| state.since),
        }
    }
}

fn maintenance_text(output: &MaintenanceState) -> Vec<String> {
    if !output.on {
        return vec!["Maintenance mode is off.".to_owned()];
    }
    vec![format!(
        "Maintenance mode is on {}{}; visitors are told to come back in {} seconds.",
        output.since.as_ref().map_or_else(
            || "(what is stored of it cannot be read)".to_owned(),
            |since| format!("since {since}")
        ),
        if output.by_deploy {
            ", turned on by a deploy"
        } else {
            ""
        },
        output.retry_after.unwrap_or(DEFAULT_RETRY_AFTER)
    )]
}

struct MaintenanceOn;

#[async_trait]
impl Tool<AppContext, Invoker> for MaintenanceOn {
    type Input = ToTurnOn;
    type Output = MaintenanceState;
    type Plan = u32;

    fn definition(&self) -> &'static Definition {
        &MAINTENANCE_ON_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ToTurnOn) -> Result<u32> {
        site.require(SITE_MAINTENANCE).await?;
        Ok(input.retry_after.unwrap_or(DEFAULT_RETRY_AFTER))
    }

    async fn commit(&self, site: &Writes<'_>, retry_after: u32) -> Result<MaintenanceState> {
        Ok(Some(site.turn_maintenance_on(retry_after).await?).into())
    }

    fn text(&self, output: &MaintenanceState) -> Vec<String> {
        maintenance_text(output)
    }
}

struct MaintenanceOff;

#[async_trait]
impl Tool<AppContext, Invoker> for MaintenanceOff {
    type Input = Nothing;
    type Output = MaintenanceState;
    type Plan = ();

    fn definition(&self) -> &'static Definition {
        &MAINTENANCE_OFF_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<()> {
        site.require(SITE_MAINTENANCE).await
    }

    async fn commit(&self, site: &Writes<'_>, (): ()) -> Result<MaintenanceState> {
        site.turn_maintenance_off().await?;
        Ok(None.into())
    }

    fn text(&self, output: &MaintenanceState) -> Vec<String> {
        maintenance_text(output)
    }
}

struct MaintenanceStatus;

#[async_trait]
impl Tool<AppContext, Invoker> for MaintenanceStatus {
    type Input = Nothing;
    type Output = MaintenanceState;
    type Plan = MaintenanceState;

    fn definition(&self) -> &'static Definition {
        &MAINTENANCE_STATUS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<MaintenanceState> {
        Ok(site.maintenance().await?.into())
    }

    async fn commit(&self, _: &Writes<'_>, state: MaintenanceState) -> Result<MaintenanceState> {
        Ok(state)
    }

    fn text(&self, output: &MaintenanceState) -> Vec<String> {
        maintenance_text(output)
    }
}

// ---------------------------------------------------------------------------------------
// site.doctor
// ---------------------------------------------------------------------------------------

/// The tool of `corlith doctor`.
pub const DOCTOR: &str = "site.doctor";

const DOCTOR_TOOL: Definition = Definition {
    name: DOCTOR,
    summary: "Check the site: pending migrations and one-time steps, plugins that do not run, standing warnings, storage, mail, cache, search, jobs and the keys the configuration names. The command exits with status 1 when it finds a problem.",
    permissions: &[SITE_STATUS],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("checks"),
        passes: Some("healthy"),
        ..CliShape::words(&["doctor"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToExamine {
    /// Count warnings as problems.
    #[serde(default)]
    strict: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Examined {
    /// Whether no problem was found (with `strict`: nor a warning).
    healthy: bool,
    checks: Vec<Check>,
}

impl Examined {
    fn of(checks: Vec<Check>, strict: bool) -> Self {
        let worst = if strict {
            Outcome::Warning
        } else {
            Outcome::Problem
        };
        Self {
            healthy: checks.iter().all(|check| check.outcome < worst),
            checks,
        }
    }

    fn text(&self) -> Vec<String> {
        self.checks
            .iter()
            .map(|check| {
                format!(
                    "{:<8} {}: {}",
                    check.outcome.as_str(),
                    check.check,
                    check.detail
                )
            })
            .collect()
    }
}

/// What the doctor says of a site whose application cannot be built for the other checks: the
/// same output, with only `check`, a problem.
pub fn doctor_stopped(check: Check) -> Result<Ran> {
    let examined = Examined::of(vec![check], false);
    Ok(Ran {
        text: examined.text(),
        output: serde_json::to_value(&examined).map_err(Error::internal)?,
    })
}

struct Doctor;

#[async_trait]
impl Tool<AppContext, Invoker> for Doctor {
    type Input = ToExamine;
    type Output = Examined;
    type Plan = Examined;

    fn definition(&self) -> &'static Definition {
        &DOCTOR_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ToExamine) -> Result<Examined> {
        Ok(Examined::of(site.examined().await, input.strict))
    }

    async fn commit(&self, _: &Writes<'_>, examined: Examined) -> Result<Examined> {
        Ok(examined)
    }

    fn text(&self, output: &Examined) -> Vec<String> {
        output.text()
    }
}

// ---------------------------------------------------------------------------------------
// config.status, config.diff, config.get, config.set, config.delete
// ---------------------------------------------------------------------------------------

const CONFIG_STATUS_TOOL: Definition = Definition {
    name: "config.status",
    summary: "Which configuration documents differ between exported files and the site (secrets are never compared).",
    permissions: &[CONFIG_ADMINISTER],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        files: Files::DirectoryIn("documents"),
        rows: Some("differences"),
        ..CliShape::words(&["config", "status"])
    },
    not_on: &[],
};

const CONFIG_DIFF_TOOL: Definition = Definition {
    name: "config.diff",
    summary: "What differs between exported configuration files and the site, value by value (secrets are never compared).",
    cli: CliShape {
        files: Files::DirectoryIn("documents"),
        rows: Some("differences"),
        ..CliShape::words(&["config", "diff"])
    },
    ..CONFIG_STATUS_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToCompare {
    /// The documents of the files, by name.
    documents: BTreeMap<String, Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Compared {
    /// Whether nothing differs (a secret both have is not compared, and does not count).
    same: bool,
    differences: Vec<DocumentDifference>,
}

struct ConfigCompare {
    /// Each value that differs too, not only the documents.
    values: bool,
}

fn one_line(value: Option<&Value>) -> String {
    value.map_or_else(|| "(none)".to_owned(), ToString::to_string)
}

fn difference_text(difference: Difference) -> &'static str {
    match difference {
        Difference::OnlyInFiles => "only in the files",
        Difference::OnlyOnSite => "only on the site",
        Difference::Changed => "changed",
        Difference::Secret => "a secret, not compared",
        Difference::NotImportable => "cannot be imported here by you",
    }
}

#[async_trait]
impl Tool<AppContext, Invoker> for ConfigCompare {
    type Input = ToCompare;
    type Output = Compared;
    type Plan = Compared;

    fn definition(&self) -> &'static Definition {
        if self.values {
            &CONFIG_DIFF_TOOL
        } else {
            &CONFIG_STATUS_TOOL
        }
    }

    async fn plan(&self, site: &Reads<'_>, input: ToCompare) -> Result<Compared> {
        let files = Documents::from_values(input.documents)?;
        let mut differences = site.compared_configuration(&files).await?;
        if !self.values {
            for document in &mut differences {
                document.values.clear();
            }
        }
        Ok(Compared {
            same: differences
                .iter()
                .all(|document| document.difference == Difference::Secret),
            differences,
        })
    }

    async fn commit(&self, _: &Writes<'_>, compared: Compared) -> Result<Compared> {
        Ok(compared)
    }

    fn text(&self, output: &Compared) -> Vec<String> {
        let mut lines = Vec::new();
        if output.same {
            lines.push("Nothing differs.".to_owned());
        }
        for document in &output.differences {
            lines.push(format!(
                "{}: {}",
                document.name,
                difference_text(document.difference)
            ));
            for ChangedValue { key, site, files } in &document.values {
                lines.push(format!(
                    "  {}: {} on the site, {} in the files",
                    if key.is_empty() { "(document)" } else { key },
                    one_line(site.as_ref()),
                    one_line(files.as_ref())
                ));
            }
        }
        lines
    }
}

const CONFIG_GET_TOOL: Definition = Definition {
    name: "config.get",
    summary: "One configuration document, or one value of it (a secret is never shown).",
    cli: CliShape {
        positional: &["name"],
        ..CliShape::words(&["config", "get"])
    },
    ..CONFIG_STATUS_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToGet {
    /// The document's name, such as `system.site`.
    name: String,
    /// One value of it: member names and list positions joined by dots, such as `a.0.b`.
    #[serde(default)]
    key: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Got {
    name: String,
    key: Option<String>,
    value: Value,
}

struct ConfigGet;

#[async_trait]
impl Tool<AppContext, Invoker> for ConfigGet {
    type Input = ToGet;
    type Output = Got;
    type Plan = Got;

    fn definition(&self) -> &'static Definition {
        &CONFIG_GET_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ToGet) -> Result<Got> {
        let document = site.configuration_document(&input.name).await?;
        let value = match &input.key {
            None => document,
            Some(key) => value_at(&document, key)?.clone(),
        };
        Ok(Got {
            name: input.name,
            key: input.key,
            value,
        })
    }

    async fn commit(&self, _: &Writes<'_>, got: Got) -> Result<Got> {
        Ok(got)
    }

    /// A text as it is, anything else as YAML, so that a script reads one value plainly.
    fn text(&self, output: &Got) -> Vec<String> {
        match &output.value {
            Value::String(text) => vec![text.clone()],
            value => serde_yaml_ng::to_string(value)
                .unwrap_or_else(|_| value.to_string())
                .lines()
                .map(str::to_owned)
                .collect(),
        }
    }
}

const CONFIG_SET_TOOL: Definition = Definition {
    name: "config.set",
    summary: "Store one configuration document, or one value of it, through every check of an import. Never a secret.",
    permissions: &[CONFIG_ADMINISTER],
    authority: true,
    effect: Effect::Destructive,
    idempotent: true,
    audit: Some(actions::CONFIG_IMPORT.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["name", "value"],
        ..CliShape::words(&["config", "set"])
    },
    not_on: &[],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToSet {
    /// The document's name, such as `system.site`.
    name: String,
    /// The value to store (on the command line: YAML, so `true` is a boolean and `"true"` text).
    value: Value,
    /// Change only this value of the document: member names and list positions joined by dots,
    /// such as `a.0.b`. What holds it must be there.
    #[serde(default)]
    key: Option<String>,
}

struct ConfigSet;

/// A change of one document, and what its preview said.
pub(super) struct EditPlan {
    documents: Documents,
    scope: ImportScope,
    would: Imported,
}

async fn plan_edit(site: &Reads<'_>, name: String, change: EditChange) -> Result<EditPlan> {
    let scope = ImportScope::Edit(Edit { name, change });
    let documents = Documents::default();
    let summary = site.preview_import(documents.clone(), &scope).await?;
    Ok(EditPlan {
        documents,
        scope,
        would: imported(summary, true),
    })
}

async fn commit_edit(site: &Writes<'_>, plan: EditPlan) -> Result<Imported> {
    let summary = site
        .import_configuration(plan.documents, &plan.scope)
        .await?;
    Ok(imported(summary, false))
}

#[async_trait]
impl Tool<AppContext, Invoker> for ConfigSet {
    type Input = ToSet;
    type Output = Imported;
    type Plan = EditPlan;

    fn definition(&self) -> &'static Definition {
        &CONFIG_SET_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ToSet) -> Result<EditPlan> {
        let change = match input.key {
            None => EditChange::Set(input.value),
            Some(key) => EditChange::SetAt(key, input.value),
        };
        plan_edit(site, input.name, change).await
    }

    async fn commit(&self, site: &Writes<'_>, plan: EditPlan) -> Result<Imported> {
        commit_edit(site, plan).await
    }

    fn text(&self, output: &Imported) -> Vec<String> {
        import_text(output)
    }
}

impl Preview<AppContext, Invoker> for ConfigSet {
    fn preview(&self, plan: &EditPlan) -> Imported {
        plan.would.clone()
    }
}

const CONFIG_DELETE_TOOL: Definition = Definition {
    name: "config.delete",
    summary: "Delete one configuration document, or one value of it, through every check of an import.",
    idempotent: false,
    cli: CliShape {
        positional: &["name"],
        ..CliShape::words(&["config", "delete"])
    },
    ..CONFIG_SET_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToDelete {
    /// The document's name, such as `listing.news`.
    name: String,
    /// Remove only this value of the document: member names and list positions joined by dots.
    #[serde(default)]
    key: Option<String>,
}

struct ConfigDelete;

#[async_trait]
impl Tool<AppContext, Invoker> for ConfigDelete {
    type Input = ToDelete;
    type Output = Imported;
    type Plan = EditPlan;

    fn definition(&self) -> &'static Definition {
        &CONFIG_DELETE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ToDelete) -> Result<EditPlan> {
        let change = input.key.map_or(EditChange::Delete, EditChange::DeleteAt);
        plan_edit(site, input.name, change).await
    }

    async fn commit(&self, site: &Writes<'_>, plan: EditPlan) -> Result<Imported> {
        commit_edit(site, plan).await
    }

    fn text(&self, output: &Imported) -> Vec<String> {
        import_text(output)
    }
}

impl Preview<AppContext, Invoker> for ConfigDelete {
    fn preview(&self, plan: &EditPlan) -> Imported {
        plan.would.clone()
    }
}

// ---------------------------------------------------------------------------------------
// cache.invalidate, cache.bins, cache.warm
// ---------------------------------------------------------------------------------------

const CACHE_INVALIDATE_TOOL: Definition = Definition {
    name: "cache.invalidate",
    summary: "Forget what is cached under the tags given, on every instance.",
    permissions: &[CACHE_ADMINISTER],
    authority: false,
    effect: Effect::Write,
    idempotent: true,
    audit: Some(actions::CACHE_INVALIDATE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        renamed: &[("tags", "tag")],
        ..CliShape::words(&["cache", "invalidate"])
    },
    not_on: &[],
};

/// The most tags one call takes.
const MAX_TAGS: usize = 100;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToInvalidate {
    /// A tag (on the command line, repeat the option), such as `entity:content:<id>` or
    /// `config:system.site`. At least one, at most 100.
    tags: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Invalidated {
    tags: Vec<String>,
}

struct CacheInvalidate;

#[async_trait]
impl Tool<AppContext, Invoker> for CacheInvalidate {
    type Input = ToInvalidate;
    type Output = Invalidated;
    type Plan = Vec<corlith_cache::Tag>;

    fn definition(&self) -> &'static Definition {
        &CACHE_INVALIDATE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ToInvalidate) -> Result<Vec<corlith_cache::Tag>> {
        site.require(CACHE_ADMINISTER).await?;
        if input.tags.is_empty() || input.tags.len() > MAX_TAGS {
            return Err(Error::invalid(
                "tags",
                format!("give between 1 and {MAX_TAGS} tags"),
            ));
        }
        input
            .tags
            .into_iter()
            .map(corlith_cache::Tag::new)
            .collect()
    }

    async fn commit(
        &self,
        site: &Writes<'_>,
        tags: Vec<corlith_cache::Tag>,
    ) -> Result<Invalidated> {
        site.invalidate_tags(&tags).await?;
        Ok(Invalidated {
            tags: tags.iter().map(ToString::to_string).collect(),
        })
    }

    fn text(&self, output: &Invalidated) -> Vec<String> {
        vec![format!("Invalidated {}.", output.tags.join(", "))]
    }
}

const CACHE_BINS_TOOL: Definition = Definition {
    name: "cache.bins",
    summary: "The bins of the cache with how many entries and bytes each holds (the memory tier: of the process that answers).",
    effect: Effect::Read,
    audit: None,
    cli: CliShape {
        rows: Some("bins"),
        ..CliShape::words(&["cache", "bins"])
    },
    ..CACHE_INVALIDATE_TOOL
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct BinRow {
    /// `memory` (this process) or `database` (shared by every instance).
    tier: String,
    bin: String,
    entries: u64,
    bytes: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Bins {
    bins: Vec<BinRow>,
}

struct CacheBins;

#[async_trait]
impl Tool<AppContext, Invoker> for CacheBins {
    type Input = Nothing;
    type Output = Bins;
    type Plan = Bins;

    fn definition(&self) -> &'static Definition {
        &CACHE_BINS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<Bins> {
        Ok(Bins {
            bins: site
                .cache_usage()
                .await?
                .into_iter()
                .map(|bin| BinRow {
                    tier: bin.tier.as_str().to_owned(),
                    bin: bin.bin,
                    entries: bin.entries,
                    bytes: bin.bytes,
                })
                .collect(),
        })
    }

    async fn commit(&self, _: &Writes<'_>, bins: Bins) -> Result<Bins> {
        Ok(bins)
    }

    fn text(&self, output: &Bins) -> Vec<String> {
        if output.bins.is_empty() {
            return vec!["Nothing is cached.".to_owned()];
        }
        output
            .bins
            .iter()
            .map(|bin| {
                format!(
                    "{} {}: {} entries, {} bytes",
                    bin.tier, bin.bin, bin.entries, bin.bytes
                )
            })
            .collect()
    }
}

const CACHE_WARM_TOOL: Definition = Definition {
    name: "cache.warm",
    summary: "Render the front page and the newest items for visitors into the cache, in every language (what is cached already stays).",
    audit: Some(actions::CACHE_WARM.name()),
    cli: CliShape::words(&["cache", "warm"]),
    ..CACHE_INVALIDATE_TOOL
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct WarmedPages {
    /// Pages that are cached now.
    pages: u64,
    /// What could not be warmed.
    problems: Vec<String>,
}

struct CacheWarm;

#[async_trait]
impl Tool<AppContext, Invoker> for CacheWarm {
    type Input = Nothing;
    type Output = WarmedPages;
    type Plan = ();

    fn definition(&self) -> &'static Definition {
        &CACHE_WARM_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<()> {
        site.require(CACHE_ADMINISTER).await
    }

    async fn commit(&self, site: &Writes<'_>, (): ()) -> Result<WarmedPages> {
        let warmed = site.warm_caches().await?;
        Ok(WarmedPages {
            pages: warmed.pages,
            problems: warmed.problems,
        })
    }

    fn text(&self, output: &WarmedPages) -> Vec<String> {
        let mut lines = vec![format!("Warmed {} pages.", output.pages)];
        lines.extend(
            output
                .problems
                .iter()
                .map(|problem| format!("Not warmed: {problem}")),
        );
        lines
    }
}

// ---------------------------------------------------------------------------------------
// deploy.run, deploy.status, deploy.mark
// ---------------------------------------------------------------------------------------

/// The tool of `corlith deploy`.
pub const DEPLOY_RUN: &str = "deploy.run";

const BEFORE_THE_SITE_STARTS: &str = "a deploy begins before the application is started, with the files of the new version: the site's operator runs it on the server";

const DEPLOY_RUN_TOOL: Definition = Definition {
    name: DEPLOY_RUN,
    summary: "Bring the site up to date, in this order: maintenance on, database migrations, the configuration in DIR (if given), one-time steps, caches cleared and warmed, maintenance off. When a step fails it stops there and maintenance stays on.",
    permissions: &[SITE_DEPLOY],
    authority: true,
    effect: Effect::Destructive,
    idempotent: true,
    audit: Some(actions::DEPLOY_RUN.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        files: Files::DirectoryIn("documents"),
        ..CliShape::words(&["deploy"])
    },
    not_on: &[
        (Front::Api, BEFORE_THE_SITE_STARTS),
        (Front::Agent, BEFORE_THE_SITE_STARTS),
    ],
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToDeploy {
    /// The configuration documents to import, by name: the site is made to hold exactly these.
    #[serde(default)]
    documents: Option<BTreeMap<String, Value>>,
    /// Leave maintenance mode on at the end (for `corlith maintenance off` once the servers run
    /// the new version).
    #[serde(default)]
    keep_maintenance: bool,
    /// When visitors are told to come back meanwhile, in seconds (300 when not given).
    #[serde(default)]
    retry_after: Option<u32>,
    /// Begin although another deploy is recorded as running: only when it was killed.
    #[serde(default)]
    take_over: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Deployed {
    /// The deploy's id, which its audit records carry.
    run: String,
    /// What each step did, in order.
    done: Vec<Done>,
    /// Whether the site is still in maintenance mode.
    maintenance: bool,
    /// What did not stop the deploy but should be looked at.
    warnings: Vec<String>,
}

struct DeployRun;

#[async_trait]
impl Tool<AppContext, Invoker> for DeployRun {
    type Input = ToDeploy;
    type Output = Deployed;
    type Plan = deploy::Options;

    fn definition(&self) -> &'static Definition {
        &DEPLOY_RUN_TOOL
    }

    async fn plan(&self, _: &Reads<'_>, input: ToDeploy) -> Result<deploy::Options> {
        Ok(deploy::Options {
            documents: input.documents.map(Documents::from_values).transpose()?,
            keep_maintenance: input.keep_maintenance,
            retry_after: input.retry_after.unwrap_or(DEFAULT_RETRY_AFTER),
            take_over: input.take_over,
        })
    }

    async fn commit(&self, site: &Writes<'_>, options: deploy::Options) -> Result<Deployed> {
        let report = site.deploy(options).await?;
        Ok(Deployed {
            run: report.run,
            done: report.done,
            maintenance: report.maintenance,
            warnings: report.warnings,
        })
    }

    fn text(&self, output: &Deployed) -> Vec<String> {
        let mut lines: Vec<String> = output
            .done
            .iter()
            .map(|done| format!("{}: {}", done.step.label(), done.detail))
            .collect();
        lines.extend(
            output
                .warnings
                .iter()
                .map(|warning| format!("Warning: {warning}")),
        );
        lines.push(
            if output.maintenance {
                "Deployed. The site is still in maintenance: `corlith maintenance off` ends it."
            } else {
                "Deployed."
            }
            .to_owned(),
        );
        lines
    }
}

const DEPLOY_STATUS_TOOL: Definition = Definition {
    name: "deploy.status",
    summary: "The last deploy, and the one-time steps with whether each is waiting or done.",
    permissions: &[SITE_STATUS],
    authority: false,
    effect: Effect::Read,
    audit: None,
    cli: CliShape {
        rows: Some("steps"),
        ..CliShape::words(&["deploy", "status"])
    },
    not_on: &[],
    ..DEPLOY_RUN_TOOL
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct LastDeploy {
    run: String,
    started_at: String,
    ended_at: Option<String>,
    state: State,
    /// Where it stopped, for a failed one.
    stopped_at: Option<Phase>,
    /// The kind of the failure.
    error: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct DeployState {
    last: Option<LastDeploy>,
    /// Every one-time step, in the order they run.
    steps: Vec<StepStatus>,
}

struct DeployStatus;

#[async_trait]
impl Tool<AppContext, Invoker> for DeployStatus {
    type Input = Nothing;
    type Output = DeployState;
    type Plan = DeployState;

    fn definition(&self) -> &'static Definition {
        &DEPLOY_STATUS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<DeployState> {
        Ok(DeployState {
            last: site.last_deploy().await?.map(|last| LastDeploy {
                stopped_at: (last.state == State::Failed).then_some(last.phase),
                run: last.run,
                started_at: last.started_at,
                ended_at: last.ended_at,
                state: last.state,
                error: last.error,
            }),
            steps: site.deploy_steps().await?,
        })
    }

    async fn commit(&self, _: &Writes<'_>, state: DeployState) -> Result<DeployState> {
        Ok(state)
    }

    fn text(&self, output: &DeployState) -> Vec<String> {
        let mut lines = vec![match &output.last {
            None => "No deploy yet.".to_owned(),
            Some(last) => match (last.state, last.stopped_at) {
                (State::Running, _) => {
                    format!("A deploy that began at {} has not ended.", last.started_at)
                }
                (State::Failed, Some(phase)) => format!(
                    "The last deploy (begun {}) stopped at the step “{}”.",
                    last.started_at,
                    phase.label()
                ),
                _ => format!("The last deploy began at {} and is done.", last.started_at),
            },
        }];
        lines.extend(output.steps.iter().map(|step| {
            let state = match (step.state, step.how) {
                (StepState::Waiting, _) => "waiting",
                (StepState::NotNeeded, _) => "not needed",
                (StepState::Done, Some(How::Marked)) => "marked as done",
                (StepState::Done, Some(How::Installed)) => "not needed (installed after it)",
                (StepState::Done, _) => "done",
            };
            format!("{}: {state}. {}", step.name, step.summary)
        }));
        lines
    }
}

const DEPLOY_MARK_TOOL: Definition = Definition {
    name: "deploy.mark",
    summary: "Record a one-time step as done without running it, or with `undo` as to be done again by the next deploy.",
    effect: Effect::Write,
    audit: Some(actions::DEPLOY_STEP.name()),
    cli: CliShape {
        positional: &["step"],
        ..CliShape::words(&["deploy", "mark"])
    },
    not_on: &[],
    ..DEPLOY_RUN_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToMark {
    /// The step's name, as `deploy status` lists it.
    step: String,
    /// The next deploy does it again.
    #[serde(default)]
    undo: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Marked {
    step: String,
    /// Whether it is recorded as done now.
    done: bool,
    /// Whether that is a change.
    changed: bool,
}

struct DeployMark;

#[async_trait]
impl Tool<AppContext, Invoker> for DeployMark {
    type Input = ToMark;
    type Output = Marked;
    type Plan = ToMark;

    fn definition(&self) -> &'static Definition {
        &DEPLOY_MARK_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ToMark) -> Result<ToMark> {
        site.require(SITE_DEPLOY).await?;
        if !site.knows_deploy_step(&input.step) {
            return Err(Error::not_found(format!("one-time step `{}`", input.step)));
        }
        Ok(input)
    }

    async fn commit(&self, site: &Writes<'_>, input: ToMark) -> Result<Marked> {
        let changed = site.mark_deploy_step(&input.step, !input.undo).await?;
        Ok(Marked {
            step: input.step,
            done: !input.undo,
            changed,
        })
    }

    fn text(&self, output: &Marked) -> Vec<String> {
        vec![format!(
            "{} {} {}.",
            output.step,
            if output.changed {
                "is now recorded as"
            } else {
                "was already recorded as"
            },
            if output.done { "done" } else { "to be done" }
        )]
    }
}
