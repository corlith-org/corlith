//! **The site's health, checked at once** (`corlith doctor`, the tool `site.doctor`): what an
//! operator would otherwise look for in several places. Every check only reads, and one that
//! cannot be made is itself a problem, never an error that hides the others. The command builds
//! the application for them, which is more than a look: it applies migrations and installs
//! modules, so when either waits the command says that alone and builds nothing
//! ([`crate::AppBuilder::waiting`]); what else starting a site does, it does here as well
//! (follow-ups left to do are carried out, grants no role may hold are revoked).
//!
//! A **problem** needs doing something about: the site, or a part of it, does not work or is not
//! up to date. A **warning** is worth knowing. A script goes by the tool's `healthy`, which the
//! command turns into its exit status.

use std::collections::BTreeSet;

use corlith_core::Result;
use corlith_core::settings::ModelUser;
use serde::{Deserialize, Serialize};

use crate::context::AppContext;
use crate::deploy::{self, State, StepState};

/// How a check came out.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok,
    Warning,
    Problem,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Problem => "problem",
        }
    }
}

/// How many keys [`keys_named`] names.
const MOST_NAMED: usize = 20;

/// One thing looked at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Check {
    /// What was looked at: `database`, `migrations`, `modules`, `deploy`, `maintenance`, `warnings`,
    /// `plugins`, `storage`, `mail`, `models`, `cache`,
    /// `search`, `jobs`, `backups` or `keys`.
    pub check: String,
    pub outcome: Outcome,
    /// What was found.
    pub detail: String,
}

impl Check {
    pub fn new(check: &str, outcome: Outcome, detail: impl Into<String>) -> Self {
        Self {
            check: check.to_owned(),
            outcome,
            detail: detail.into(),
        }
    }
}

/// `found`, or that `check` could not be made.
fn made(check: &str, found: Result<Vec<Check>>, into: &mut Vec<Check>) {
    match found {
        Ok(found) => into.extend(found),
        Err(error) => {
            tracing::warn!(check, %error, "a health check could not be made");
            into.push(Check::new(
                check,
                Outcome::Problem,
                format!("could not be checked: {error}"),
            ));
        }
    }
}

/// Every check, in a fixed order.
pub async fn examine(ctx: &AppContext) -> Vec<Check> {
    let mut checks = Vec::new();
    made("database", database(ctx).await, &mut checks);
    made("migrations", migrations(ctx).await, &mut checks);
    made("deploy", deploys(ctx).await, &mut checks);
    made("maintenance", maintenance(ctx).await, &mut checks);
    warnings(ctx, &mut checks).await;
    made("plugins", plugins(ctx).await, &mut checks);
    storage(ctx, &mut checks).await;
    mail(ctx, &mut checks);
    models(ctx, &mut checks);
    made("cache", cache(ctx).await, &mut checks);
    made("search", search(ctx).await, &mut checks);
    made("jobs", jobs(ctx).await, &mut checks);
    made("backups", backups(ctx).await, &mut checks);
    checks
}

/// The keys configuration names (a document and a key each) that name nothing whoever asked may
/// view. It says no more than that: an item they may not view may well have the key.
pub(crate) fn keys_named(found: Result<BTreeSet<(String, String)>>) -> Check {
    match found {
        Ok(unresolved) if unresolved.is_empty() => Check::new(
            "keys",
            Outcome::Ok,
            "every key the configuration names is an item's",
        ),
        Ok(unresolved) => {
            let named: Vec<String> = unresolved
                .iter()
                .take(MOST_NAMED)
                .map(|(document, key)| format!("`{key}` in `{document}`"))
                .collect();
            let more = unresolved.len().saturating_sub(MOST_NAMED);
            Check::new(
                "keys",
                Outcome::Warning,
                format!(
                    "configuration names by key what is not there, or what you may not see: {}{}",
                    named.join(", "),
                    if more == 0 {
                        String::new()
                    } else {
                        format!(" and {more} more")
                    }
                ),
            )
        }
        Err(error) => {
            tracing::warn!(%error, "the keys configuration names could not be checked");
            Check::new(
                "keys",
                Outcome::Problem,
                format!("could not be checked: {error}"),
            )
        }
    }
}

