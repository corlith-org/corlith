//! **Deploys** (ARCHITECTURE "Maintenance and deploys"): what `corlith deploy` does when a site
//! is brought to a new version, in one fixed order — [`Phase`]:
//!
//! 1. maintenance on ([`crate::maintenance`]), before anything of the site is changed;
//! 2. the database migrations, and the installation of new modules;
//! 3. the import of the configuration given, if any, through the gate's one import, which keeps
//!    the documents that phase 2 installed and the configuration given does not have;
//! 4. the one-time steps modules declare ([`UpgradeStep`]) that this site has not done;
//! 5. every cache cleared, then the pages most asked for warmed ([`warm`]);
//! 6. maintenance off.
//!
//! **When something fails**, nothing after it is done and maintenance stays on: visitors never
//! see a half-changed site. Each phase is a whole or resumes: the migrations record each step, the
//! import is one transaction, a one-time step is recorded only once done, and clearing repeats.
//! So the way on is always the same: put right what failed and deploy again (what is done is not
//! done twice), or go back to the backup. Warming alone never fails a deploy: a page that is not
//! warmed is rendered when it is asked for.
//!
//! Maintenance a person turned on before the deploy stays on after it, and a deploy never turns
//! off another's. A person who turns the deploy's own off while it runs opens the site: the deploy
//! goes on, and says so at its end. One deploy runs at a time: its record ([`Deploy`]) says `running` from its
//! begin to its end, and a deploy that was killed is taken over from explicitly.

use std::collections::BTreeSet;
use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use corlith_core::{Error, Identifier, Result, ValidationErrors};
use corlith_entity::{ImportSummary, KvNamespace, KvStore};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::config_transfer::Documents;
use crate::context::AppContext;
use crate::governance::operations::Ended;
use crate::governance::{self, Actor, ImportScope, Source, operations};
use crate::maintenance::NAMESPACE;
use crate::module::Module;

/// Who may deploy, and mark one-time steps as done.
pub const SITE_DEPLOY: &str = "site.deploy";

/// The key/value entry of the last deploy, beside the kernel's other state.
pub(crate) const KEY: &str = "deploy";
/// How the entry of a one-time step that is done begins.
pub(crate) const STEP_PREFIX: &str = "upgrade_step:";

/// The key/value entry that says one-time step `step` is done.
pub(crate) fn step_key(step: &str) -> String {
    format!("{STEP_PREFIX}{step}")
}

/// The parts of a deploy, in the order they are done.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    MaintenanceOn,
    Migrations,
    Configuration,
    OneTimeSteps,
    Caches,
    MaintenanceOff,
}

impl Phase {
    pub const ALL: [Self; 6] = [
        Self::MaintenanceOn,
        Self::Migrations,
        Self::Configuration,
        Self::OneTimeSteps,
        Self::Caches,
        Self::MaintenanceOff,
    ];

    /// For a person.
    pub fn label(self) -> &'static str {
        match self {
            Self::MaintenanceOn => "maintenance on",
            Self::Migrations => "migrations",
            Self::Configuration => "configuration",
            Self::OneTimeSteps => "one-time steps",
            Self::Caches => "caches",
            Self::MaintenanceOff => "maintenance off",
        }
    }
}

/// How a deploy stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Done,
    Failed,
}

/// The record of a deploy (the last one is kept).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deploy {
    /// Its random id, which its audit records and the maintenance it turned on carry.
    pub run: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub state: State,
    /// The part it stopped at, once it failed.
    pub phase: Phase,
    /// The kind of the failure it stopped with (the text went to whoever ran it, and the log).
    pub error: Option<String>,
    /// Whether it turned maintenance on (a person had not).
    pub maintenance: bool,
    /// The configuration documents the installation of modules stored during this deploy, and
    /// during those before it that did not end well. Nothing once it is done.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub installed: BTreeSet<String>,
}

/// How a deploy is to begin.
#[derive(Debug, Clone)]
pub struct Begin {
    pub run: String,
    /// What `Retry-After` says meanwhile, in seconds.
    pub retry_after: u32,
    /// Begin although another deploy is recorded as running.
    pub take_over: bool,
    /// The documents modules installed before the deploy could begin ([`Deploy::installed`]).
    pub(crate) installed: BTreeSet<String>,
}

