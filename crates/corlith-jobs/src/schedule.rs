//! Recurring jobs: cron expressions in a time zone, or fixed intervals.
//!
//! Each schedule has a row in `job_schedules` holding its next tick. Every instance runs
//! [`Jobs::run_schedules`] (the [`Worker`](crate::Worker) does so periodically); for a due
//! tick each one tries
//!
//! ```text
//! UPDATE job_schedules SET next_at = <following tick> WHERE name = ? AND next_at = <due tick>
//! ```
//!
//! and only the one whose update matched enqueues the job, in the same transaction, with
//! a unique key in the scheduler's own namespace (a digest of the producer, the
//! schedule name and the tick, which no producer-chosen key can equal). So each tick fires exactly once across any
//! number of instances, with no leader to elect. Ticks are computed from the schedule alone
//! (cron times in its zone; intervals counted from the Unix epoch), so every instance
//! computes the same ones.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use chrono_tz::Tz;
use corlith_core::{Error, Result};
use corlith_db::Timestamp;
use corlith_db::insert_ignore;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use croner::Cron;
use croner::parser::CronParser;
use serde_json::json;

use crate::hooks;
use crate::job::{Job, NewJob, Producer};
use crate::metrics::Counter;
use crate::queue::Jobs;
use crate::schema::{SCHEDULE_MAX, SPEC_MAX};

const TABLE: &str = "job_schedules";

/// When a schedule fires.
#[derive(Clone)]
pub enum Every {
    /// A cron expression (five fields, or six with seconds first), evaluated in `zone`
    /// (daylight-saving transitions follow the expression's wall-clock times).
    Cron { cron: Box<Cron>, zone: Tz },
    /// A fixed interval, counted from the Unix epoch (so `1h` fires on the hour).
    Interval(Duration),
}

impl fmt::Debug for Every {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.spec())
    }
}

impl Every {
    /// Parse a cron expression evaluated in `zone`.
    pub fn cron(expression: &str, zone: Tz) -> Result<Self> {
        let cron = CronParser::new()
            .parse(expression.trim())
            .map_err(|error| {
                Error::invalid("schedule", format!("invalid cron expression: {error}"))
            })?;
        let every = Self::Cron {
            cron: Box::new(cron),
            zone,
        };
        if every.spec().len() > SPEC_MAX {
            return Err(Error::invalid(
                "schedule",
                "the cron expression is too long",
            ));
        }
        Ok(every)
    }

    /// A cron expression evaluated in UTC.
    pub fn cron_utc(expression: &str) -> Result<Self> {
        Self::cron(expression, Tz::UTC)
    }

    /// Every `interval` (at least one second, whole microseconds).
    pub fn interval(interval: Duration) -> Result<Self> {
        if interval < Duration::from_secs(1) {
            return Err(Error::invalid(
                "schedule",
                "an interval must be at least one second",
            ));
        }
        if TimeDelta::from_std(interval).is_err() {
            return Err(Error::invalid("schedule", "the interval is too long"));
        }
        Ok(Self::Interval(interval))
    }

    /// The first tick strictly after `at`; `None` when there is none (an expression that
    /// never matches again).
    pub fn next_after(&self, at: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match self {
            Self::Cron { cron, zone } => cron
                .find_next_occurrence(&at.with_timezone(zone), false)
                .ok()
                .map(|next| next.with_timezone(&Utc)),
            Self::Interval(interval) => {
                let step = i64::try_from(interval.as_micros()).ok()?;
                let now = at.timestamp_micros();
                let next = now.div_euclid(step).checked_add(1)?.checked_mul(step)?;
                DateTime::from_timestamp_micros(next)
            }
        }
    }

    /// The timing as stored with the schedule; a change resets its next tick.
    pub(crate) fn spec(&self) -> String {
        match self {
            Self::Cron { cron, zone } => format!("cron:{}@{}", cron.pattern, zone.name()),
            Self::Interval(interval) => format!("every:{}us", interval.as_micros()),
        }
    }

    /// The shortest gap between consecutive ticks over the next `samples` ticks from `at`.
    pub(crate) fn shortest_gap(&self, at: DateTime<Utc>, samples: usize) -> Duration {
        if let Self::Interval(interval) = self {
            return *interval;
        }
        let mut shortest = Duration::MAX;
        let mut previous = self.next_after(at);
        for _ in 0..samples {
            let Some(prev) = previous else { break };
            let Some(next) = self.next_after(prev) else {
                break;
            };
            let gap = (next - prev).to_std().unwrap_or(Duration::ZERO);
            shortest = shortest.min(gap);
            previous = Some(next);
        }
        shortest
    }
}

