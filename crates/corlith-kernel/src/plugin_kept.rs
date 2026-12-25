//! Notifications a plugin could not take when they came: kept as jobs until it can.
//!
//! What a plugin subscribed to is delivered to it off the caller's path, a few at a time. When its
//! lane or the site is full — a thousand items published at once — or it is suspended for a while,
//! the delivery used to be dropped, and the plugin never knew what it had missed. Now everything
//! but plain counts ([`corlith_plugin::HookClass::is_kept`]) is queued, exactly as the plugin would
//! have got it, and delivered later by a worker of any server, after a restart too.
//!
//! * **Never what may have begun.** Only a delivery that was refused before the plugin ran is
//!   kept. One that ran and failed is not repeated: it could do half of its work twice.
//! * **The grant of the day counts.** A right taken from the plugin meanwhile takes what it would
//!   have shown out of the delivery, or ends it.
//! * **Bounded.** [`MOST_KEPT`] and [`MOST_KEPT_BYTES`] for each plugin, each within the site's limit for a job's payload,
//!   for [`KEPT_FOR`]; the payload is erased as soon as it is delivered, and with the plugin. What
//!   does not fit is lost, which is written down once a minute at most and shown to administrators
//!   for a week ([`standing_warnings`]), as is a plugin that is behind for long.
//! * **Nobody waits for another.** They have a queue of their own ([`QUEUE`]), apart from the jobs
//!   plugins made, and when a plugin has no place all of its are pushed back.
//! * **Not to a successor.** What was kept for a plugin that is uninstalled never reaches another
//!   installed under its id ([`installation`]).
//! * **Later, and maybe not in order.** A kept notification can arrive after a newer one, and
//!   twice if a server stops while the plugin takes it: what counts is how the item is now.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use corlith_core::{Error, Identifier, Result};
use corlith_db::Timestamp;
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
use corlith_entity::KvNamespace;
use corlith_jobs::{Job, JobContext, JobError, JobState, NewJob};
use corlith_plugin::hook_policy::Failure;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::context::AppContext;
use crate::jobs::JobDeclarations;

/// Notifications kept for one plugin at once.
pub const MOST_KEPT: u64 = 10_000;
/// Their bytes for one plugin at once.
pub const MOST_KEPT_BYTES: u64 = 64 * 1024 * 1024;
/// The queue they wait in.
pub const QUEUE: &str = "notifications";
/// How long one is tried.
pub const KEPT_FOR: chrono::Duration = chrono::Duration::days(3);
/// A plugin this far behind is one an administrator hears of.
const BEHIND: chrono::Duration = chrono::Duration::minutes(15);
/// How long administrators are told of a loss, and how often it is written down.
const TOLD_FOR: chrono::Duration = chrono::Duration::days(7);
const NOTED_EVERY: chrono::Duration = chrono::Duration::minutes(1);
/// Until a plugin that has no place now is asked again, at first and at most ([`Refusals`]), or one
/// that is suspended.
const BUSY: Duration = Duration::from_secs(2);
const BUSY_AT_MOST: Duration = Duration::from_secs(30);
const SUSPENDED: Duration = Duration::from_secs(30);

// Not `plugin_…`: what begins so belongs to the package of that name (`crate::host`).
const NAMESPACE: &str = "notifications_lost";
const INSTALLATIONS: &str = "installations";

/// One kept notification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeptNotification {
    pub plugin: Identifier,
    pub hook: String,
    /// What the plugin was to get, by its grant of then.
    pub payload: Value,
    pub kept_at: DateTime<Utc>,
    /// The [`installation`] it was kept for.
    #[serde(default)]
    pub installation: Option<String>,
}

impl Job for KeptNotification {
    const TYPE: &'static str = "plugin.notification";
    const SENSITIVE: bool = true;
    const SUCCEEDED_RETENTION: Option<Duration> = Some(Duration::from_secs(3600));

    fn summary(&self) -> Value {
        json!({ "plugin": self.plugin, "name": self.hook })
    }
}

/// The plugins that had no place when they were last asked, on this server: until when each is left
/// alone, and for how long that was. Every refusal doubles it and
/// every success halves it, so that a plugin that is mostly busy is not asked as if it were not.
#[derive(Debug, Default)]
pub(crate) struct Refusals(Mutex<HashMap<Identifier, (Instant, Duration)>>);

