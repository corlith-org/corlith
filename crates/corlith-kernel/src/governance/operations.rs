//! Operating the site through the gate (ARCHITECTURE "Maintenance and deploys"): maintenance
//! mode ([`crate::maintenance`]) and the records of a deploy ([`crate::deploy`]). Each function
//! checks the permission under the gate's lock, writes the state and its audit record in the
//! lock's one transaction, and moves neither the decision epoch nor the authority tag: nothing
//! here changes who may do what, so no cached page or decision depends on it — the pages a
//! deploy warmed are still there once it has turned maintenance off.

use corlith_cache::Clock;
use corlith_core::settings::BackupContents;
use corlith_core::{Error, Result, msg};
use corlith_entity::KvStore;
use corlith_jobs::Enqueued;
use serde_json::{Value, json};

use super::{
    Actor, Authority, Governance, JOBS_ADMINISTER, RecordLock, Target, actions, require_step_up,
    said,
};
use crate::backup::schedule;
use crate::context::AppContext;
use crate::deploy::{self, Begin, Deploy, Phase, SITE_DEPLOY, State};
use crate::jobs::NEVER_PAUSED;
use crate::maintenance::{self, MAX_RETRY_AFTER, Maintenance, SITE_MAINTENANCE};
use crate::tools::SITE_STATUS;

/// The clock's wall time as the stored states carry it.
fn at(clock: &dyn Clock) -> String {
    clock
        .now()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn check_retry_after(seconds: u32) -> Result<()> {
    if (1..=MAX_RETRY_AFTER).contains(&seconds) {
        return Ok(());
    }
    Err(Error::invalid(
        "retry_after",
        format!("give between 1 and {MAX_RETRY_AFTER} seconds"),
    ))
}

/// The kernel's own state in `lock`'s transaction.
struct Stored<'a> {
    lock: &'a RecordLock,
    entries: corlith_entity::KvNamespace,
}

impl<'a> Stored<'a> {
    fn of(lock: &'a RecordLock, kv: &KvStore) -> Result<Self> {
        Ok(Self {
            lock,
            entries: lock
                .kv(kv)
                .namespace(corlith_core::Identifier::new(maintenance::NAMESPACE)?),
        })
    }

    /// An entry that cannot be read is on, a person's ([`maintenance::read`]): it can be written
    /// anew or removed, and no deploy turns it off.
    async fn maintenance(&self) -> Result<Option<Maintenance>> {
        let entry = self.entries.get(maintenance::KEY).await?;
        Ok(entry.map(maintenance::read))
    }

    /// Turn maintenance on with `state`, or off, and record it.
    async fn set_maintenance(&self, actor: &Actor, state: Option<&Maintenance>) -> Result<()> {
        match state {
            Some(state) => {
                let value = serde_json::to_value(state).map_err(Error::internal)?;
                self.entries.set(maintenance::KEY, &value).await?;
            }
            None => {
                self.entries.delete(maintenance::KEY).await?;
            }
        }
        let summary = match state {
            Some(state) => json!({
                "on": true,
                "retry_after": state.retry_after,
                "deploy": state.deploy,
            }),
            None => json!({ "on": false }),
        };
        self.lock
            .record(
                actor,
                actions::MAINTENANCE_SET,
                Target::of("site", "maintenance"),
                summary,
            )
            .await
    }

    async fn deploy(&self) -> Result<Option<Deploy>> {
        self.entries
            .get(deploy::KEY)
            .await?
            .map(serde_json::from_value)
            .transpose()
            .map_err(Error::storage)
    }

    async fn set_deploy(&self, deploy: &Deploy) -> Result<()> {
        let value = serde_json::to_value(deploy).map_err(Error::internal)?;
        self.entries.set(deploy::KEY, &value).await
    }
}

/// `result`, and the lock released with it: committed, or everything rolled back.
async fn settle<T>(lock: RecordLock, result: Result<T>) -> Result<T> {
    match result {
        Ok(value) => {
            lock.release().await?;
            Ok(value)
        }
        Err(error) => Err(lock.abandon(error).await),
    }
}

