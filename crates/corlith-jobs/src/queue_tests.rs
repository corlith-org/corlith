//! What a transition does with a job that changed between the reading and the writing: each step
//! is called by itself with what it read before, so no test waits for luck.

use corlith_db::sea_query::SimpleExpr;
use serde::{Deserialize, Serialize};

use super::*;
use crate::admin::CancelOutcome;
use crate::attempts::ATTEMPTS_TABLE;
use crate::claim::Turn;
use crate::job::Grants;
use crate::pause::{QUEUES_TABLE, QueueRow};
use crate::testing::ManualClock;

const LEASE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Work;

impl Job for Work {
    const TYPE: &'static str = "test.work";
}

struct Site {
    jobs: Jobs,
    app: Producer,
    clock: ManualClock,
    ran: Arc<std::sync::atomic::AtomicU32>,
}

impl Site {
    async fn new(db: Db) -> Self {
        db.migrate(crate::SCHEMA).await.expect("migrates");
        let clock = ManualClock::new();
        let (jobs, mint) = Jobs::builder(db).manual_time(clock.shared()).build();
        let ran = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let runs = Arc::clone(&ran);
        jobs.register::<Work, _>(move |_: Work, _: JobContext| {
            runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async { Err(JobError::retry("no answer")) }
        })
        .expect("registers");
        let app = mint
            .module("app", Grants::new().job::<Work>())
            .expect("valid");
        Self {
            jobs,
            app,
            clock,
            ran,
        }
    }

    async fn enqueue(&self) -> Uuid {
        let job = NewJob::new(&self.app, &Work).expect("serializes");
        self.jobs.enqueue(job).await.expect("enqueues").id
    }

    async fn claim(&self, worker: &str) -> Vec<Claimed> {
        self.jobs
            .claim(worker, Some("default"), 1, LEASE)
            .await
            .expect("claims")
    }

    async fn state(&self, id: Uuid) -> JobState {
        let info = self.jobs.get(id).await.expect("reads").expect("there");
        info.state
    }

    async fn set(&self, id: Uuid, column: &'static str, value: impl Into<SimpleExpr>) {
        let update = Query::update()
            .table(TABLE)
            .value(column, value)
            .and_where(Expr::col("id").eq(id))
            .to_owned();
        assert_eq!(self.jobs.db().execute(&update).await.expect("writes"), 1);
    }

    /// A job whose worker went away, as a recovery read it, and when.
    async fn lost(&self) -> (Claimed, ExpiredRow, Timestamp) {
        self.enqueue().await;
        let claimed = self.claim("gone").await.pop().expect("there is one");
        self.clock.advance(LEASE * 2);
        let stamp = self.jobs.stamp().await.expect("reads");
        let mut expired = self.jobs.expired(stamp).await.expect("reads");
        assert_eq!(expired.len(), 1);
        (claimed, expired.pop().expect("one"), stamp)
    }

    async fn attempts(&self) -> i64 {
        let mut select = Query::select();
        select
            .expr(Func::count(Expr::col(Asterisk)))
            .from(ATTEMPTS_TABLE);
        let (count,): (i64,) = self.jobs.db().fetch_one(&select).await.expect("counts");
        count
    }
}

/// Eighty-second review BW2.
#[corlith_db::test]
async fn a_job_cancelled_after_a_recovery_read_it_is_cancelled(db: Db) {
    let site = Site::new(db).await;
    let (claimed, read, stamp) = site.lost().await;
    let asked = site.jobs.cancel(claimed.id).await.expect("cancels");
    assert_eq!(asked, CancelOutcome::Requested);
    assert!(site.jobs.recover(&read, stamp).await.expect("recovers"));
    assert_eq!(site.state(claimed.id).await, JobState::Cancelled);
    assert!(site.claim("next").await.is_empty());
}