impl Begin {
    /// A new deploy.
    pub fn new(retry_after: u32, take_over: bool) -> Self {
        Self {
            run: Uuid::new_v4().simple().to_string(),
            retry_after,
            take_over,
            installed: BTreeSet::new(),
        }
    }
}

/// A deploy that began while the application was built ([`crate::AppBuilder::deploying`]).
#[derive(Debug, Clone)]
pub(crate) struct Begun {
    pub actor: Actor,
    pub deploy: Deploy,
    /// What the build applied, `provider/name`.
    pub migrations: Vec<String>,
}

/// What of a deploy happened while the application was built, until the deploy goes on with it.
#[derive(Debug, Default)]
pub(crate) struct Deploying {
    /// Whether the build is a deploy's.
    pub asked: bool,
    pub begun: Mutex<Option<Begun>>,
    /// The migrations of a build that could not begin the deploy before them (a new site, or a
    /// change to the tables the gate itself needs).
    pub migrations: Mutex<Vec<String>>,
    /// The documents modules installed in such a build.
    pub installed: Mutex<BTreeSet<String>>,
}

impl Deploying {
    /// What modules installed before the deploy could begin, handed over once.
    fn installed_before(&self) -> BTreeSet<String> {
        std::mem::take(
            &mut *self
                .installed
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Remember what the installation of a module has just stored (`names`), and answer the
    /// deploy to keep it with, if one began.
    fn installed(&self, names: BTreeSet<String>) -> Option<Deploy> {
        match self
            .begun
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            Some(begun) => {
                begun.deploy.installed.extend(names);
                Some(begun.deploy.clone())
            }
            None => {
                self.installed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(names);
                None
            }
        }
    }

    /// Remember what the build applied, for the deploy's report.
    pub(crate) fn applied(&self, migrations: &[corlith_db::schema::Migration]) {
        let names: Vec<String> = migrations
            .iter()
            .map(|migration| format!("{}/{}", migration.provider, migration.name))
            .collect();
        match self
            .begun
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            Some(begun) => begun.migrations = names,
            None => {
                *self
                    .migrations
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = names;
            }
        }
    }
}

/// How a one-time step came to be done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// A deploy ran it.
    Ran,
    /// Someone said it needs no running (`corlith deploy mark`).
    Marked,
    /// The module was installed after the step was made: there was nothing to do.
    Installed,
}

/// The record that a one-time step is done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepDone {
    pub at: String,
    pub how: How,
}

/// What a one-time step did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepOutcome {
    /// It is done, and what it did.
    Done(String),
    /// It did what it could, and why something is left: it is reported, not recorded as done,
    /// and tried again by the next deploy. The deploy goes on.
    Unfinished(String),
}

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
type Run = Arc<dyn Fn(AppContext) -> BoxFuture<Result<StepOutcome>> + Send + Sync>;
type Needed = Arc<dyn Fn(AppContext) -> BoxFuture<Result<bool>> + Send + Sync>;

/// Work a site needs once when it is brought to a version that has it, beyond its migrations:
/// declared by a module ([`Module::upgrade_steps`]), run by a deploy, recorded once done.
///
/// A step must be safe to run again: one that stopped half way, or whose record was not written,
/// is run again as a whole.
#[derive(Clone)]
pub struct UpgradeStep {
    id: String,
    summary: &'static str,
    run: Run,
    needed: Option<Needed>,
}

impl fmt::Debug for UpgradeStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpgradeStep")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl UpgradeStep {
    /// Step `id` (lower-case letters, digits and `_`; never used again for other work),
    /// described by `summary`, one line for the operator, and done by `run`.
    pub fn new<F, Fut>(id: impl Into<String>, summary: &'static str, run: F) -> Self
    where
        F: Fn(AppContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<StepOutcome>> + Send + 'static,
    {
        Self {
            id: id.into(),
            summary,
            run: Arc::new(move |ctx| Box::pin(run(ctx))),
            needed: None,
        }
    }

    /// Ask `needed` whether this site has the work at all: when it says no the step is neither
    /// run nor waiting.
    #[must_use]
    pub fn needed<F, Fut>(mut self, needed: F) -> Self
    where
        F: Fn(AppContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<bool>> + Send + 'static,
    {
        self.needed = Some(Arc::new(move |ctx| Box::pin(needed(ctx))));
        self
    }
}

/// The application's modules, for what a deploy asks of them.
#[derive(Default)]
pub(crate) struct Modules(pub Vec<Arc<dyn Module>>);

impl fmt::Debug for Modules {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(|module| module.name()))
            .finish()
    }
}