async fn database(ctx: &AppContext) -> Result<Vec<Check>> {
    ctx.db.ping().await?;
    Ok(vec![Check::new(
        "database",
        Outcome::Ok,
        format!("{} answers", ctx.db.backend().name()),
    )])
}

/// What to say when `pending` migrations wait.
pub fn migrations_waiting(pending: &[String]) -> Check {
    if pending.is_empty() {
        Check::new("migrations", Outcome::Ok, "none pending")
    } else {
        Check::new(
            "migrations",
            Outcome::Problem,
            format!(
                "{} pending ({}): run `corlith deploy`",
                pending.len(),
                pending.join(", ")
            ),
        )
    }
}

/// What to say when `modules` wait to be installed.
pub fn modules_waiting(modules: &[String]) -> Check {
    Check::new(
        "modules",
        Outcome::Problem,
        format!(
            "{} not installed yet ({}): run `corlith deploy`",
            modules.len(),
            modules.join(", ")
        ),
    )
}

async fn migrations(ctx: &AppContext) -> Result<Vec<Check>> {
    let pending = crate::app::pending(&ctx.db, &ctx.facts.migrations).await?;
    Ok(vec![migrations_waiting(&pending)])
}

async fn deploys(ctx: &AppContext) -> Result<Vec<Check>> {
    let mut checks = Vec::new();
    match deploy::last(ctx).await? {
        Some(last) if last.state == State::Failed => checks.push(Check::new(
            "deploy",
            Outcome::Problem,
            format!(
                "the last deploy (begun {}) stopped at the step \u{201c}{}\u{201d}: put it right and run \
                 `corlith deploy` again",
                last.started_at,
                last.phase.label()
            ),
        )),
        Some(last) if last.state == State::Running => checks.push(Check::new(
            "deploy",
            Outcome::Warning,
            format!("a deploy that began at {} has not ended", last.started_at),
        )),
        _ => {}
    }
    let waiting: Vec<String> = deploy::steps(ctx)
        .await?
        .into_iter()
        .filter(|step| step.state == StepState::Waiting)
        .map(|step| step.name)
        .collect();
    if !waiting.is_empty() {
        checks.push(Check::new(
            "deploy",
            Outcome::Problem,
            format!(
                "one-time steps are waiting ({}): run `corlith deploy`",
                waiting.join(", ")
            ),
        ));
    }
    if checks.is_empty() {
        checks.push(Check::new(
            "deploy",
            Outcome::Ok,
            "no one-time step is waiting",
        ));
    }
    Ok(checks)
}

async fn maintenance(ctx: &AppContext) -> Result<Vec<Check>> {
    Ok(vec![match crate::maintenance::stored(&ctx.kv).await? {
        None => Check::new("maintenance", Outcome::Ok, "off"),
        Some(state) => Check::new(
            "maintenance",
            Outcome::Warning,
            match state.since {
                Some(since) => format!("on since {since}: visitors are turned away"),
                None => "on (what is stored of it cannot be read): visitors are turned away; \
                         `corlith maintenance off` ends it"
                    .to_owned(),
            },
        ),
    }])
}

/// The warnings `/healthz` lists too.
async fn warnings(ctx: &AppContext, checks: &mut Vec<Check>) {
    let standing = crate::warnings::standing(ctx).await;
    if standing.is_empty() {
        checks.push(Check::new("warnings", Outcome::Ok, "none"));
    }
    checks.extend(
        standing
            .into_iter()
            .map(|warning| Check::new("warnings", Outcome::Warning, warning)),
    );
}

