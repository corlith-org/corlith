use std::fmt;

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, SubsecRound, TimeDelta, Utc};
use corlith_core::{Error, Result};
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::mysql::{MySql, MySqlTypeInfo, MySqlValueRef};
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef, Postgres};
use sqlx::sqlite::{Sqlite, SqliteArgumentsBuffer, SqliteTypeInfo, SqliteValueRef};
use sqlx::{Decode, Encode, Type};

/// A UTC instant stored in a column, identical on every backend.
///
/// * Truncated to whole microseconds on construction, so a value reads back equal to what
///   was written (Postgres `timestamptz` and MySQL `DATETIME(6)` keep microseconds).
/// * Limited to the years 1000–9999, the range every backend can store.
/// * On SQLite it is the fixed-width text `YYYY-MM-DDTHH:MM:SS.ffffffZ`, so byte order is
///   time order. (sqlx's own `DateTime` encoding there is variable width.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(DateTime<Utc>);

/// `strftime` pattern of the SQLite text form.
const TEXT_FORMAT: &str = "%Y-%m-%dT%H:%M:%S%.6fZ";
/// Length of the SQLite text form.
pub(crate) const TEXT_LEN: usize = 27;

impl Timestamp {
    /// The current time, truncated to microseconds.
    pub fn now() -> Self {
        Self(Utc::now().trunc_subsecs(6))
    }

    /// Truncate to microseconds; fails outside the years 1000–9999.
    pub fn from_datetime(at: DateTime<Utc>) -> Result<Self> {
        if (1000..=9999).contains(&at.year()) {
            Ok(Self(at.trunc_subsecs(6)))
        } else {
            Err(Error::invalid(
                "timestamp",
                "must be between the years 1000 and 9999",
            ))
        }
    }

    /// [`from_datetime`](Self::from_datetime), clamped into the years 1000–9999 instead of
    /// failing: for computed bounds such as "never expires" or "since the beginning".
    pub fn saturating(at: DateTime<Utc>) -> Self {
        Self::from_datetime(at).unwrap_or_else(|_| {
            let (year, month, day, micros) = if at.year() < 1000 {
                (1000, 1, 1, 0)
            } else {
                (9999, 12, 31, 86_399_999_999)
            };
            let edge = NaiveDate::from_ymd_opt(year, month, day)
                .and_then(|date| date.and_hms_opt(0, 0, 0))
                .map(|start| start.and_utc() + TimeDelta::microseconds(micros))
                .unwrap_or(DateTime::UNIX_EPOCH);
            Self(edge)
        })
    }

    pub fn as_datetime(&self) -> DateTime<Utc> {
        self.0
    }

    /// The fixed-width text form used on SQLite.
    pub fn to_text(&self) -> String {
        self.0.format(TEXT_FORMAT).to_string()
    }

    /// Parse the fixed-width text form, the only form this type writes on SQLite.
    pub fn parse_text(text: &str) -> Result<Self> {
        if text.len() != TEXT_LEN {
            return Err(Error::invalid("timestamp", "not a stored timestamp"));
        }
        NaiveDateTime::parse_from_str(text, TEXT_FORMAT)
            .map_err(|_| Error::invalid("timestamp", "not a stored timestamp"))
            .and_then(|naive| Self::from_datetime(naive.and_utc()))
    }
}

impl TryFrom<DateTime<Utc>> for Timestamp {
    type Error = Error;

    fn try_from(at: DateTime<Utc>) -> Result<Self> {
        Self::from_datetime(at)
    }
}

impl From<Timestamp> for DateTime<Utc> {
    fn from(at: Timestamp) -> Self {
        at.0
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_text())
    }
}

/// Bound into sea-query statements as a UTC datetime; the execution boundary rewrites it to
/// the fixed-width text on SQLite (see `exec`).
impl From<Timestamp> for sea_query::Value {
    fn from(at: Timestamp) -> Self {
        sea_query::Value::ChronoDateTimeUtc(Some(at.0))
    }
}

impl sea_query::Nullable for Timestamp {
    fn null() -> sea_query::Value {
        sea_query::Value::ChronoDateTimeUtc(None)
    }
}

impl Type<Postgres> for Timestamp {
    fn type_info() -> PgTypeInfo {
        <DateTime<Utc> as Type<Postgres>>::type_info()
    }
}

impl Encode<'_, Postgres> for Timestamp {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        Encode::<Postgres>::encode_by_ref(&self.0, buf)
    }
}

impl<'r> Decode<'r, Postgres> for Timestamp {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        let at: DateTime<Utc> = Decode::<Postgres>::decode(value)?;
        Ok(Self(at.trunc_subsecs(6)))
    }
}

/// A `DATETIME` in UTC, as it is stored: a `TIMESTAMP` would end in 2038.
impl Type<MySql> for Timestamp {
    fn type_info() -> MySqlTypeInfo {
        <NaiveDateTime as Type<MySql>>::type_info()
    }