impl Modules {
    /// Every one-time step under its full name, `<module>.<id>`, in the modules' order.
    pub(crate) fn steps(&self) -> Vec<(String, UpgradeStep)> {
        self.0
            .iter()
            .flat_map(|module| {
                module
                    .upgrade_steps()
                    .into_iter()
                    .map(|step| (format!("{}.{}", module.name(), step.id), step))
            })
            .collect()
    }

    /// Refuse steps with a name that is malformed or taken: a build error.
    pub(crate) fn check_steps(&self) -> Result<()> {
        let mut seen = std::collections::BTreeSet::new();
        for (name, step) in self.steps() {
            if Identifier::new(step.id.as_str()).is_err() || !seen.insert(name.clone()) {
                return Err(Error::config(format!(
                    "the one-time step `{name}` has a malformed name, or one that is taken"
                )));
            }
        }
        Ok(())
    }
}

/// How a one-time step stands on this site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// The next deploy runs it.
    Waiting,
    Done,
    /// This site has nothing for it to do.
    NotNeeded,
}

/// A one-time step and how it stands.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct StepStatus {
    pub name: String,
    pub summary: String,
    pub state: StepState,
    /// When it was recorded as done.
    pub at: Option<String>,
    /// How it came to be done.
    pub how: Option<How>,
}

fn entries(kv: &KvStore) -> Result<KvNamespace> {
    Ok(kv.namespace(Identifier::new(NAMESPACE)?))
}

/// The last deploy, if there was one.
pub async fn last(ctx: &AppContext) -> Result<Option<Deploy>> {
    entries(&ctx.kv)?
        .get(KEY)
        .await?
        .map(serde_json::from_value)
        .transpose()
        .map_err(Error::storage)
}

async fn status_of(ctx: &AppContext, name: String, step: &UpgradeStep) -> Result<StepStatus> {
    let done: Option<StepDone> = entries(&ctx.kv)?
        .get(&step_key(&name))
        .await?
        .map(serde_json::from_value)
        .transpose()
        .map_err(Error::storage)?;
    let state = match (&done, &step.needed) {
        (Some(_), _) => StepState::Done,
        (None, Some(needed)) if !needed(ctx.clone()).await? => StepState::NotNeeded,
        (None, _) => StepState::Waiting,
    };
    Ok(StepStatus {
        name,
        summary: step.summary.to_owned(),
        state,
        at: done.as_ref().map(|done| done.at.clone()),
        how: done.map(|done| done.how),
    })
}

/// Every one-time step and how it stands, in the order a deploy runs them.
pub async fn steps(ctx: &AppContext) -> Result<Vec<StepStatus>> {
    let mut found = Vec::new();
    for (name, step) in ctx.modules.steps() {
        found.push(status_of(ctx, name, &step).await?);
    }
    Ok(found)
}

/// Whether `name` is a one-time step of this version.
pub fn knows_step(ctx: &AppContext, name: &str) -> bool {
    ctx.modules.steps().iter().any(|(known, _)| known == name)
}

/// The names of the configuration documents an import may replace or delete.
pub(crate) async fn documents(ctx: &AppContext) -> Result<BTreeSet<String>> {
    let mut names: BTreeSet<String> = ctx.config.list("").await?.into_keys().collect();
    names.retain(|name| !crate::config_transfer::is_site_local(name));
    Ok(names)
}

/// Keep with the deploy the documents a module's installation has just added to `known`, which
/// they are then part of (sixty-eighth review BI7).
pub(crate) async fn keep_installed(ctx: &AppContext, known: &mut BTreeSet<String>) -> Result<()> {
    let now = documents(ctx).await?;
    let new: BTreeSet<String> = now.difference(known).cloned().collect();
    *known = now;
    if new.is_empty() {
        return Ok(());
    }
    match ctx.deploying.installed(new) {
        Some(deploy) => operations::deploy_installed(&ctx.governance, &ctx.kv, &deploy).await,
        None => Ok(()),
    }
}