/// What to do with ticks that passed while no instance was running the scheduler.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MissedRuns {
    /// Fire once for all of them, then continue with the next future tick.
    #[default]
    RunOnce,
    /// Fire only if the due tick is at most the schedule's grace period old; otherwise skip
    /// to the next future tick.
    Skip,
}

/// A recurring job, registered in code with [`Jobs::add_schedule`].
#[derive(Clone)]
pub struct Schedule {
    pub(crate) name: String,
    pub(crate) every: Every,
    pub(crate) job: NewJob,
    pub(crate) missed: MissedRuns,
    pub(crate) grace: Duration,
}

impl fmt::Debug for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Schedule")
            .field("name", &self.name)
            .field("every", &self.every)
            .field("job", &self.job)
            .field("missed", &self.missed)
            .finish()
    }
}

impl Schedule {
    /// Fire `job` (with default options) on `every`, as `producer`. `name` identifies the
    /// schedule across restarts and instances within the producer's namespace:
    /// dot-separated `snake_case`, like job types.
    pub fn new<J: Job>(
        producer: &Producer,
        name: impl Into<String>,
        every: Every,
        job: &J,
    ) -> Result<Self> {
        Self::with_job(name, every, NewJob::new(producer, job)?)
    }

    /// Fire a prepared [`NewJob`] (queue, priority, …) as its producer. Its unique key is
    /// replaced by the tick's, in the scheduler's own namespace.
    pub fn with_job(name: impl Into<String>, every: Every, job: NewJob) -> Result<Self> {
        let name = name.into();
        crate::job::check_type(&name).map_err(|_| {
            Error::invalid(
                "schedule",
                format!(
                    "name `{name}` must be dot-separated lower-case snake_case, at most {SCHEDULE_MAX} characters"
                ),
            )
        })?;
        job.validate()?;
        Ok(Self {
            name,
            every,
            job,
            missed: MissedRuns::default(),
            grace: Duration::from_secs(60),
        })
    }

    pub fn missed(mut self, missed: MissedRuns) -> Self {
        self.missed = missed;
        self
    }

    /// How late a tick may fire under [`MissedRuns::Skip`] (default one minute).
    pub fn grace(mut self, grace: Duration) -> Self {
        self.grace = grace;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn every(&self) -> &Every {
        &self.every
    }

    pub fn producer(&self) -> &Producer {
        &self.job.producer
    }

    /// `<producer key>/<name>`: the key of the schedule's stored row, unique across
    /// producers.
    pub fn qualified_name(&self) -> String {
        format!("{}/{}", self.job.producer.key(), self.name)
    }
}

impl Jobs {
    /// Register a schedule. Names are unique per producer (another producer's schedule of
    /// the same name is a different schedule, with its own stored row). A producer with a
    /// [`Quota`](crate::Quota) may not fire more often than its `min_schedule_interval`
    /// nor register more than `max_schedules`.
    pub fn add_schedule(&self, schedule: Schedule) -> Result<()> {
        self.check_producer(&schedule.job)?;
        let quota = self.quota(&schedule.job.producer);
        let gap = schedule.every.shortest_gap(self.clock().now(), 64);
        if gap < quota.min_schedule_interval {
            return Err(Error::invalid(
                "schedule",
                format!(
                    "fires every {}s; {} may schedule at most every {}s",
                    gap.as_secs(),
                    schedule.job.producer.key(),
                    quota.min_schedule_interval.as_secs()
                ),
            ));
        }
        let mut schedules = self
            .schedules()
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let qualified = schedule.qualified_name();
        if schedules
            .iter()
            .any(|known| known.qualified_name() == qualified)
        {
            return Err(Error::conflict(format!(
                "a schedule named `{}` is already registered",
                schedule.name
            )));
        }
        let held = schedules
            .iter()
            .filter(|known| known.job.producer == schedule.job.producer)
            .count();
        if held >= quota.max_schedules {
            return Err(Error::invalid(
                "schedule",
                format!(
                    "{} may register at most {} schedules",
                    schedule.job.producer.key(),
                    quota.max_schedules
                ),
            ));
        }
        schedules.push(Arc::new(schedule));
        Ok(())
    }

    /// Unregister every schedule of `producer` (a package being disabled). Their rows stay,
    /// so re-registering continues where they left off. Returns how many were removed.
    pub fn remove_schedules_of(&self, producer: &Producer) -> usize {
        let mut schedules = self
            .schedules()
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = schedules.len();
        schedules.retain(|schedule| &schedule.job.producer != producer);
        before - schedules.len()
    }