/// Ask for a backup now, as the schedule makes one: the same job, settings and place. It is an
/// administrator's, with the step-up (a backup is the whole site, and where it goes is set in the
/// server's own file), or the operator's. Refused while one is being written and while one that
/// was asked for still waits.
pub async fn start_backup(ctx: &AppContext, actor: &Actor) -> Result<Enqueued> {
    require_step_up(actor)?;
    if ctx.settings.preview.is_on() {
        return Err(Error::conflict("a preview makes no backups"));
    }
    let Some(plan) = schedule::plan(&ctx.settings)? else {
        return Err(Error::conflict(
            "the site has no backup schedule: set [backup.schedule] in the settings",
        ));
    };
    let lock = ctx.governance.lock_for_records().await?;
    let asked = async {
        if lock.0.require(actor, SITE_STATUS).await? != Authority::Full {
            return Err(Error::access_denied(said(msg!(
                "kernel-backup-start-admin"
            ))));
        }
        if schedule::at_work(ctx).await? {
            return Err(Error::conflict("a backup is being written already"));
        }
        lock.record(
            actor,
            actions::BACKUP_START,
            Target::of("backup", "site"),
            json!({
                "sanitised": plan.contents == BackupContents::Sanitised,
                "encrypted": plan.encrypted,
            }),
        )
        .await?;
        // The job in the record's own transaction: what is refused here, by the queue or because
        // one waits, takes the record with it (eightieth review BU11).
        let mut tx = lock.begin_write().await?;
        let queued = ctx.jobs.ask_for_backup_in(&mut tx).await?;
        if queued.deduplicated {
            return Err(waits());
        }
        tx.commit().await?;
        Ok(queued)
    }
    .await;
    let queued = settle(lock, asked).await?;
    ctx.jobs.jobs().wake();
    Ok(queued)
}

/// Pause `queue` for every worker of the site: what may wait in it waits, jobs that run go on.
/// `false` when it was paused already, which is not recorded again. Refused for the queues of
/// [`NEVER_PAUSED`], for one the site does not have, and for one in which nothing may wait: its
/// jobs would all run on.
pub async fn pause_queue(ctx: &AppContext, actor: &Actor, queue: &str) -> Result<bool> {
    require_step_up(actor)?;
    if NEVER_PAUSED.contains(&queue) {
        return Err(Error::invalid(
            "queue",
            msg!("kernel-jobs-never-paused", queue = queue),
        ));
    }
    if !ctx
        .jobs
        .queue_names()
        .await?
        .iter()
        .any(|name| name == queue)
    {
        return Err(Error::invalid(
            "queue",
            msg!("kernel-jobs-no-such-queue", queue = queue),
        ));
    }
    if ctx.jobs.jobs().held_in(queue).is_empty() {
        return Err(Error::invalid(
            "queue",
            msg!("kernel-jobs-nothing-waits", queue = queue),
        ));
    }
    set_paused(ctx, actor, queue, true).await
}

/// Let the jobs of `queue` run again; `false` when it was not paused.
pub async fn resume_queue(ctx: &AppContext, actor: &Actor, queue: &str) -> Result<bool> {
    require_step_up(actor)?;
    let changed = set_paused(ctx, actor, queue, false).await?;
    ctx.jobs.jobs().wake();
    Ok(changed)
}

/// The change and its record, in one transaction.
async fn set_paused(ctx: &AppContext, actor: &Actor, queue: &str, paused: bool) -> Result<bool> {
    let lock = ctx.governance.lock_for_records().await?;
    let changed = async {
        lock.0.require(actor, JOBS_ADMINISTER).await?;
        let jobs = ctx.jobs.jobs();
        let mut tx = lock.begin_write().await?;
        let (action, changed) = if paused {
            (
                actions::JOB_QUEUE_PAUSE,
                jobs.pause_in(&mut tx, queue).await?,
            )
        } else {
            (
                actions::JOB_QUEUE_RESUME,
                jobs.resume_in(&mut tx, queue).await?,
            )
        };
        tx.commit().await?;
        if changed {
            lock.record(actor, action, Target::job(queue), json!({ "queue": queue }))
                .await?;
        }
        Ok(changed)
    }
    .await;
    settle(lock, changed).await
}