/// Record the steps of module `module`, just installed, as done: they are for sites that had it
/// before. Part of the installation, like what the module itself stores: not a change of the
/// gate's, and without a record in the audit log.
pub(crate) async fn installed(ctx: &AppContext, module: &dyn Module) -> Result<()> {
    for step in module.upgrade_steps() {
        let done = StepDone {
            at: ctx
                .clock
                .now()
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            how: How::Installed,
        };
        entries(&ctx.kv)?
            .set(
                &step_key(&format!("{}.{}", module.name(), step.id)),
                &serde_json::to_value(done).map_err(Error::internal)?,
            )
            .await?;
    }
    Ok(())
}

/// What warming did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Warmed {
    /// Pages that are cached now.
    pub pages: u64,
    /// What could not be warmed, and why.
    pub problems: Vec<String>,
}

impl Warmed {
    fn add(&mut self, other: Self) {
        self.pages += other.pages;
        self.problems.extend(other.problems);
    }
}

/// Render what visitors ask for most into the caches, module by module ([`Module::warm`]).
pub async fn warm(ctx: &AppContext) -> Warmed {
    let mut warmed = Warmed::default();
    for module in &ctx.modules.0 {
        match module.warm(ctx).await {
            Ok(done) => warmed.add(done),
            Err(error) => {
                tracing::warn!(module = module.name(), %error, "the caches could not be warmed");
                warmed.problems.push(format!("{}: {error}", module.name()));
            }
        }
    }
    warmed
}

/// What a deploy is to do beside its fixed parts.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The configuration to import: the store is made to hold exactly these documents.
    pub documents: Option<Documents>,
    /// Leave maintenance on at the end.
    pub keep_maintenance: bool,
    pub retry_after: u32,
    pub take_over: bool,
}

/// One part of a deploy, done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Done {
    pub step: Phase,
    /// What it did.
    pub detail: String,
}

/// A deploy that ended well.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub run: String,
    pub done: Vec<Done>,
    /// Whether the site is still in maintenance.
    pub maintenance: bool,
    /// What did not stop the deploy but should be looked at.
    pub warnings: Vec<String>,
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn imported(summary: &ImportSummary) -> String {
    if summary.is_empty() {
        return "nothing differed".to_owned();
    }
    format!(
        "{} created, {} updated, {} deleted",
        summary.created.len(),
        summary.updated.len(),
        summary.deleted.len()
    )
}