impl Refusals {
    fn known(&self) -> MutexGuard<'_, HashMap<Identifier, (Instant, Duration)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How long to wait after a refusal at `now`.
    fn refused(&self, plugin: &Identifier, now: Instant) -> Duration {
        let mut known = self.known();
        let wait = match known.get(plugin) {
            // Two that were tried at the same time are one refusal.
            Some((until, wait)) if now < *until => return *wait,
            Some((_, wait)) => wait.saturating_mul(2).min(BUSY_AT_MOST),
            None => BUSY,
        };
        known.insert(plugin.clone(), (now + wait, wait));
        wait
    }

    fn taken(&self, plugin: &Identifier) {
        let mut known = self.known();
        if let Some((_, wait)) = known.get_mut(plugin) {
            *wait /= 2;
            if *wait < BUSY {
                known.remove(plugin);
            }
        }
    }

    fn forget(&self, plugin: &Identifier) {
        self.known().remove(plugin);
    }
}

/// When notifications to a plugin were lost.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Lost {
    since: DateTime<Utc>,
    last: DateTime<Utc>,
}

pub(crate) fn declare(declarations: &mut JobDeclarations) {
    declarations.package_job::<KeptNotification, _, _>(run);
}

fn losses(ctx: &AppContext) -> Result<KvNamespace> {
    Ok(ctx.kv.namespace(Identifier::new(NAMESPACE)?))
}

/// Which installation under the id `plugin` this is: another after every uninstallation, `None`
/// before the first.
async fn installation(ctx: &AppContext, plugin: &Identifier) -> Result<Option<String>> {
    let known = ctx.kv.namespace(Identifier::new(INSTALLATIONS)?);
    let mark = known.get(plugin.as_str()).await?;
    Ok(mark.and_then(|mark| mark.as_str().map(str::to_owned)))
}

/// Keep `payload` of `hook` for `plugin`; what cannot be kept is written down as lost.
pub async fn keep(
    ctx: &AppContext,
    plugin: &Identifier,
    hook: &str,
    payload: &Value,
) -> Result<()> {
    // Uninstalled since the delivery began. (While a plugin is replaced none runs, but it is there.)
    let manager = ctx.plugins.manager();
    if manager.running_manifest(plugin).is_none()
        && !manager.list().await?.iter().any(|one| one.id == *plugin)
    {
        return Ok(());
    }
    let job = KeptNotification {
        plugin: plugin.clone(),
        hook: hook.to_owned(),
        payload: payload.clone(),
        kept_at: ctx.clock.now(),
        installation: installation(ctx, plugin).await?,
    };
    let producer = ctx.jobs.kept_producer(plugin)?;
    let queued = ctx.jobs.jobs().enqueue(NewJob::new(&producer, &job)?).await;
    if queued.is_err() {
        note_lost(ctx, plugin).await?;
    }
    queued.map(drop)
}

async fn note_lost(ctx: &AppContext, plugin: &Identifier) -> Result<()> {
    let (losses, now) = (losses(ctx)?, ctx.clock.now());
    let before = losses.get(plugin.as_str()).await?;
    let before: Option<Lost> = before.and_then(|value| serde_json::from_value(value).ok());
    let before = before.filter(|lost| now - lost.last < TOLD_FOR);
    if before.is_some_and(|lost| now - lost.last < NOTED_EVERY) {
        return Ok(());
    }
    let lost = Lost {
        since: before.map_or(now, |lost| lost.since),
        last: now,
    };
    let lost = serde_json::to_value(lost).map_err(Error::internal)?;
    losses.set(plugin.as_str(), &lost).await
}

async fn run(
    job: KeptNotification,
    context: JobContext,
    ctx: AppContext,
) -> std::result::Result<(), JobError> {
    if installation(&ctx, &job.plugin).await? != job.installation {
        return Err(JobError::permanent(Error::not_found("plugin")));
    }
    let Err(error) = ctx
        .plugins
        .deliver_kept(&job.plugin, &job.hook, job.payload)
        .await
    else {
        ctx.jobs.refusals().taken(&job.plugin);
        return Ok(());
    };
    let wait = match Failure::of(&error) {
        Some(Failure::Busy) => Some(ctx.jobs.refusals().refused(&job.plugin, Instant::now())),
        Some(Failure::Suspended) => Some(SUSPENDED),
        _ => None,
    };
    match (wait, &error) {
        (Some(wait), _) if ctx.clock.now() - job.kept_at < KEPT_FOR => {
            // The others kept for it would be refused as well.
            let producer = ctx.jobs.kept_producer(&job.plugin)?;
            if let Err(error) = ctx.jobs.jobs().push_back(&producer, wait).await {
                tracing::warn!(%error, plugin = %job.plugin, "notifications were not pushed back");
            }
            Err(JobError::Defer(wait))
        }
        // It does not run now: disabled, or being replaced by another version.
        (None, Error::NotFound(_)) if !context.is_last_attempt() => Err(JobError::retry(error)),
        // It may not be told any more.
        (None, Error::AccessDenied(_)) => Err(JobError::permanent(error)),
        _ => {
            note_lost(&ctx, &job.plugin).await?;
            Err(JobError::permanent(error))
        }
    }
}