/// Whatever a worker puts a job back for, or gives it up, a cancellation asked for by then holds.
#[corlith_db::test]
async fn a_cancelled_job_is_not_put_back(db: Db) {
    let site = Site::new(db).await;
    for (outcome, failed) in [
        (Outcome::Released, 0),
        (Outcome::Failed(JobError::Defer(LEASE)), 0),
        (Outcome::Failed(JobError::retry("no answer")), 1),
        (Outcome::TimedOut, 1),
        (Outcome::Panicked, 1),
        (Outcome::Failed(JobError::permanent("no")), 1),
    ] {
        let id = site.enqueue().await;
        let before = site.attempts().await;
        let claimed = site.claim("here").await.pop().expect("there is one");
        let asked = site.jobs.cancel(id).await.expect("cancels");
        assert_eq!(asked, CancelOutcome::Requested);
        let became = site.jobs.record(&claimed, outcome.clone(), None).await;
        assert_eq!(became, Outcome::Cancelled, "{outcome:?}");
        assert_eq!(site.state(id).await, JobState::Cancelled, "{outcome:?}");
        assert_eq!(site.attempts().await - before, failed, "{outcome:?}");
        site.clock.advance(LEASE * 1000);
        assert!(site.claim("next").await.is_empty(), "{outcome:?}");
    }
    // The type is not known here: put back by whoever runs it.
    let id = site.enqueue().await;
    let claimed = site.claim("here").await.pop().expect("there is one");
    site.jobs.cancel(id).await.expect("cancels");
    let (other, _) = Jobs::builder(site.jobs.db().clone())
        .manual_time(site.clock.shared())
        .build();
    let became = other.execute(claimed, Supervision::default()).await;
    assert_eq!(became, Outcome::Cancelled);
    assert_eq!(site.state(id).await, JobState::Cancelled);
    // One that did its work has done it.
    let id = site.enqueue().await;
    let claimed = site.claim("here").await.pop().expect("there is one");
    site.jobs.cancel(id).await.expect("cancels");
    site.jobs.record(&claimed, Outcome::Succeeded, None).await;
    assert_eq!(site.state(id).await, JobState::Succeeded);
}