fn waits() -> Error {
    Error::conflict("a backup was asked for already, and waits or is being written")
}

/// Turn maintenance on, or change what `Retry-After` says while it is on. From then on it is
/// `actor`'s, not a deploy's: no deploy turns it off.
pub async fn maintenance_on(
    ctx: &AppContext,
    actor: &Actor,
    retry_after: u32,
) -> Result<Maintenance> {
    require_step_up(actor)?;
    check_retry_after(retry_after)?;
    let lock = ctx.governance.lock_for_records().await?;
    let changed = async {
        lock.0.require(actor, SITE_MAINTENANCE).await?;
        let stored = Stored::of(&lock, &ctx.kv)?;
        let known = stored.maintenance().await?;
        let state = Maintenance {
            since: known
                .as_ref()
                .and_then(|known| known.since.clone())
                .or_else(|| Some(at(ctx.clock.as_ref()))),
            retry_after,
            deploy: None,
        };
        if known.as_ref() != Some(&state) {
            stored.set_maintenance(actor, Some(&state)).await?;
        }
        Ok(state)
    }
    .await;
    let state = settle(lock, changed).await?;
    ctx.maintenance.forget();
    Ok(state)
}

/// Turn maintenance off, whoever turned it on; what was on, if it was.
pub async fn maintenance_off(ctx: &AppContext, actor: &Actor) -> Result<Option<Maintenance>> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock_for_records().await?;
    let changed = async {
        lock.0.require(actor, SITE_MAINTENANCE).await?;
        let stored = Stored::of(&lock, &ctx.kv)?;
        // What is not even JSON is removed as well (sixty-eighth review BI3). When it is the
        // database that fails, so does the removal.
        let known = stored.maintenance().await?;
        if known.is_some() {
            stored.set_maintenance(actor, None).await?;
        }
        Ok(known)
    }
    .await;
    let known = settle(lock, changed).await?;
    ctx.maintenance.forget();
    Ok(known)
}

/// Begin a deploy: its record, and maintenance on — unless a person has it on already, which
/// stays theirs. Refused while another deploy is recorded as running, unless `begin` takes over
/// from it. Needs nothing of the application but the gate, so it can come before the migrations.
pub(crate) async fn begin_deploy(
    governance: &Governance,
    kv: &KvStore,
    clock: &dyn Clock,
    actor: &Actor,
    begin: &Begin,
) -> Result<Deploy> {
    require_step_up(actor)?;
    check_retry_after(begin.retry_after)?;
    let lock = governance.lock_for_records().await?;
    let begun = async {
        lock.0.require(actor, SITE_DEPLOY).await?;
        let stored = Stored::of(&lock, kv)?;
        let before = stored.deploy().await?;
        if let Some(other) = &before
            && other.state == State::Running
            && !begin.take_over
        {
            return Err(Error::conflict(format!(
                "a deploy that began at {} has not ended: wait for it, or, if it is not running \
                 any more, give --take-over",
                other.started_at
            )));
        }
        let known = stored.maintenance().await?;
        let kept = known.as_ref().is_some_and(|known| known.deploy.is_none());
        // What a deploy that did not end well installed is still to be told apart from what the
        // site had (sixty-eighth review BI7).
        let mut installed = begin.installed.clone();
        installed.extend(
            before
                .filter(|before| before.state != State::Done)
                .map(|before| before.installed)
                .unwrap_or_default(),
        );
        let deploy = Deploy {
            run: begin.run.clone(),
            started_at: at(clock),
            ended_at: None,
            state: State::Running,
            phase: Phase::Migrations,
            error: None,
            maintenance: !kept,
            installed,
        };
        if !kept {
            let state = Maintenance {
                since: known
                    .and_then(|known| known.since)
                    .or_else(|| Some(at(clock))),
                retry_after: begin.retry_after,
                deploy: Some(begin.run.clone()),
            };
            stored.set_maintenance(actor, Some(&state)).await?;
        }
        stored.set_deploy(&deploy).await?;
        lock.record(
            actor,
            actions::DEPLOY_RUN,
            Target::of("deploy", &begin.run),
            json!({ "phase": "attempted" }),
        )
        .await?;
        Ok(deploy)
    }
    .await;
    settle(lock, begun).await
}

