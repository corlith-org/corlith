//! Workers: claim and run jobs, renew leases, recover dead workers' jobs, fire schedules
//! and prune old jobs; shut down gracefully.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use corlith_core::{Error, Result};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::MissedTickBehavior;
use uuid::Uuid;

use crate::admin::Retention;
use crate::job::{DEFAULT_QUEUE, check_queue};
use crate::queue::{Jobs, Outcome, Supervision};
use crate::schema::WORKER_MAX;

/// One queue a worker serves, and how many of its jobs may run at once in this process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueConfig {
    pub name: String,
    pub concurrency: usize,
}

impl QueueConfig {
    pub fn new(name: impl Into<String>, concurrency: usize) -> Self {
        Self {
            name: name.into(),
            concurrency,
        }
    }
}

/// How a [`Worker`] runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerConfig {
    /// Identifies this worker in `locked_by`; default `worker-<random>`.
    pub id: Option<String>,
    /// The queues to serve. A queue nobody serves keeps its jobs pending.
    pub queues: Vec<QueueConfig>,
    /// How often an idle queue looks for due jobs (an enqueue in this process wakes it
    /// sooner).
    pub poll_interval: Duration,
    /// How long a claim is valid without renewal.
    pub lease: Duration,
    /// How often running jobs renew their lease; well under `lease`.
    pub heartbeat: Duration,
    /// How often expired leases are recovered.
    pub recovery_interval: Duration,
    /// How often schedules are checked; `None` disables the scheduler in this worker.
    pub schedule_interval: Option<Duration>,
    /// How often finished jobs past `retention` are deleted; `None` disables pruning.
    pub prune_interval: Option<Duration>,
    pub retention: Retention,
    /// On shutdown, how long running jobs may take to finish before they are handed back.
    pub shutdown_grace: Duration,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            id: None,
            queues: vec![QueueConfig::new(DEFAULT_QUEUE, 4)],
            poll_interval: Duration::from_secs(1),
            lease: Duration::from_secs(60),
            heartbeat: Duration::from_secs(15),
            recovery_interval: Duration::from_secs(30),
            schedule_interval: Some(Duration::from_secs(5)),
            prune_interval: Some(Duration::from_secs(3600)),
            retention: Retention::default(),
            shutdown_grace: Duration::from_secs(30),
        }
    }
}

impl WorkerConfig {
    fn validate(&self) -> Result<()> {
        let mut names = HashSet::new();
        for queue in &self.queues {
            check_queue(&queue.name).map_err(|error| Error::config(error.to_string()))?;
            if queue.concurrency == 0 {
                return Err(Error::config(format!(
                    "queue `{}` needs a concurrency of at least 1",
                    queue.name
                )));
            }
            if !names.insert(queue.name.as_str()) {
                return Err(Error::config(format!(
                    "queue `{}` is listed twice",
                    queue.name
                )));
            }
        }
        if self.heartbeat.is_zero() || self.heartbeat * 2 > self.lease {
            return Err(Error::config(
                "the heartbeat must be greater than zero and at most half the lease",
            ));
        }
        let zero = [
            Some(self.poll_interval),
            Some(self.recovery_interval),
            self.schedule_interval,
            self.prune_interval,
        ];
        if zero
            .into_iter()
            .flatten()
            .any(|interval| interval.is_zero())
        {
            return Err(Error::config("worker intervals must be greater than zero"));
        }
        if let Some(id) = &self.id
            && (id.is_empty() || id.len() > WORKER_MAX || id.chars().any(char::is_control))
        {
            return Err(Error::config(format!(
                "a worker id must be 1 to {WORKER_MAX} characters"
            )));
        }
        Ok(())
    }
}

/// What a shutdown did with the jobs that were running.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShutdownReport {
    /// Finished (whatever their outcome) during the grace period.
    pub finished: u64,
    /// Handed back unfinished: pending again, the attempt not counted.
    pub released: u64,
}