/// Do everything of a deploy that is left once the application is built, as `actor`: the whole
/// of it when nothing began before the build. See the module documentation.
pub async fn run(ctx: &AppContext, actor: &Actor, options: Options) -> Result<Report> {
    governance::require_step_up(actor)?;
    let early = ctx
        .deploying
        .begun
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let before = early.is_some();
    let Begun {
        actor: _,
        mut deploy,
        migrations,
    } = match early {
        Some(begun) => begun,
        None => Begun {
            actor: actor.clone(),
            deploy: operations::begin_deploy(
                &ctx.governance,
                &ctx.kv,
                ctx.clock.as_ref(),
                actor,
                &Begin {
                    installed: ctx.deploying.installed_before(),
                    ..Begin::new(options.retry_after, options.take_over)
                },
            )
            .await?,
            migrations: std::mem::take(
                &mut *ctx
                    .deploying
                    .migrations
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
            ),
        },
    };
    ctx.maintenance.forget();
    let mut report = Report {
        run: deploy.run.clone(),
        done: vec![
            Done {
                step: Phase::MaintenanceOn,
                detail: match (deploy.maintenance, before || migrations.is_empty()) {
                    (false, _) => "it was on already, and stays on".to_owned(),
                    (true, true) => "on".to_owned(),
                    (true, false) => {
                        "on, but only after the migrations: they made the tables it needs"
                            .to_owned()
                    }
                },
            },
            Done {
                step: Phase::Migrations,
                detail: if migrations.is_empty() {
                    "none were pending".to_owned()
                } else {
                    format!(
                        "{} applied: {}",
                        counted(migrations.len(), "migration", "migrations"),
                        migrations.join(", ")
                    )
                },
            },
        ],
        maintenance: true,
        warnings: Vec::new(),
    };
    let outcome = proceed(ctx, actor, options.documents, &mut deploy, &mut report).await;
    let summary = json!({
        "migrations": migrations.len(),
        "warnings": report.warnings.len(),
    });
    match outcome {
        Ok(()) => {
            deploy.phase = Phase::MaintenanceOff;
            deploy.state = State::Done;
            let ended = operations::end_deploy(
                &ctx.governance,
                &ctx.kv,
                ctx.clock.as_ref(),
                actor,
                &deploy,
                summary,
                !options.keep_maintenance,
            )
            .await;
            ctx.maintenance.forget();
            // Nothing was committed: the record still says `running`, and maintenance is on.
            let Ended { on, opened } = match ended {
                Ok(ended) => ended,
                Err(error) => {
                    deploy.state = State::Failed;
                    let ended = fail(ctx, actor, &mut deploy, &error).await;
                    return Err(stopped(&deploy, ended, error));
                }
            };
            if opened {
                report.warnings.push(OPENED.to_owned());
            }
            report.maintenance = on;
            report.done.push(Done {
                step: Phase::MaintenanceOff,
                detail: if on { "left on" } else { "off" }.to_owned(),
            });
            Ok(report)
        }
        Err(error) => {
            let ended = fail(ctx, actor, &mut deploy, &error).await;
            Err(stopped(&deploy, ended, error))
        }
    }
}

/// What the report says when a person turned off the maintenance of a deploy that was running.
const OPENED: &str = "somebody turned maintenance off while the deploy ran: visitors may have \
                      seen the site half changed";

/// `error`, with which a deploy that began before the build was refused before it went on: it is
/// recorded as stopped. Any other error comes back as it is.
pub async fn stop_if_begun(ctx: &AppContext, error: Error) -> Error {
    let begun = ctx
        .deploying
        .begun
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(mut begun) = begun else {
        return error;
    };
    begun.deploy.phase = Phase::Configuration;
    let ended = fail(ctx, &begun.actor, &mut begun.deploy, &error).await;
    stopped(&begun.deploy, ended, error)
}

/// The parts between the migrations and the end.
async fn proceed(
    ctx: &AppContext,
    actor: &Actor,
    documents: Option<Documents>,
    deploy: &mut Deploy,
    report: &mut Report,
) -> Result<()> {
    deploy.phase = Phase::Configuration;
    let detail = match documents {
        None => "none was given".to_owned(),
        Some(documents) => {
            let importer = actor.clone().via(Source::Import);
            // What the files cannot know of, since this deploy has just installed it, is not
            // deleted for their silence.
            let mut unnamed = deploy.installed.clone();
            for name in documents.names() {
                unnamed.remove(name);
            }
            let scope = ImportScope::Keeping(unnamed.clone());
            // On the heap without its type: an import and a deploy are each a long chain, and one
            // inside the other is deeper than the compiler follows in a release build.
            let import: crate::boxed::Boxed<'_, _> = Box::pin(governance::import_config_in(
                ctx, &importer, documents, false, &scope,
            ));
            let summary = import.await?;
            let stored = self::documents(ctx).await?;
            let kept: Vec<String> = unnamed.intersection(&stored).cloned().collect();
            if !kept.is_empty() {
                report.warnings.push(format!(
                    "kept, though the files do not have them, because this deploy installed them: \
                     {}. Export the configuration again (`corlith config export`): the next import \
                     of these files deletes them",
                    kept.join(", ")
                ));
            }
            report
                .warnings
                .extend(summary.warnings.iter().map(ToString::to_string));
            imported(&summary)
        }
    };
    report.done.push(Done {
        step: Phase::Configuration,
        detail,
    });

    deploy.phase = Phase::OneTimeSteps;
    let mut ran = Vec::new();
    for (name, step) in ctx.modules.steps() {
        if status_of(ctx, name.clone(), &step).await?.state != StepState::Waiting {
            continue;
        }
        let outcome = (step.run)(ctx.clone()).await.map_err(|error| {
            tracing::warn!(step = name, %error, "a one-time step failed");
            in_step(&name, error)
        })?;
        match outcome {
            StepOutcome::Done(detail) => {
                operations::step_done(ctx, actor, &name, How::Ran).await?;
                ran.push(format!("{name} ({detail})"));
            }
            StepOutcome::Unfinished(why) => report.warnings.push(format!(
                "the one-time step {name} is not finished, and is tried again by the next \
                 deploy: {why}"
            )),
        }
    }
    report.done.push(Done {
        step: Phase::OneTimeSteps,
        detail: if ran.is_empty() {
            "none to do".to_owned()
        } else {
            format!("done: {}", ran.join(", "))
        },
    });

    deploy.phase = Phase::Caches;
    // What the changes above still invalidate on tasks of their own comes first.
    ctx.pages.settle().await;
    crate::pages::clear_all(&ctx.cache).await?;
    let warmed = warm(ctx).await;
    report.done.push(Done {
        step: Phase::Caches,
        detail: format!(
            "cleared, {} warmed",
            counted(
                usize::try_from(warmed.pages).unwrap_or(usize::MAX),
                "page",
                "pages"
            )
        ),
    });
    report.warnings.extend(
        warmed
            .problems
            .into_iter()
            .map(|problem| format!("not warmed: {problem}")),
    );
    Ok(())
}