/// Keep with `deploy`, while it is the one that runs, the configuration documents that the
/// installation of a module has just stored: also a later deploy, should this one stop, imports
/// over them knowing whose they are.
pub(crate) async fn deploy_installed(
    governance: &Governance,
    kv: &KvStore,
    deploy: &Deploy,
) -> Result<()> {
    let lock = governance.lock_for_records().await?;
    let kept = async {
        let stored = Stored::of(&lock, kv)?;
        if let Some(mut running) = stored.deploy().await?
            && running.run == deploy.run
        {
            running.installed.clone_from(&deploy.installed);
            stored.set_deploy(&running).await?;
        }
        Ok(())
    }
    .await;
    settle(lock, kept).await
}

/// How maintenance stands once a deploy has ended ([`end_deploy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ended {
    /// Whether it is on.
    pub on: bool,
    /// Whether the deploy had turned it on and someone turned it off while the deploy ran.
    pub opened: bool,
}

/// End `deploy`: its record, its audit record and — when it succeeded and does not leave it on
/// (`turn_off`) — its own maintenance off.
///
/// No permission is asked again: the deploy was gated when it began, and its end must be
/// recorded whatever it changed.
pub(crate) async fn end_deploy(
    governance: &Governance,
    kv: &KvStore,
    clock: &dyn Clock,
    actor: &Actor,
    deploy: &Deploy,
    summary: Value,
    turn_off: bool,
) -> Result<Ended> {
    require_step_up(actor)?;
    let lock = governance.lock_for_records().await?;
    let ended = async {
        let stored = Stored::of(&lock, kv)?;
        // Another deploy took over: the record and the maintenance are its own.
        let current = stored
            .deploy()
            .await?
            .filter(|stored| stored.run == deploy.run);
        let mut on = stored.maintenance().await?;
        let opened = current.is_some() && deploy.maintenance && on.is_none();
        if let Some(current) = current {
            let ended = Deploy {
                ended_at: Some(at(clock)),
                installed: match deploy.state {
                    State::Done => std::collections::BTreeSet::new(),
                    State::Running | State::Failed => current.installed,
                },
                ..deploy.clone()
            };
            stored.set_deploy(&ended).await?;
            let own = on
                .as_ref()
                .is_some_and(|on| on.deploy.as_deref() == Some(&deploy.run));
            if turn_off && own && deploy.state == State::Done {
                stored.set_maintenance(actor, None).await?;
                on = None;
            }
        }
        let mut record = json!({
            "phase": if deploy.state == State::Done { "completed" } else { "failed" },
        });
        if deploy.state != State::Done {
            record["step"] = json!(deploy.phase);
            record["error"] = json!(deploy.error);
        }
        if !summary.is_null() {
            record["done"] = summary;
        }
        lock.record(
            actor,
            actions::DEPLOY_RUN,
            Target::of("deploy", &deploy.run),
            record,
        )
        .await?;
        Ok(Ended {
            on: on.is_some(),
            opened,
        })
    }
    .await;
    settle(lock, ended).await
}

/// Record that one-time step `step` needs doing no more: `how` says why (it ran, or `actor`
/// says so). Whether it was not recorded before.
pub(crate) async fn step_done(
    ctx: &AppContext,
    actor: &Actor,
    step: &str,
    how: deploy::How,
) -> Result<bool> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock_for_records().await?;
    let done = async {
        lock.0.require(actor, SITE_DEPLOY).await?;
        let stored = Stored::of(&lock, &ctx.kv)?;
        let key = deploy::step_key(step);
        if stored.entries.get(&key).await?.is_some() {
            return Ok(false);
        }
        let record = deploy::StepDone {
            at: at(ctx.clock.as_ref()),
            how,
        };
        stored
            .entries
            .set(
                &key,
                &serde_json::to_value(&record).map_err(Error::internal)?,
            )
            .await?;
        lock.record(
            actor,
            actions::DEPLOY_STEP,
            Target::of("step", step),
            json!({ "done": true, "how": how }),
        )
        .await?;
        Ok(true)
    }
    .await;
    settle(lock, done).await
}