/// An older version put it back and left the flag: it is ended, not run, and what is due behind it
/// is found.
#[corlith_db::test]
async fn a_waiting_job_with_the_flag_is_ended_by_the_claim(db: Db) {
    let site = Site::new(db).await;
    let mut flagged = Vec::new();
    for _ in 0..3 {
        let id = site.enqueue().await;
        site.set(id, "cancel_requested", true).await;
        flagged.push(id);
    }
    let last = site.enqueue().await;
    let report = site.jobs.run_due(10).await.expect("runs");
    assert_eq!((report.again_later, report.ended), (1, 0));
    for id in flagged {
        let info = site.jobs.get(id).await.expect("reads").expect("there");
        assert_eq!((info.state, info.attempts), (JobState::Cancelled, 0));
        assert!(info.finished_at.is_some() && info.lease_expires_at.is_none());
        // Tried again by hand, it is wanted again.
        site.jobs.retry(id).await.expect("retries");
    }
    assert_eq!(site.state(last).await, JobState::Pending);
    assert_eq!(site.ran.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(site.jobs.run_due(10).await.expect("runs").again_later, 3);
}

/// Another recovery was faster and the job runs again, with another worker that is late as well:
/// what the first reading says is of an attempt that is over.
#[corlith_db::test]
async fn a_recovery_leaves_the_next_claim_of_the_job_alone(db: Db) {
    let site = Site::new(db).await;
    let (first, read, stamp) = site.lost().await;
    assert!(site.jobs.recover(&read, stamp).await.expect("recovers"));
    let second = site.claim("second").await.pop().expect("there is one");
    assert_eq!(second.id, first.id);
    site.clock.advance(LEASE * 2);
    let later = site.jobs.stamp().await.expect("reads");
    assert!(!site.jobs.recover(&read, later).await.expect("looks"));
    assert_eq!(site.state(first.id).await, JobState::Running);
    assert_eq!(site.attempts().await, 1);
}

/// The worker was only slow, and renewed its lease in time.
#[corlith_db::test]
async fn a_recovery_leaves_a_renewed_lease_alone(db: Db) {
    let site = Site::new(db).await;
    let (claimed, read, stamp) = site.lost().await;
    let beat = site.jobs.heartbeat(&claimed, LEASE).await.expect("beats");
    assert_eq!(beat, Beat::Alive);
    assert!(!site.jobs.recover(&read, stamp).await.expect("looks"));
    assert_eq!(site.state(claimed.id).await, JobState::Running);
    assert_eq!(site.attempts().await, 0);
}

/// Every end of a job clears its lease, so only a row written by something else can have both; it
/// is not begun again either.
#[corlith_db::test]
async fn a_recovery_leaves_a_finished_job_alone(db: Db) {
    let site = Site::new(db).await;
    let (claimed, read, stamp) = site.lost().await;
    site.set(claimed.id, "state", "succeeded").await;
    assert!(!site.jobs.recover(&read, stamp).await.expect("looks"));
    assert_eq!(site.state(claimed.id).await, JobState::Succeeded);
}

/// A job chosen without a lock may have run since and wait for its next attempt.
#[corlith_db::test]
async fn a_claim_locks_only_what_is_due_and_waits_still(db: Db) {
    let site = Site::new(db).await;
    let ids = [
        site.enqueue().await,
        site.enqueue().await,
        site.enqueue().await,
    ];
    let now = site.jobs.now().await.expect("reads");
    site.set(ids[0], "run_at", clock::after(now, LEASE)).await;
    site.set(ids[1], "state", "running").await;
    let mut tx = site.jobs.db().begin_write().await.expect("begins");
    let locked = Jobs::lock(&mut tx, &ids, Timestamp::saturating(now))
        .await
        .expect("locks");
    tx.rollback().await.expect("ends");
    assert_eq!(locked, [ids[2]]);
}

/// Of two claims that began at the same turn, the later one does not move it back.
#[corlith_db::test]
async fn a_turn_that_moved_since_is_left(db: Db) {
    let site = Site::new(db).await;
    let row = |turn: Option<&str>| QueueRow {
        queue: "packages".to_owned(),
        paused_at: None,
        turn: turn.map(ToOwned::to_owned),
    };
    // What the claim had read, what it gives the turn to, and who has it then.
    for (was, now, then) in [
        (None, "b", "b"),
        (None, "c", "b"),
        (Some(row(None)), "c", "b"),
        (Some(row(Some("a"))), "c", "b"),
        (Some(row(Some("b"))), "d", "d"),
    ] {
        let mut tx = site.jobs.db().begin_write().await.expect("begins");
        let turn = Turn {
            queue: "packages".to_owned(),
            was: was.clone(),
            now: now.to_owned(),
        };
        Jobs::end_turn(&mut tx, turn).await.expect("ends");
        tx.commit().await.expect("commits");
        let (turn,): (Option<String>,) = site
            .jobs
            .db()
            .fetch_one(
                &Query::select()
                    .column("turn")
                    .from(QUEUES_TABLE)
                    .and_where(Expr::col("queue").eq("packages"))
                    .to_owned(),
            )
            .await
            .expect("reads");
        assert_eq!(turn.as_deref(), Some(then), "{was:?} to {now}");
    }
}

/// Two claims can deadlock over the index both move their jobs in, on MariaDB at least. The one
/// that is given up is made again, whole: nothing of the first is left (eighty-second review BW12).
#[corlith_db::test]
async fn a_claim_the_storage_gave_up_is_made_again(db: Db) {
    let site = Site::new(db).await;
    let id = site.enqueue().await;
    let give_up = |times| {
        let left = &site.jobs.inner.claims_given_up;
        left.store(times, std::sync::atomic::Ordering::SeqCst);
    };
    give_up(2);
    let claimed = site.claim("one").await.pop().expect("claimed after all");
    assert_eq!((claimed.id, claimed.attempt), (id, 1));

    // It is not made again for ever, and the job waits as before.
    site.enqueue().await;
    give_up(STORAGE_ATTEMPTS + 5);
    let refused = site.jobs.claim("two", Some("default"), 1, LEASE).await;
    assert!(matches!(refused, Err(Error::Storage(_))));
    give_up(0);
    let claimed = site.claim("two").await.pop().expect("still there");
    assert_eq!(claimed.attempt, 1);
}

/// An attempt that finds there is nothing to do ends its job as cancelled: with the reason, which
/// says no more than an error may, and without a failure.
#[corlith_db::test]
async fn a_dropped_job_is_cancelled_with_its_reason(db: Db) {
    let site = Site::new(db).await;
    let id = site.enqueue().await;
    let claimed = site.claim("one").await.pop().expect("there is one");
    let why = JobError::Dropped("ann@example.com asked too often".to_owned());
    let outcome = site.jobs.record(&claimed, Outcome::Failed(why), None).await;
    assert!(matches!(outcome, Outcome::Failed(JobError::Dropped(_))));
    let info = site.jobs.get(id).await.expect("reads").expect("there");
    assert_eq!(info.state, JobState::Cancelled);
    let why = info.last_error.expect("a reason");
    assert!(
        why.contains("asked too often") && !why.contains("ann"),
        "{why}"
    );
    assert_eq!(site.attempts().await, 0, "nothing failed");
    assert_eq!(site.jobs.metrics().snapshot().dead, 0);
}

fn context(site: &Site, claimed: &Claimed) -> JobContext {
    JobContext {
        id: claimed.id,
        job_type: claimed.job_type.clone(),
        queue: claimed.queue.clone(),
        attempt: claimed.attempt,
        max_attempts: claimed.max_attempts,
        cancel: watch::channel(false).1,
        token: claimed.token,
        effects: Some(Effects {
            db: site.jobs.db().clone(),
        }),
        time: site.jobs.inner.time.clone(),
    }
}

/// What an attempt keeps is there for the next one, and an attempt that lost its lease keeps
/// nothing.
#[corlith_db::test]
async fn an_attempt_leaves_word_for_the_next(db: Db) {
    let site = Site::new(db).await;
    site.enqueue().await;
    let first = site.claim("one").await.pop().expect("there is one");
    let ctx = context(&site, &first);
    ctx.keep(&json!({ "counted": true })).await.expect("kept");
    site.jobs
        .record(&first, Outcome::Failed(JobError::Defer(LEASE)), None)
        .await;
    site.clock.advance(LEASE * 2);
    let next = site.claim("two").await.pop().expect("due again");
    assert_eq!(next.payload, json!({ "counted": true }));
    let info = site.jobs.get(next.id).await.expect("reads").expect("there");
    assert_eq!(info.payload_bytes, 16);

    let late = ctx.keep(&json!({ "counted": false })).await;
    assert!(matches!(late, Err(JobError::Retry(_))));
    site.jobs
        .record(&next, Outcome::Failed(JobError::Defer(LEASE)), None)
        .await;
    site.clock.advance(LEASE * 2);
    let last = site.claim("three").await.pop().expect("due again");
    assert_eq!(last.payload, json!({ "counted": true }));
}

/// A job that took another key since it was looked up as the holder of one keeps that other key:
/// only the key asked for changes hands.
#[corlith_db::test]
async fn a_job_that_has_another_key_by_now_keeps_it(db: Db) {
    let site = Site::new(db.clone()).await;
    let holder = site.enqueue().await;
    site.set(holder, "unique_key", "its other key").await;
    let taker = site.enqueue().await;
    let (done, stale) = (Arc::new(std::sync::Mutex::new(false)), db.clone());
    let says = Arc::clone(&done);
    let (jobs, _) = Jobs::builder(db.clone())
        .manual_time(site.clock.shared())
        .build();
    jobs.register::<Work, _>(move |_: Work, ctx: JobContext| {
        let (db, done) = (stale.clone(), Arc::clone(&says));
        async move {
            if ctx.id() == taker {
                let mut tx = db.begin_write().await?;
                ctx.hand_over(&mut tx, Some(holder), "the key").await?;
                tx.commit().await?;
                *done.lock().expect("done") = true;
            }
            Err(JobError::Defer(LEASE))
        }
    })
    .expect("registers");
    jobs.run_due(10).await.expect("runs");
    assert!(*done.lock().expect("done"));
    for (id, key) in [(holder, "its other key"), (taker, "the key")] {
        let held = Query::select()
            .column("unique_key")
            .from(TABLE)
            .and_where(Expr::col("id").eq(id))
            .to_owned();
        let (held,): (Option<String>,) = db.fetch_one(&held).await.expect("reads");
        assert_eq!(held.as_deref(), Some(key));
    }
}