/// A running worker: one task per queue plus one for maintenance (recovery, schedules,
/// pruning). Call [`Worker::shutdown`] to stop it; dropping it stops claiming but does
/// not wait.
#[derive(Debug)]
pub struct Worker {
    id: String,
    stop: watch::Sender<bool>,
    release: watch::Sender<bool>,
    queues: Vec<JoinHandle<ShutdownReport>>,
    maintenance: Option<JoinHandle<()>>,
    grace: Duration,
}

impl Worker {
    /// Validate `config` and start working on the current Tokio runtime.
    pub fn start(jobs: Jobs, config: WorkerConfig) -> Result<Self> {
        config.validate()?;
        let id = config
            .id
            .clone()
            .unwrap_or_else(|| format!("worker-{}", Uuid::new_v4().simple()));
        let (stop, stop_rx) = watch::channel(false);
        let (release, release_rx) = watch::channel(false);
        let queues = config
            .queues
            .iter()
            .map(|queue| {
                tokio::spawn(serve(
                    jobs.clone(),
                    id.clone(),
                    queue.clone(),
                    config.clone(),
                    stop_rx.clone(),
                    release_rx.clone(),
                ))
            })
            .collect();
        let maintenance = tokio::spawn(maintain(jobs, config.clone(), stop_rx));
        tracing::info!(worker = %id, queues = config.queues.len(), "worker started");
        Ok(Self {
            id,
            stop,
            release,
            queues,
            maintenance: Some(maintenance),
            grace: config.shutdown_grace,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Stop at once, without waiting: claim nothing more, and stop every running handler now,
    /// handing its job back (pending again, the attempt not counted) — what an application
    /// that is going away does with the work it was running (forty-fourth review AK2: a handler
    /// does not outlive its application's hooks). Not async: callable from `Drop`.
    pub fn cancel(&self) {
        let _ = self.stop.send(true);
        let _ = self.release.send(true);
    }

    /// Stop claiming, let running jobs finish for up to the configured grace period, then
    /// hand back the rest (pending again, attempt not counted) and return.
    pub async fn shutdown(mut self) -> ShutdownReport {
        let _ = self.stop.send(true);
        let mut drain = Box::pin(futures_join(std::mem::take(&mut self.queues)));
        let reports = match tokio::time::timeout(self.grace, &mut drain).await {
            Ok(reports) => reports,
            Err(_) => {
                let _ = self.release.send(true);
                drain.await
            }
        };
        if let Some(maintenance) = self.maintenance.take() {
            let _ = maintenance.await;
        }
        let report = reports
            .into_iter()
            .fold(ShutdownReport::default(), |total, report| ShutdownReport {
                finished: total.finished + report.finished,
                released: total.released + report.released,
            });
        tracing::info!(worker = %self.id, ?report, "worker stopped");
        report
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
    }
}

/// Resolves once `signal` is `true` (never, if its sender is gone while it is `false`).
pub(crate) async fn raised(signal: &mut watch::Receiver<bool>) {
    loop {
        if *signal.borrow_and_update() {
            return;
        }
        if signal.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Await every handle; a queue task that failed counts as having done nothing.
async fn futures_join(handles: Vec<JoinHandle<ShutdownReport>>) -> Vec<ShutdownReport> {
    let mut reports = Vec::with_capacity(handles.len());
    for handle in handles {
        reports.push(handle.await.unwrap_or_default());
    }
    reports
}

/// Serve one queue: claim only as many jobs as there are free slots (back-pressure), run
/// each in its own task, and on stop wait for the running ones.
async fn serve(
    jobs: Jobs,
    worker: String,
    queue: QueueConfig,
    config: WorkerConfig,
    mut stop: watch::Receiver<bool>,
    release: watch::Receiver<bool>,
) -> ShutdownReport {
    let slots = Arc::new(Semaphore::new(queue.concurrency));
    let mut running: JoinSet<Outcome> = JoinSet::new();
    let supervision = Supervision {
        heartbeat: Some((config.heartbeat, config.lease)),
        release: Some(release),
    };
    loop {
        while running.try_join_next().is_some() {}
        let first = tokio::select! {
            permit = Arc::clone(&slots).acquire_owned() => match permit {
                Ok(permit) => permit,
                Err(_) => break,
            },
            () = raised(&mut stop) => break,
        };
        let mut permits: Vec<OwnedSemaphorePermit> = vec![first];
        while let Ok(permit) = Arc::clone(&slots).try_acquire_owned() {
            permits.push(permit);
        }
        let wake = jobs.woken();
        match jobs
            .claim(&worker, Some(&queue.name), permits.len(), config.lease)
            .await
        {
            Ok(claimed) if !claimed.is_empty() => {
                for job in claimed {
                    let Some(permit) = permits.pop() else { break };
                    let jobs = jobs.clone();
                    let supervision = supervision.clone();
                    running.spawn(async move {
                        let outcome = jobs.execute(job, supervision).await;
                        drop(permit);
                        outcome
                    });
                }
                continue;
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, queue = %queue.name, "claiming jobs failed; retrying");
            }
        }
        drop(permits);
        tokio::select! {
            () = tokio::time::sleep(config.poll_interval) => {}
            () = wake => {}
            () = raised(&mut stop) => break,
        }
    }
    let mut report = ShutdownReport::default();
    while let Some(joined) = running.join_next().await {
        match joined {
            Ok(Outcome::Released) => report.released += 1,
            _ => report.finished += 1,
        }
    }
    report
}

/// Recovery, schedules and pruning, each on its own interval.
async fn maintain(jobs: Jobs, config: WorkerConfig, mut stop: watch::Receiver<bool>) {
    let ticker = |every: Duration| {
        let mut interval = tokio::time::interval(every);
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        interval
    };
    let mut recovery = ticker(config.recovery_interval);
    let mut schedules = config.schedule_interval.map(ticker);
    let mut pruning = config.prune_interval.map(ticker);
    async fn tick(interval: &mut Option<tokio::time::Interval>) {
        match interval {
            Some(interval) => {
                interval.tick().await;
            }
            None => std::future::pending::<()>().await,
        }
    }
    loop {
        tokio::select! {
            () = raised(&mut stop) => return,
            _ = recovery.tick() => {
                if let Err(error) = jobs.recover_expired().await {
                    tracing::warn!(%error, "recovering expired leases failed");
                }
                if let Err(error) = jobs.enter_producers().await {
                    tracing::warn!(%error, "entering the producers of waiting jobs failed");
                }
            }
            () = tick(&mut schedules) => {
                if let Err(error) = jobs.run_schedules().await {
                    tracing::warn!(%error, "running schedules failed");
                }
            }
            () = tick(&mut pruning) => {
                if let Err(error) = jobs.prune(&config.retention).await {
                    tracing::warn!(%error, "pruning finished jobs failed");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_is_validated() {
        assert!(WorkerConfig::default().validate().is_ok());
        let bad = [
            WorkerConfig {
                queues: vec![QueueConfig::new("Bad", 1)],
                ..WorkerConfig::default()
            },
            WorkerConfig {
                queues: vec![QueueConfig::new("a", 0)],
                ..WorkerConfig::default()
            },
            WorkerConfig {
                queues: vec![QueueConfig::new("a", 1), QueueConfig::new("a", 2)],
                ..WorkerConfig::default()
            },
            WorkerConfig {
                heartbeat: Duration::from_secs(40),
                ..WorkerConfig::default()
            },
            WorkerConfig {
                heartbeat: Duration::ZERO,
                ..WorkerConfig::default()
            },
            WorkerConfig {
                poll_interval: Duration::ZERO,
                ..WorkerConfig::default()
            },
            WorkerConfig {
                schedule_interval: Some(Duration::ZERO),
                ..WorkerConfig::default()
            },
            WorkerConfig {
                id: Some(String::new()),
                ..WorkerConfig::default()
            },
            WorkerConfig {
                id: Some("a\nb".into()),
                ..WorkerConfig::default()
            },
        ];
        for config in bad {
            assert!(
                matches!(config.validate(), Err(Error::Config(_))),
                "{config:?}"
            );
        }
    }
}