/// Record that one-time step `step` is to be done again at the next deploy. Whether it was
/// recorded as done.
pub(crate) async fn step_undone(ctx: &AppContext, actor: &Actor, step: &str) -> Result<bool> {
    require_step_up(actor)?;
    let lock = ctx.governance.lock_for_records().await?;
    let undone = async {
        lock.0.require(actor, SITE_DEPLOY).await?;
        let stored = Stored::of(&lock, &ctx.kv)?;
        let key = deploy::step_key(step);
        if stored.entries.get(&key).await?.is_none() {
            return Ok(false);
        }
        stored.entries.delete(&key).await?;
        lock.record(
            actor,
            actions::DEPLOY_STEP,
            Target::of("step", step),
            json!({ "done": false }),
        )
        .await?;
        Ok(true)
    }
    .await;
    settle(lock, undone).await
}

#[cfg(test)]
mod tests {
    use corlith_auth::testing::authorized;
    use corlith_auth::{NewRole, NewUser};

    use super::*;
    use crate::governance::{Bearer, Origin, Source};

    /// An account whose one role holds `permission`, in a session that proved itself or not.
    async fn holder(ctx: &AppContext, permission: &str, stepped_up: bool) -> Actor {
        let name = format!("{}{stepped_up}", permission.replace('.', "_"));
        let role = NewRole {
            name: name.clone(),
            label: name.clone(),
            ..NewRole::default()
        };
        ctx.roles.create(&authorized(), role).await.expect("role");
        ctx.roles
            .set_permissions(&authorized(), &name, [permission])
            .await
            .expect("grant");
        let user = NewUser::new(
            &name,
            format!("{name}@example.com"),
            "correct horse battery",
        );
        let user = ctx.users.create(&authorized(), user).await.expect("user");
        ctx.users
            .assign_roles(&authorized(), user.id, [name.as_str()])
            .await
            .expect("roles");
        let principal = ctx
            .access
            .principal_for(Some(user.id))
            .await
            .expect("principal");
        Actor::for_request(
            &principal,
            Origin::testing(Bearer::Session, stepped_up)
                .with_session("0123456789abcdef".to_owned()),
            Source::Admin,
        )
    }

    /// Marking a step, asked for without the tool (whose executor and plan refuse first): the
    /// gate itself asks for the permission and the step-up, both ways.
    #[corlith_db::test]
    async fn marking_a_step_is_gated_without_its_tool(db: corlith_db::Db) {
        let app = crate::AppBuilder::testing(db).build().await.expect("built");
        let ctx = app.context();
        let step = "garden.count_beds";
        let marked = async || {
            ctx.kv
                .namespace(corlith_core::Identifier::new(maintenance::NAMESPACE).expect("name"))
                .get(&deploy::step_key(step))
                .await
                .expect("read")
                .is_some()
        };
        let allowed = holder(ctx, SITE_DEPLOY, true).await;
        let refused = [
            holder(ctx, "site.status", true).await,
            holder(ctx, SITE_DEPLOY, false).await,
        ];
        for actor in &refused {
            step_done(ctx, actor, step, deploy::How::Marked)
                .await
                .expect_err("refused");
        }
        assert!(!marked().await);
        assert!(
            step_done(ctx, &allowed, step, deploy::How::Marked)
                .await
                .expect("marked")
        );
        for actor in &refused {
            step_undone(ctx, actor, step).await.expect_err("refused");
        }
        assert!(marked().await);
        assert!(step_undone(ctx, &allowed, step).await.expect("unmarked"));
        assert!(!marked().await);
    }
}
