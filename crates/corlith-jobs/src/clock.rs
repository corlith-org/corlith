use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Query, SelectStatement, Value as SqlValue};
use corlith_db::{Db, Dialect, Timestamp, Tx, frag};

/// A wall clock: this instance's idea of "now".
///
/// The jobs system does **not** use it for anything another instance compares: run times,
/// leases, lease recovery, backoff, schedule ticks and retention all use the database
/// server's clock ([`TimeSource`]), so instances whose clocks disagree still agree on every
/// lease (a fast clock cannot recover a live job early and run it twice). The wall clock
/// only samples upcoming schedule ticks when a schedule is registered.
pub trait Clock: Send + Sync + fmt::Debug {
    fn now(&self) -> DateTime<Utc>;
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// Where the jobs system reads "now" for everything stored or compared across instances.
#[derive(Clone)]
pub(crate) enum TimeSource {
    /// The database server's clock (SQLite: the host's, read by SQLite itself, which every
    /// process using that file shares).
    Database(Db),
    /// A clock under test control (feature `testing`).
    #[cfg_attr(not(any(test, feature = "testing")), allow(dead_code))]
    Manual(Arc<dyn Clock>),
}

impl fmt::Debug for TimeSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(_) => f.write_str("Database"),
            Self::Manual(clock) => write!(f, "Manual({clock:?})"),
        }
    }
}

impl TimeSource {
    /// The current time, from the database in its own round trip.
    pub(crate) async fn now(&self) -> Result<DateTime<Utc>> {
        match self {
            Self::Manual(clock) => Ok(clock.now()),
            Self::Database(db) => {
                let select = now_select(db.dialect())?;
                if db.dialect() == Dialect::Sqlite {
                    let (text,): (String,) = db.fetch_one(&select).await?;
                    parse_sqlite(&text)
                } else {
                    let (at,): (Timestamp,) = db.fetch_one(&select).await?;
                    Ok(at.as_datetime())
                }
            }
        }
    }

    /// The current time, read inside `tx` (so it is ordered with the transaction's other
    /// statements).
    pub(crate) async fn now_in(&self, tx: &mut Tx) -> Result<DateTime<Utc>> {
        match self {
            Self::Manual(clock) => Ok(clock.now()),
            Self::Database(_) => {
                let select = now_select(tx.dialect())?;
                if tx.dialect() == Dialect::Sqlite {
                    let (text,): (String,) = tx.fetch_one(&select).await?;
                    parse_sqlite(&text)
                } else {
                    let (at,): (Timestamp,) = tx.fetch_one(&select).await?;
                    Ok(at.as_datetime())
                }
            }
        }
    }
}

/// `SELECT <the server's current UTC time>`. Postgres: `clock_timestamp()` (the real time,
/// not the transaction start); MySQL and MariaDB: `UTC_TIMESTAMP(6)`; SQLite: an ISO text
/// with milliseconds.
fn now_select(dialect: Dialect) -> Result<SelectStatement> {
    let sql = match dialect {
        Dialect::Postgres => "clock_timestamp()",
        Dialect::MySql => "UTC_TIMESTAMP(6)",
        Dialect::Sqlite => "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
    };
    let expr = frag(dialect, sql, std::iter::empty::<SqlValue>())?;
    Ok(Query::select().expr(expr).to_owned())
}

fn parse_sqlite(text: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .map(|at| at.with_timezone(&Utc))
        .map_err(|_| Error::storage(format!("the database returned an invalid time `{text}`")))
}

/// `at + by`, saturating at the end of the storable range, as a column timestamp.
pub(crate) fn after(at: DateTime<Utc>, by: Duration) -> Timestamp {
    let later = TimeDelta::from_std(by)
        .ok()
        .and_then(|by| at.checked_add_signed(by))
        .unwrap_or(DateTime::<Utc>::MAX_UTC);
    Timestamp::saturating(later)
}

/// `at - by`, saturating at the start of the storable range.
pub(crate) fn before(at: DateTime<Utc>, by: Duration) -> Timestamp {
    let earlier = TimeDelta::from_std(by)
        .ok()
        .and_then(|by| at.checked_sub_signed(by))
        .unwrap_or(DateTime::<Utc>::MIN_UTC);
    Timestamp::saturating(earlier)
}

/// Whole milliseconds of `duration`, saturating.
pub(crate) fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_saturates() {
        let now = SystemClock.now();
        assert!(after(now, Duration::from_secs(1)).as_datetime() > now - TimeDelta::seconds(1));
        assert_eq!(
            after(now, Duration::MAX),
            Timestamp::saturating(DateTime::<Utc>::MAX_UTC)
        );
        assert_eq!(
            before(now, Duration::MAX),
            Timestamp::saturating(DateTime::<Utc>::MIN_UTC)
        );
        assert!(before(now, Duration::from_secs(1)).as_datetime() < now);
        assert_eq!(millis(Duration::from_secs(2)), 2000);
        assert_eq!(millis(Duration::MAX), i64::MAX);
    }

    #[test]
    fn sqlite_times_parse_and_fragments_render() {
        let at = parse_sqlite("2026-12-11T10:20:30.456Z").expect("valid");
        assert_eq!(at.timestamp_subsec_millis(), 456);
        assert!(parse_sqlite("yesterday").is_err());
        for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
            assert!(now_select(dialect).is_ok(), "{dialect:?}");
        }
        let manual = TimeSource::Manual(Arc::new(SystemClock));
        assert!(format!("{manual:?}").starts_with("Manual"));
    }
}