    /// Qualified names (`<producer key>/<name>`) of the registered schedules.
    pub fn schedule_names(&self) -> Vec<String> {
        self.registered_schedules()
            .iter()
            .map(|schedule| schedule.qualified_name())
            .collect()
    }

    fn registered_schedules(&self) -> Vec<Arc<Schedule>> {
        self.schedules()
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Fire every registered schedule whose tick is due, once per tick across all
    /// instances. Returns how many ticks this call fired. A failing schedule is logged and
    /// the others still run.
    pub async fn run_schedules(&self) -> Result<usize> {
        let mut fired = 0;
        for schedule in self.registered_schedules() {
            match self.tick(&schedule).await {
                Ok(true) => fired += 1,
                Ok(false) => {}
                Err(error) => {
                    tracing::error!(%error, schedule = %schedule.name, "running a schedule failed");
                }
            }
        }
        Ok(fired)
    }

    /// Fire `schedule` if its tick is due, without registering it: for schedules read anew each
    /// time from what declares them (a package's manifest), so none outlives its declaration.
    /// Held to its producer's shortest interval; once per tick across all instances.
    pub async fn run_schedule(&self, schedule: &Schedule) -> Result<bool> {
        self.check_producer(&schedule.job)?;
        let quota = self.quota(&schedule.job.producer);
        if schedule.every.shortest_gap(self.clock().now(), 64) < quota.min_schedule_interval {
            return Err(Error::invalid(
                "schedule",
                "fires more often than its quota",
            ));
        }
        self.tick(schedule).await
    }

    /// The next tick of `every` after `at`, or the end of time.
    fn following(every: &Every, at: DateTime<Utc>) -> Timestamp {
        Timestamp::saturating(every.next_after(at).unwrap_or(DateTime::<Utc>::MAX_UTC))
    }

    async fn tick(&self, schedule: &Schedule) -> Result<bool> {
        let now = self.now().await?;
        match self.read_tick(schedule, now).await? {
            Some(next_at) => self.fire(schedule, now, next_at).await,
            None => Ok(false),
        }
    }

    /// The tick of `schedule` stored as next (its row made, or its timing restarted, first:
    /// `None` then, as when nothing is stored).
    async fn read_tick(
        &self,
        schedule: &Schedule,
        now: DateTime<Utc>,
    ) -> Result<Option<Timestamp>> {
        let stamp = Timestamp::saturating(now);
        let spec = schedule.every.spec();
        let db = self.db();
        let row_name = schedule.qualified_name();
        let row: Option<(String, Timestamp)> = db
            .fetch_optional(
                &Query::select()
                    .columns(["spec", "next_at"])
                    .from(TABLE)
                    .and_where(Expr::col("name").eq(row_name.as_str()))
                    .to_owned(),
            )
            .await?;
        let Some((stored_spec, next_at)) = row else {
            db.execute(
                &Query::insert()
                    .into_table(TABLE)
                    .columns(["name", "spec", "next_at", "updated_at"])
                    .values([
                        row_name.as_str().into(),
                        spec.as_str().into(),
                        Self::following(&schedule.every, now).into(),
                        stamp.into(),
                    ])
                    .map_err(Error::internal)?
                    .on_conflict(insert_ignore(&["name"]))
                    .to_owned(),
            )
            .await?;
            return Ok(None);
        };
        if stored_spec != spec {
            // The timing changed in code: start over from now (compare-and-swap, so
            // instances agree).
            db.execute(
                &Query::update()
                    .table(TABLE)
                    .values([
                        ("spec", Expr::val(spec.as_str())),
                        ("next_at", Expr::val(Self::following(&schedule.every, now))),
                        ("updated_at", Expr::val(stamp)),
                    ])
                    .and_where(Expr::col("name").eq(row_name.as_str()))
                    .and_where(Expr::col("spec").eq(stored_spec.as_str()))
                    .and_where(Expr::col("next_at").eq(next_at))
                    .to_owned(),
            )
            .await?;
            return Ok(None);
        }
        Ok(Some(next_at))
    }

    /// Fire (or skip) tick `next_at` of `schedule`, read before: only if no other instance
    /// advanced it meanwhile (compare-and-swap on `next_at`), so each tick fires once across
    /// instances.
    async fn fire(
        &self,
        schedule: &Schedule,
        now: DateTime<Utc>,
        next_at: Timestamp,
    ) -> Result<bool> {
        let stamp = Timestamp::saturating(now);
        let spec = schedule.every.spec();
        let row_name = schedule.qualified_name();
        let db = self.db();
        let due = next_at.as_datetime();
        if now < due {
            return Ok(false);
        }
        let mut tx = db.begin_write().await?;
        let (_, held) = self.queues_in(&mut tx).await?;
        if held.holds(&self.queue_of(&schedule.job), schedule.job.job_type) {
            // Its tick stays due: one job follows when the queue is resumed.
            tx.rollback().await?;
            return Ok(false);
        }
        let fire = match schedule.missed {
            MissedRuns::RunOnce => true,
            MissedRuns::Skip => (now - due).to_std().unwrap_or(Duration::ZERO) <= schedule.grace,
        };
        let mut advance = Query::update();
        advance
            .table(TABLE)
            .values([
                ("next_at", Expr::val(Self::following(&schedule.every, now))),
                ("updated_at", Expr::val(stamp)),
            ])
            .and_where(Expr::col("name").eq(row_name.as_str()))
            .and_where(Expr::col("spec").eq(spec.as_str()))
            .and_where(Expr::col("next_at").eq(next_at));
        if fire {
            advance.value("last_fired_at", next_at);
        }
        if tx.execute(&advance).await? == 0 {
            // Another instance fired (or skipped) this tick.
            tx.rollback().await?;
            return Ok(false);
        }
        if !fire {
            tx.commit().await?;
            tracing::info!(schedule = %schedule.name, tick = %next_at, "skipped a missed tick");
            return Ok(false);
        }
        let job = schedule
            .job
            .clone()
            .tick_key(&schedule.name, due.timestamp_micros());
        let enqueued = match self.enqueue_in(&mut tx, job).await {
            Ok(enqueued) => enqueued,
            // Refused (quota, unknown type): this tick is lost, the schedule moves on.
            Err(error @ (Error::Validation(_) | Error::Conflict(_))) => {
                tx.commit().await?;
                tracing::error!(%error, schedule = %schedule.name, "a schedule's job was refused");
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        tx.commit().await?;
        self.wake();
        self.metrics().bump(Counter::SchedulesFired);
        self.notify(
            hooks::SCHEDULE_FIRED,
            json!({
                "schedule": schedule.name,
                "tick": next_at.to_string(),
                "job_id": enqueued.id,
            }),
        )
        .await;
        Ok(true)
    }

    /// Two instances that both read the next tick of schedule `name` before either fires it
    /// (the race the compare-and-swap exists for, made deterministic): how many of the two
    /// fired it. Twenty-fourth review Q6.
    #[cfg(feature = "testing")]
    pub async fn fire_tick_read_twice(&self, name: &str) -> Result<usize> {
        let Some(schedule) = self
            .registered_schedules()
            .into_iter()
            .find(|schedule| schedule.name == name)
        else {
            return Err(Error::invalid("name", format!("no schedule `{name}`")));
        };
        let now = self.now().await?;
        let Some(next_at) = self.read_tick(&schedule, now).await? else {
            return Ok(0);
        };
        let mut fired = 0;
        for _ in 0..2 {
            if self.fire(&schedule, now, next_at).await? {
                fired += 1;
            }
        }
        Ok(fired)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use proptest::prelude::*;

    use super::*;

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, s)
            .single()
            .expect("valid date")
    }

    #[test]
    fn cron_in_a_zone_and_across_daylight_saving() {
        let berlin: Tz = "Europe/Berlin".parse().expect("zone");
        let daily = Every::cron("30 2 * * *", berlin).expect("valid");
        // 02:30 Berlin in winter is 01:30 UTC.
        assert_eq!(
            daily.next_after(utc(2026, 1, 10, 0, 0, 0)),
            Some(utc(2026, 1, 10, 1, 30, 0))
        );
        // 2026-03-29: clocks jump from 02:00 to 03:00, so 02:30 does not exist; a
        // fixed-time job runs at the first valid time after the gap (03:00 CEST = 01:00 UTC).
        assert_eq!(
            daily.next_after(utc(2026, 3, 28, 12, 0, 0)),
            Some(utc(2026, 3, 29, 1, 0, 0))
        );
        // In summer, 02:30 CEST is 00:30 UTC.
        assert_eq!(
            daily.next_after(utc(2026, 7, 1, 12, 0, 0)),
            Some(utc(2026, 7, 2, 0, 30, 0))
        );
        assert!(daily.spec().starts_with("cron:") && daily.spec().ends_with("@Europe/Berlin"));
        assert!(format!("{daily:?}").contains("Europe/Berlin"));
        assert_eq!(
            daily.shortest_gap(utc(2026, 1, 1, 0, 0, 0), 10),
            Duration::from_secs(86_400)
        );
        assert!(Every::cron("not cron", Tz::UTC).is_err());
        assert!(Every::cron_utc("*/5 * * * *").is_ok());
        assert_eq!(
            Every::cron_utc("* * * * *")
                .expect("valid")
                .shortest_gap(utc(2026, 1, 1, 0, 0, 0), 5),
            Duration::from_secs(60)
        );
    }

    #[test]
    fn intervals_are_anchored_to_the_epoch() {
        let hourly = Every::interval(Duration::from_secs(3600)).expect("valid");
        assert_eq!(
            hourly.next_after(utc(2026, 1, 1, 10, 15, 0)),
            Some(utc(2026, 1, 1, 11, 0, 0))
        );
        assert_eq!(
            hourly.next_after(utc(2026, 1, 1, 11, 0, 0)),
            Some(utc(2026, 1, 1, 12, 0, 0)),
            "strictly after"
        );
        assert_eq!(hourly.spec(), "every:3600000000us");
        assert_eq!(
            hourly.shortest_gap(Utc::now(), 3),
            Duration::from_secs(3600)
        );
        assert!(Every::interval(Duration::from_millis(999)).is_err());
        assert!(Every::interval(Duration::MAX).is_err());
    }

    #[test]
    fn schedule_names_are_checked() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Tick;
        impl Job for Tick {
            const TYPE: &'static str = "test.tick";
        }
        let every = Every::interval(Duration::from_secs(60)).expect("valid");
        let producer = crate::ProducerMint::new()
            .module("app", crate::Grants::new())
            .expect("valid");
        assert!(Schedule::new(&producer, "Bad Name", every.clone(), &Tick).is_err());
        let schedule = Schedule::new(&producer, "cleanup.daily", every, &Tick)
            .expect("valid")
            .missed(MissedRuns::Skip)
            .grace(Duration::from_secs(5));
        assert_eq!(schedule.name(), "cleanup.daily");
        assert_eq!(schedule.missed, MissedRuns::Skip);
        assert_eq!(schedule.grace, Duration::from_secs(5));
        assert!(matches!(schedule.every(), Every::Interval(_)));
        assert_eq!(schedule.producer(), &producer);
        assert_eq!(schedule.qualified_name(), "module:app/cleanup.daily");
        assert!(format!("{schedule:?}").contains("cleanup.daily"));
    }

    fn expressions() -> impl Strategy<Value = &'static str> {
        prop::sample::select(vec![
            "* * * * *",
            "*/7 * * * *",
            "0 3 * * *",
            "30 2 * * *",
            "0 0 1 * *",
            "15 10 * * 1-5",
            "0 */6 * * *",
            "0 0 29 2 *",
            "5 4 L * *",
        ])
    }