/// Plugins that should run and do not, or wait for someone: a requirement that is not met, a
/// review, an unreadable package.
async fn plugins(ctx: &AppContext) -> Result<Vec<Check>> {
    use corlith_plugin::PluginStatus;
    let installed = ctx.plugins.manager().list().await?;
    let mut checks = Vec::new();
    for plugin in &installed {
        let (outcome, what) = if plugin.status == PluginStatus::NeedsReview {
            (Outcome::Problem, "waits for a review")
        } else if plugin.status == PluginStatus::Enabled && plugin.suspended {
            (Outcome::Problem, "is suspended after repeated faults")
        } else if plugin.status == PluginStatus::Enabled && !plugin.active {
            (Outcome::Problem, "is enabled but does not run")
        } else if plugin.error.is_some() {
            (Outcome::Warning, "cannot be read")
        } else {
            continue;
        };
        let mut detail = format!("{} {} {what}", plugin.id, plugin.version);
        let reasons: Vec<&str> = plugin
            .error
            .iter()
            .chain(&plugin.review_reasons)
            .map(String::as_str)
            .collect();
        if !reasons.is_empty() {
            detail.push_str(&format!(": {}", reasons.join("; ")));
        }
        checks.push(Check::new("plugins", outcome, detail));
    }
    if checks.is_empty() {
        checks.push(Check::new(
            "plugins",
            Outcome::Ok,
            format!("{} installed", installed.len()),
        ));
    }
    Ok(checks)
}

/// Ask each configured storage for an object that is not there: it must say so.
async fn storage(ctx: &AppContext, checks: &mut Vec<Check>) {
    let settings = ctx.media.settings();
    let mut names = vec![&settings.public_backend];
    if settings.private_backend != settings.public_backend {
        names.push(&settings.private_backend);
    }
    for name in names {
        checks.push(match probe(ctx, name).await {
            Ok(()) => Check::new("storage", Outcome::Ok, format!("`{name}` answers")),
            Err(error) => Check::new(
                "storage",
                Outcome::Problem,
                format!("`{name}` does not answer as it should: {error}"),
            ),
        });
    }
}

async fn probe(ctx: &AppContext, name: &str) -> Result<()> {
    let key = corlith_media::StorageKey::original(uuid::Uuid::new_v4());
    ctx.media
        .media()
        .service
        .storages()
        .get(name)?
        .metadata(&key)
        .await?;
    Ok(())
}

fn mail(ctx: &AppContext, checks: &mut Vec<Check>) {
    checks.push(if ctx.mail.is_configured() {
        Check::new(
            "mail",
            Outcome::Ok,
            format!("sent through `{}`", ctx.mail.transport_kind()),
        )
    } else {
        Check::new(
            "mail",
            Outcome::Warning,
            "not configured: messages (password resets among them) are only written to the log",
        )
    });
}

/// The provider named for each assistant that is meant to be on: one that lacks its key leaves the
/// assistant off, since no other provider takes its place. Nothing is said of a site that names
/// none.
fn models(ctx: &AppContext, checks: &mut Vec<Check>) {
    let settings = &ctx.settings.ai;
    for user in ModelUser::ALL {
        let off = user == ModelUser::SiteAssistant && !settings.site_assistant;
        if off || settings.chosen(user).is_none() {
            continue;
        }
        checks.push(match settings.source_for(user) {
            Ok(source) if corlith_ai::is_configured(source.connection()) => {
                let provider = corlith_ai::gateway::Destination::of(&source);
                let mut detail = format!("{} asks {}", user.as_str(), provider.name);
                if provider.allowed.is_empty() {
                    let list = &provider.setting;
                    detail.push_str(&format!(
                        ", which may be sent nothing of the site: {list} is empty or not set"
                    ));
                }
                Check::new("models", Outcome::Ok, detail)
            }
            Ok(source) => Check::new(
                "models",
                Outcome::Warning,
                format!(
                    "{} is off: {}.api_key is not set ({})",
                    user.as_str(),
                    source.section(),
                    source.key_variable()
                ),
            ),
            Err(error) => Check::new("models", Outcome::Problem, error.to_string()),
        });
    }
}