/// Forget what is kept for `plugin`, in the transaction of its removal.
pub(crate) async fn forget(
    ctx: &AppContext,
    db: &corlith_db::Db,
    plugin: &Identifier,
) -> Result<u64> {
    let losses = ctx.kv.on(db.clone()).namespace(Identifier::new(NAMESPACE)?);
    losses.delete(plugin.as_str()).await?;
    ctx.jobs.refusals().forget(plugin);
    let installations = ctx
        .kv
        .on(db.clone())
        .namespace(Identifier::new(INSTALLATIONS)?);
    let mark = json!(uuid::Uuid::new_v4().to_string());
    installations.set(plugin.as_str(), &mark).await?;
    let producer = ctx.jobs.kept_producer(plugin)?;
    ctx.jobs.jobs().forget_producer(db, &producer).await
}

/// The plugins that cannot keep up with what they asked to be told, and those that missed some of
/// it: the same on every server.
pub(crate) async fn standing_warnings(ctx: &AppContext) -> Result<Vec<String>> {
    let now = ctx.clock.now();
    let mut found = Vec::new();
    let behind: Vec<(String, i64, Timestamp)> = ctx
        .db
        .fetch_all(
            &Query::select()
                .column("producer")
                .expr(Func::count(Expr::col(Asterisk)))
                .expr(Func::min(Expr::col("created_at")))
                .from("jobs")
                .and_where(Expr::col("job_type").eq(KeptNotification::TYPE))
                .and_where(
                    Expr::col("state")
                        .is_in([JobState::Pending.as_str(), JobState::Running.as_str()]),
                )
                .group_by_col("producer")
                .order_by("producer", corlith_db::sea_query::Order::Asc)
                .to_owned(),
        )
        .await?;
    for (producer, waiting, since) in behind {
        let since = DateTime::<Utc>::from(since);
        if now - since > BEHIND {
            let plugin = producer
                .trim_start_matches("package:")
                .trim_end_matches(crate::jobs::KEPT);
            found.push(format!(
                "The plugin `{plugin}` cannot keep up with the changes it is told of: {waiting} \
                 wait for it, the first since {}. They are delivered as soon as it can take them.",
                since.format("%Y-%m-%d %H:%M UTC")
            ));
        }
    }
    let losses = losses(ctx)?;
    for plugin in losses.keys("").await? {
        let lost = losses.get(&plugin).await?;
        let Some(lost) = lost.and_then(|value| serde_json::from_value::<Lost>(value).ok()) else {
            continue;
        };
        if now - lost.last < TOLD_FOR {
            found.push(format!(
                "The plugin `{plugin}` missed changes on this site between {} and {}: more came \
                 than are kept for it, or it could not take them for too long. If it has a command to read everything again, use it.",
                lost.since.format("%Y-%m-%d %H:%M UTC"),
                lost.last.format("%Y-%m-%d %H:%M UTC")
            ));
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_that_has_no_place_is_asked_less_and_less() {
        let (known, start) = (Refusals::default(), Instant::now());
        let plugin = Identifier::new("clerk").expect("an id");
        let (mut now, mut waits) = (start, Vec::new());
        for _ in 0..6 {
            let wait = known.refused(&plugin, now);
            assert_eq!(known.refused(&plugin, now), wait, "at the same time");
            waits.push(wait.as_secs());
            now += wait;
        }
        assert_eq!(waits, [2, 4, 8, 16, 30, 30]);
        // A success does not make it a plugin with time to spare.
        known.taken(&plugin);
        known.taken(&plugin);
        assert_eq!(known.refused(&plugin, now).as_secs(), 15);
        for _ in 0..4 {
            known.taken(&plugin);
        }
        now += BUSY_AT_MOST;
        assert_eq!(known.refused(&plugin, now), BUSY);
        known.forget(&plugin);
        assert_eq!(known.refused(&plugin, now), BUSY);
    }
}
