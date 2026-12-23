//! Schedules on every backend: exactly one firing per tick across instances, missed-run
//! policies, time zones, timing changes and package limits. Time is a manual clock.

mod common;

use std::time::Duration;

use chrono::{TimeZone, Utc};
use common::{Action, Log, Task, count, fixture, register};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_jobs::{
    Every, Grants, JobFilter, JobState, Jobs, MissedRuns, NewJob, Producer, Schedule, hooks,
};

fn every_minute(producer: &Producer, name: &str) -> Schedule {
    Schedule::new(
        producer,
        name,
        Every::interval(Duration::from_secs(60)).expect("valid"),
        &Task::new(1, Action::Succeed),
    )
    .expect("valid")
}

#[corlith_db::test]
async fn each_tick_fires_exactly_once_across_instances(db: Db) {
    let f = fixture(db.clone()).await;
    // Four instances of the application, all running the scheduler, sharing the clock.
    // Each instance has its own mint, and so its own `module:app` producer.
    let mut instances = vec![(f.jobs.clone(), f.app.clone())];
    for _ in 0..3 {
        let (jobs, mint) = Jobs::builder(db.clone())
            .manual_time(f.clock.shared())
            .build();
        register(&jobs, &Log::default());
        let app = mint
            .module("app", common::app_grants())
            .expect("valid producer");
        instances.push((jobs, app));
    }
    for (jobs, app) in &instances {
        jobs.add_schedule(every_minute(app, "report.minutely"))
            .expect("registers");
    }
    let instances: Vec<Jobs> = instances.into_iter().map(|(jobs, _)| jobs).collect();
    let run_all = || futures::future::join_all(instances.iter().map(|jobs| jobs.run_schedules()));
    // The first run creates the schedule's row; nothing is due yet.
    let fired: usize = run_all().await.into_iter().map(|r| r.expect("runs")).sum();
    assert_eq!(fired, 0);
    for tick in 1..=6 {
        f.clock.advance(Duration::from_secs(60));
        // Every instance tries, several times; exactly one fires the tick.
        let mut fired = 0;
        for _ in 0..3 {
            fired += run_all()
                .await
                .into_iter()
                .map(|r| r.expect("runs"))
                .sum::<usize>();
        }
        assert_eq!(fired, 1, "tick {tick}");
        assert_eq!(count(&f.db, None).await, tick);
    }
    let fired_hooks = f.hooks.named(hooks::SCHEDULE_FIRED);
    let keys: std::collections::HashSet<_> = f
        .jobs
        .list(&JobFilter::default())
        .await
        .expect("lists")
        .into_iter()
        .map(|job| job.unique_key.expect("tick key"))
        .collect();
    assert_eq!(keys.len(), 6, "one job per tick");
    assert!(
        keys.iter().all(|k| k.starts_with("s:") && k.len() == 66),
        "keys in the scheduler's namespace"
    );
    // Only instance 0 has the recording hook bus; it saw only its own firings.
    assert!(fired_hooks.len() <= 6);
    let total: u64 = instances
        .iter()
        .map(|jobs| jobs.metrics().snapshot().schedules_fired)
        .sum();
    assert_eq!(total, 6);
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 6);
}

#[corlith_db::test]
async fn missed_ticks_run_once_or_are_skipped(db: Db) {
    let f = fixture(db).await;
    f.jobs
        .add_schedule(every_minute(&f.app, "catch.up"))
        .expect("registers");
    f.jobs
        .add_schedule(
            every_minute(&f.app, "on.time.only")
                .missed(MissedRuns::Skip)
                .grace(Duration::from_secs(5)),
        )
        .expect("registers");
    assert_eq!(f.jobs.run_schedules().await.expect("runs"), 0);
    // Ten minutes with no scheduler running.
    f.clock.advance(Duration::from_secs(600));
    assert_eq!(
        f.jobs.run_schedules().await.expect("runs"),
        1,
        "only catch.up"
    );
    assert_eq!(
        f.jobs.run_schedules().await.expect("runs"),
        0,
        "once, not ten times"
    );
    // The next tick, on time: both fire.
    f.clock.advance(Duration::from_secs(60));
    assert_eq!(f.jobs.run_schedules().await.expect("runs"), 2);
    // Within the grace period, a Skip schedule still fires.
    f.clock.advance(Duration::from_secs(63));
    assert_eq!(f.jobs.run_schedules().await.expect("runs"), 2);
    assert_eq!(count(&f.db, None).await, 5);
}