    fn zones() -> impl Strategy<Value = Tz> {
        prop::sample::select(vec![
            Tz::UTC,
            Tz::Europe__Berlin,
            Tz::America__New_York,
            Tz::Australia__Lord_Howe,
            Tz::Asia__Kolkata,
        ])
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(200))]

        #[test]
        fn cron_ticks_strictly_increase(
            expression in expressions(),
            zone in zones(),
            start in 946_684_800_i64..4_102_444_800,
        ) {
            let every = Every::cron(expression, zone).expect("valid");
            let mut at = DateTime::from_timestamp(start, 0).expect("in range");
            for _ in 0..5 {
                let next = every.next_after(at).expect("has a next tick");
                prop_assert!(next > at);
                // Nothing between `at` and `next`: the tick after one second before `next`
                // is `next` itself.
                prop_assert_eq!(every.next_after(next - TimeDelta::seconds(1)), Some(next));
                at = next;
            }
        }

        #[test]
        fn interval_ticks_strictly_increase_by_the_interval(
            seconds in 1_u64..1_000_000,
            start in 946_684_800_000_000_i64..4_102_444_800_000_000,
        ) {
            let every = Every::interval(Duration::from_secs(seconds)).expect("valid");
            let at = DateTime::from_timestamp_micros(start).expect("in range");
            let next = every.next_after(at).expect("next");
            let after = every.next_after(next).expect("after");
            prop_assert!(next > at);
            prop_assert!((next - at).to_std().expect("positive") <= Duration::from_secs(seconds));
            prop_assert_eq!((after - next).to_std().expect("positive"), Duration::from_secs(seconds));
        }
    }
}