    fn compatible(ty: &MySqlTypeInfo) -> bool {
        <DateTime<Utc> as Type<MySql>>::compatible(ty)
    }
}

impl Encode<'_, MySql> for Timestamp {
    fn encode_by_ref(&self, buf: &mut Vec<u8>) -> Result<IsNull, BoxDynError> {
        Encode::<MySql>::encode_by_ref(&self.0.naive_utc(), buf)
    }
}

impl<'r> Decode<'r, MySql> for Timestamp {
    fn decode(value: MySqlValueRef<'r>) -> Result<Self, BoxDynError> {
        let at: DateTime<Utc> = Decode::<MySql>::decode(value)?;
        Ok(Self(at.trunc_subsecs(6)))
    }
}

impl Type<Sqlite> for Timestamp {
    fn type_info() -> SqliteTypeInfo {
        <String as Type<Sqlite>>::type_info()
    }
}

impl Encode<'_, Sqlite> for Timestamp {
    fn encode_by_ref(&self, buf: &mut SqliteArgumentsBuffer) -> Result<IsNull, BoxDynError> {
        Encode::<Sqlite>::encode(self.to_text(), buf)
    }
}

impl<'r> Decode<'r, Sqlite> for Timestamp {
    fn decode(value: SqliteValueRef<'r>) -> Result<Self, BoxDynError> {
        let text: &str = Decode::<Sqlite>::decode(value)?;
        Ok(Self::parse_text(text)?)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn truncates_to_microseconds_and_renders_fixed_width() {
        let at = Utc
            .with_ymd_and_hms(2026, 1, 2, 3, 4, 5)
            .single()
            .expect("valid")
            + chrono::Duration::nanoseconds(123_456_789);
        let stamp = Timestamp::from_datetime(at).expect("in range");
        assert_eq!(stamp.to_text(), "2026-01-02T03:04:05.123456Z");
        assert_eq!(stamp.to_string().len(), TEXT_LEN);
        assert_eq!(
            stamp.as_datetime().timestamp_subsec_nanos(),
            123_456_000,
            "nanoseconds are dropped"
        );
        let whole = Timestamp::from_datetime(at - chrono::Duration::nanoseconds(123_456_789))
            .expect("in range");
        assert_eq!(whole.to_text(), "2026-01-02T03:04:05.000000Z");
        assert_eq!(Timestamp::parse_text(&stamp.to_text()).ok(), Some(stamp));
        assert_eq!(DateTime::<Utc>::from(stamp), stamp.as_datetime());
        assert_eq!(Timestamp::try_from(at).ok(), Some(stamp));
    }

    #[test]
    fn saturating_clamps_into_the_storable_range() {
        assert_eq!(
            Timestamp::saturating(DateTime::<Utc>::MAX_UTC).to_text(),
            "9999-12-31T23:59:59.999999Z"
        );
        assert_eq!(
            Timestamp::saturating(DateTime::<Utc>::MIN_UTC).to_text(),
            "1000-01-01T00:00:00.000000Z"
        );
        let inside = Utc
            .with_ymd_and_hms(2026, 1, 2, 3, 4, 5)
            .single()
            .expect("valid");
        assert_eq!(
            Timestamp::saturating(inside),
            Timestamp::from_datetime(inside).expect("in range")
        );
    }

    #[test]
    fn text_order_is_time_order() {
        let base = Utc
            .with_ymd_and_hms(1999, 12, 31, 23, 59, 59)
            .single()
            .expect("valid");
        let stamps: Vec<Timestamp> = [0, 1, 999_999, 1_000_000, 86_400_000_000]
            .into_iter()
            .map(|micros| {
                Timestamp::from_datetime(base + chrono::Duration::microseconds(micros))
                    .expect("in range")
            })
            .collect();
        for pair in stamps.windows(2) {
            assert!(pair[0] < pair[1]);
            assert!(pair[0].to_text() < pair[1].to_text());
        }
    }

    #[test]
    fn rejects_out_of_range_and_foreign_text() {
        let early = Utc
            .with_ymd_and_hms(999, 12, 31, 0, 0, 0)
            .single()
            .expect("valid");
        assert!(matches!(
            Timestamp::from_datetime(early),
            Err(Error::Validation(_))
        ));
        for text in [
            "2026-01-02T03:04:05Z",
            "2026-01-02 03:04:05.123456+00",
            "2026-13-02T03:04:05.123456Z",
            "0999-01-02T03:04:05.123456Z",
        ] {
            assert!(Timestamp::parse_text(text).is_err(), "{text}");
        }
        assert!(Timestamp::now() <= Timestamp::now());
        assert_eq!(
            <Timestamp as sea_query::Nullable>::null(),
            sea_query::Value::ChronoDateTimeUtc(None)
        );
    }
}