#[corlith_db::test]
async fn cron_schedules_follow_their_time_zone(db: Db) {
    let f = fixture(db).await;
    let berlin: chrono_tz::Tz = "Europe/Berlin".parse().expect("zone");
    let start = Utc
        .with_ymd_and_hms(2026, 7, 1, 12, 0, 0)
        .single()
        .expect("valid");
    f.clock.set(start);
    let job = NewJob::new(&f.app, &Task::new(9, Action::Succeed))
        .expect("serializes")
        .queue("nightly")
        .priority(7);
    f.jobs
        .add_schedule(
            Schedule::with_job(
                "cleanup.nightly",
                Every::cron("0 3 * * *", berlin).expect("valid"),
                job,
            )
            .expect("valid"),
        )
        .expect("registers");
    assert_eq!(f.jobs.schedule_names(), ["module:app/cleanup.nightly"]);
    f.jobs.run_schedules().await.expect("runs");
    // 03:00 in Berlin in July is 01:00 UTC.
    f.clock.set(
        Utc.with_ymd_and_hms(2026, 7, 2, 0, 59, 59)
            .single()
            .expect("valid"),
    );
    assert_eq!(f.jobs.run_schedules().await.expect("runs"), 0);
    f.clock.set(
        Utc.with_ymd_and_hms(2026, 7, 2, 1, 0, 0)
            .single()
            .expect("valid"),
    );
    assert_eq!(f.jobs.run_schedules().await.expect("runs"), 1);
    let jobs = f.jobs.list(&JobFilter::default()).await.expect("lists");
    assert_eq!(jobs.len(), 1);
    assert_eq!((jobs[0].queue.as_str(), jobs[0].priority), ("nightly", 7));
    let fired = f.hooks.named(hooks::SCHEDULE_FIRED);
    assert_eq!(fired[0]["schedule"], "cleanup.nightly");
    assert_eq!(fired[0]["tick"], "2026-07-02T01:00:00.000000Z");
    assert_eq!(fired[0]["job_id"], serde_json::json!(jobs[0].id));
}

#[corlith_db::test]
async fn a_changed_timing_restarts_from_now(db: Db) {
    let f = fixture(db.clone()).await;
    f.jobs
        .add_schedule(every_minute(&f.app, "sync.feed"))
        .expect("registers");
    f.jobs.run_schedules().await.expect("runs");
    // A new release changes the schedule to hourly.
    let (upgraded, mint) = Jobs::builder(db).manual_time(f.clock.shared()).build();
    register(&upgraded, &Log::default());
    let app = mint
        .module("app", common::app_grants())
        .expect("valid producer");
    upgraded
        .add_schedule(
            Schedule::new(
                &app,
                "sync.feed",
                Every::interval(Duration::from_secs(3600)).expect("valid"),
                &Task::new(1, Action::Succeed),
            )
            .expect("valid"),
        )
        .expect("registers");
    assert_eq!(upgraded.run_schedules().await.expect("runs"), 0);
    let (spec, next_at): (String, corlith_db::Timestamp) =
        f.db.fetch_one(
            &Query::select()
                .columns(["spec", "next_at"])
                .from("job_schedules")
                .and_where(Expr::col("name").eq("module:app/sync.feed"))
                .to_owned(),
        )
        .await
        .expect("row");
    assert_eq!(spec, "every:3600000000us");
    assert_eq!(next_at.as_datetime().timestamp() % 3600, 0, "on the hour");
    f.clock.advance(Duration::from_secs(120));
    assert_eq!(
        upgraded.run_schedules().await.expect("runs"),
        0,
        "no longer minutely"
    );
}

#[corlith_db::test]
async fn package_schedules_are_limited_and_removable(db: Db) {
    let f = fixture(db).await;
    let package = f
        .mint
        .package("weather", Grants::new().job::<Task>())
        .expect("valid");
    let schedule = |name: &str, seconds: u64| {
        Schedule::with_job(
            name,
            Every::interval(Duration::from_secs(seconds)).expect("valid"),
            NewJob::new(&package, &Task::new(1, Action::Succeed)).expect("serializes"),
        )
        .expect("valid")
    };
    let error = f
        .jobs
        .add_schedule(schedule("weather.fast", 60))
        .expect_err("faster than the package minimum");
    assert!(matches!(error, Error::Validation(_)));
    let cron = Schedule::with_job(
        "weather.cron",
        Every::cron_utc("*/1 * * * *").expect("valid"),
        NewJob::new(&package, &Task::new(1, Action::Succeed)).expect("serializes"),
    )
    .expect("valid");
    assert!(
        f.jobs.add_schedule(cron).is_err(),
        "cron gaps are checked too"
    );
    f.jobs
        .add_schedule(schedule("weather.slow", 600))
        .expect("allowed");
    assert!(matches!(
        f.jobs.add_schedule(schedule("weather.slow", 900)),
        Err(Error::Conflict(_))
    ));
    // A module's schedule may be fast.
    f.jobs
        .add_schedule(every_minute(&f.app, "module.fast"))
        .expect("modules have no quota");
    assert_eq!(f.jobs.remove_schedules_of(&package), 1);
    assert_eq!(f.jobs.schedule_names(), ["module:app/module.fast"]);
}