/// Record that `deploy` stopped with `error`, in the part it is in; how maintenance stands then,
/// if it could be recorded.
async fn fail(
    ctx: &AppContext,
    actor: &Actor,
    deploy: &mut Deploy,
    error: &Error,
) -> Option<Ended> {
    record_failure(
        &ctx.governance,
        &ctx.kv,
        ctx.clock.as_ref(),
        actor,
        deploy,
        error,
    )
    .await
}

/// [`fail`] without an application (the build of it failed). A failure that cannot be recorded
/// leaves the deploy recorded as running, and is logged.
pub(crate) async fn record_failure(
    governance: &governance::Governance,
    kv: &KvStore,
    clock: &dyn corlith_cache::Clock,
    actor: &Actor,
    deploy: &mut Deploy,
    error: &Error,
) -> Option<Ended> {
    deploy.state = State::Failed;
    deploy.error = Some(error.code().to_owned());
    // On the heap without its type: the future of building an application waits for it, and every
    // command's is made of that one.
    let recorded: Pin<Box<dyn Future<Output = Result<Ended>> + Send + '_>> =
        Box::pin(operations::end_deploy(
            governance,
            kv,
            clock,
            actor,
            deploy,
            serde_json::Value::Null,
            false,
        ));
    match recorded.await {
        Ok(ended) => Some(ended),
        Err(error) => {
            tracing::error!(%error, run = deploy.run, "could not record that the deploy failed");
            None
        }
    }
}

/// `error`, saying which one-time step it stopped.
fn in_step(name: &str, error: Error) -> Error {
    match error {
        Error::Validation(errors) => Error::Validation(errors),
        other => Error::internal(format!("the one-time step {name} failed: {other}")),
    }
}

/// `error` as the one who runs the deploy reads it: where it stopped, how maintenance stands
/// (`ended`) and how to go on. A validation failure stays one.
pub(crate) fn stopped(deploy: &Deploy, ended: Option<Ended>, error: Error) -> Error {
    let maintenance = if ended.is_some_and(|ended| ended.opened) {
        "maintenance is off, since somebody turned it off meanwhile"
    } else if deploy.maintenance {
        "maintenance stays on"
    } else {
        "maintenance stays as it was"
    };
    let note = format!(
        "the deploy stopped at the step “{}”, and {maintenance}: put it right and deploy again \
         (what is done is not done twice)",
        deploy.phase.label()
    );
    match error {
        Error::Validation(errors) => {
            let mut all = ValidationErrors::default();
            for (field, messages) in errors.iter() {
                for message in messages {
                    all.add(field, message.clone());
                }
            }
            all.add("deploy", note);
            Error::Validation(all)
        }
        other => Error::internal(format!("{other}. {note}")),
    }
}