async fn cache(ctx: &AppContext) -> Result<Vec<Check>> {
    // The database answers for its tier.
    ctx.cache.usage().await?;
    let pending = ctx.cache.pending_invalidations();
    Ok(vec![if pending > 0 {
        Check::new(
            "cache",
            Outcome::Problem,
            "invalidations could not be written and are tried again: every read misses meanwhile",
        )
    } else {
        Check::new(
            "cache",
            Outcome::Ok,
            "answers, and no invalidation is waiting",
        )
    }])
}

async fn search(ctx: &AppContext) -> Result<Vec<Check>> {
    let status = crate::search::status(ctx).await?;
    let rebuild = &status["rebuild"];
    Ok(vec![if rebuild["state"] == "failed" {
        Check::new(
            "search",
            Outcome::Problem,
            format!(
                "the last rebuild of the index failed ({}): run `corlith search rebuild`",
                rebuild["error"].as_str().unwrap_or("no reason recorded")
            ),
        )
    } else {
        Check::new(
            "search",
            Outcome::Ok,
            format!("{} documents", status["documents"]),
        )
    }])
}

/// The backups the site makes by itself.
async fn backups(ctx: &AppContext) -> Result<Vec<Check>> {
    use crate::backup::schedule::{Health, report};
    Ok(vec![match report(ctx).await? {
        None => Check::new(
            "backups",
            Outcome::Ok,
            "the site makes none by itself (backup.schedule)",
        ),
        Some(report) => Check::new(
            "backups",
            match report.health {
                Health::Good if report.note.is_none() => Outcome::Ok,
                Health::Good | Health::Waiting => Outcome::Warning,
                Health::Failed | Health::Overdue => Outcome::Problem,
            },
            report.to_string(),
        ),
    }])
}

/// Queues that are paused, jobs that gave up, and password resets nobody sends.
async fn jobs(ctx: &AppContext) -> Result<Vec<Check>> {
    let jobs = ctx.jobs.jobs();
    let mut checks = Vec::new();
    let waiting = jobs
        .overdue(corlith_mail::RESET_QUEUE, crate::app::RESET_WAIT_REPORTED)
        .await?;
    if waiting > 0 {
        checks.push(Check::new(
            "jobs",
            Outcome::Problem,
            format!(
                "{waiting} password-reset requests have waited over {} minutes: does a worker serve \
                 the queue `{}`?",
                crate::app::RESET_WAIT_REPORTED.as_secs() / 60,
                corlith_mail::RESET_QUEUE
            ),
        ));
    }
    let counts = jobs.counts().await?;
    for paused in jobs.paused().await? {
        let pending: u64 = counts
            .iter()
            .filter(|count| count.queue == paused.queue)
            .filter(|count| count.state == corlith_jobs::JobState::Pending)
            .map(|count| count.count)
            .sum();
        checks.push(Check::new(
            "jobs",
            Outcome::Warning,
            format!(
                "the queue `{queue}` is paused since {since}, {pending} of its jobs are not done: \
                 `corlith jobs resume {queue}` lets them run",
                queue = paused.queue,
                since = paused
                    .paused_at
                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            ),
        ));
    }
    let dead: u64 = counts
        .iter()
        .filter(|count| count.state == corlith_jobs::JobState::Dead)
        .map(|count| count.count)
        .sum();
    if dead > 0 {
        checks.push(Check::new(
            "jobs",
            Outcome::Warning,
            format!(
                "{dead} gave up after their last attempt: see `corlith jobs list --state dead`"
            ),
        ));
    }
    if checks.is_empty() {
        checks.push(Check::new("jobs", Outcome::Ok, "none has given up"));
    }
    Ok(checks)
}