#[corlith_db::test]
async fn a_refused_job_loses_its_tick_but_the_schedule_moves_on(db: Db) {
    let f = fixture(db.clone()).await;
    // Built by an instance that registered the schedule but not its job's handler.
    let (partial, mint) = Jobs::builder(db).manual_time(f.clock.shared()).build();
    let app = mint
        .module("app", common::app_grants())
        .expect("valid producer");
    partial
        .add_schedule(every_minute(&app, "orphan.job"))
        .expect("registers");
    partial.run_schedules().await.expect("runs");
    f.clock.advance(Duration::from_secs(60));
    assert_eq!(partial.run_schedules().await.expect("runs"), 0);
    assert_eq!(count(&f.db, None).await, 0);
    // The tick was consumed: a complete instance does not fire it again.
    f.jobs
        .add_schedule(every_minute(&f.app, "orphan.job"))
        .expect("registers");
    assert_eq!(f.jobs.run_schedules().await.expect("runs"), 0);
    f.clock.advance(Duration::from_secs(60));
    assert_eq!(f.jobs.run_schedules().await.expect("runs"), 1);
    let jobs = f.jobs.list(&JobFilter::default()).await.expect("lists");
    assert_eq!(jobs[0].state, JobState::Pending);
}

/// Twenty-fourth review Q6: the compare-and-swap that makes each tick fire once, shown
/// deterministically on every backend. Two instances read the same due tick before either fires
/// it — the interleaving a concurrent test reaches only by chance — and exactly one fires it:
/// the other's advance finds `next_at` moved and changes nothing.
#[corlith_db::test]
async fn of_two_instances_that_read_one_tick_exactly_one_fires_it(db: Db) {
    let f = fixture(db).await;
    f.jobs
        .add_schedule(every_minute(&f.app, "report.raced"))
        .expect("registers");
    // The first run makes the schedule's row; nothing is due yet.
    assert_eq!(f.jobs.run_schedules().await.expect("runs"), 0);
    for tick in 1..=3 {
        f.clock.advance(Duration::from_secs(60));
        assert_eq!(
            f.jobs
                .fire_tick_read_twice("report.raced")
                .await
                .expect("fires"),
            1,
            "Q6: tick {tick} fired by both instances that read it"
        );
        assert_eq!(count(&f.db, None).await, tick);
    }
    assert_eq!(f.hooks.named(hooks::SCHEDULE_FIRED).len(), 3);
}

/// Schedules read anew each time (a plugin's manifest) are held to the same shortest interval,
/// fire once per tick, and leave with their producer, whose name another's may begin with.
#[corlith_db::test]
async fn unregistered_schedules_are_limited_and_leave_with_their_producer(db: Db) {
    let f = fixture(db).await;
    let producer = |id: &str| {
        f.mint
            .package(id, Grants::new().job::<Task>())
            .expect("valid")
    };
    let (gone, stays) = (producer("weather"), producer("weather_two"));
    let schedule = |producer: &Producer, seconds: u64| {
        Schedule::with_job(
            "look",
            Every::interval(Duration::from_secs(seconds)).expect("valid"),
            NewJob::new(producer, &Task::new(1, Action::Succeed)).expect("serializes"),
        )
        .expect("valid")
    };
    let error = f
        .jobs
        .run_schedule(&schedule(&gone, 60))
        .await
        .expect_err("faster than the package minimum");
    assert!(matches!(error, Error::Validation(_)));
    for producer in [&gone, &stays] {
        let hourly = schedule(producer, 3_600);
        assert!(!f.jobs.run_schedule(&hourly).await.expect("first seen"));
    }
    f.clock.advance(Duration::from_secs(3_600));
    for producer in [&gone, &stays] {
        let hourly = schedule(producer, 3_600);
        assert!(f.jobs.run_schedule(&hourly).await.expect("fires"));
        assert!(!f.jobs.run_schedule(&hourly).await.expect("once"));
    }
    assert_eq!(f.jobs.forget_producer(&f.db, &gone).await.expect("goes"), 1);
    let left = f.jobs.list(&JobFilter::default()).await.expect("lists");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].producer, "package:weather_two");
}
