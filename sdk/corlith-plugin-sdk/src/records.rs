//! Records: a plugin's own typed collections (`records` capability).
//!
//! A collection is declared in the manifest (`[records.<collection>]`) with the fields it is
//! indexed by. A record is a JSON object; only declared fields can be filtered, sorted,
//! grouped or summed. This file defines the declaration, the queries and what each may
//! contain, and [`MemoryRecords`], the reference implementation the tests of the host and of
//! plugins run against.
//!
//! Like [`crate::ui`] it is compiled into both the guest SDK and the host, so it may only
//! depend on `serde`, `serde_json` and `std`.
//!
//! **Missing values.** A record may leave a declared field out (or `null`). Such a record
//! matches no comparison on that field, `ne` included, only `missing`; it sorts last in either
//! direction; it is left out of `sum`, `min`, `max` and `avg` and is a group of its own.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::services::ServiceError;

/// Largest record, serialized.
pub const MAX_RECORD_BYTES: usize = 64 * 1024;
/// Longest record id.
pub const MAX_RECORD_ID_BYTES: usize = 128;
/// Longest text an indexed field may hold.
pub const MAX_INDEXED_TEXT_BYTES: usize = 255;
/// Most collections one plugin declares, and indexes of one collection.
pub const MAX_COLLECTIONS: usize = 32;
pub const MAX_INDEXES: usize = 16;
/// Longest `retain_days`.
pub const MAX_RETAIN_DAYS: u32 = 3_650;
/// Most records one query returns, and how many it returns when it names no limit.
pub const MAX_QUERY_LIMIT: u32 = 200;
pub const DEFAULT_QUERY_LIMIT: u32 = 50;
/// Most conditions of one query, and values of one `in`.
pub const MAX_CONDITIONS: usize = 16;
pub const MAX_IN_VALUES: usize = 100;
/// Longest cursor accepted back.
pub const MAX_CURSOR_BYTES: usize = 2_048;
/// Most words of one search.
pub const MAX_WORDS: usize = 10;
/// Most changes of one batch.
pub const MAX_BATCH: usize = 50;
/// Most fields grouped by, measures and groups of one aggregate.
pub const MAX_GROUP_BY: usize = 3;
pub const MAX_MEASURES: usize = 8;
pub const MAX_GROUPS: u32 = 1_000;
pub const DEFAULT_GROUPS: u32 = 200;

/// Type of an indexed field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndexType {
    /// At most [`MAX_INDEXED_TEXT_BYTES`] bytes; compared byte by byte.
    Text,
    /// A signed 64-bit integer.
    Integer,
    /// Any JSON number.
    Number,
    Boolean,
    /// A moment in UTC, written exactly `YYYY-MM-DDTHH:MM:SSZ` ([`is_time`]).
    Time,
}

/// One `[records.<collection>]` table.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Collection {
    /// The fields that can be filtered, sorted, grouped and summed.
    #[serde(default)]
    pub indexes: BTreeMap<String, IndexType>,
    /// Indexed fields no two records may share a value of (records without one are exempt).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unique: Vec<String>,
    /// Records not written for this many days are deleted by the host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retain_days: Option<u32>,
    /// The indexed text field holding the e-mail address of the person a record is about:
    /// the collection joins the site's export and erasure of personal data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal: Option<String>,
    /// The indexed text field holding the account or guest id of the person a record is about
    /// (alone, or as `account:<id>` or `guest:<id>`): for records without an address, and, beside
    /// `personal`, what tells the host which guest ids belong to an address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal_id: Option<String>,
    /// Records name people whom no field tells: the package finds them itself, in both hooks of
    /// [`crate::personal`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub personal_by_hook: bool,
    /// Instead of all three: one sentence saying why nothing here is about a person. The consent
    /// screen shows it as the package's word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_personal: Option<String>,
    /// `text` indexes a query's `matches` looks in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub searchable: Vec<String>,
}

/// A lowercase letter, then lowercase letters, digits or `_`, at most 64 bytes.
pub fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 64
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn two_digits(bytes: &[u8], at: usize) -> Option<u32> {
    let (tens, ones) = (bytes.get(at)?, bytes.get(at + 1)?);
    (tens.is_ascii_digit() && ones.is_ascii_digit())
        .then(|| u32::from(tens - b'0') * 10 + u32::from(ones - b'0'))
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

/// `(year, month, day)` of a date written exactly `YYYY-MM-DD`, if it exists.
pub fn parse_date(text: &str) -> Option<(i64, u32, u32)> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = i64::from(two_digits(bytes, 0)? * 100 + two_digits(bytes, 2)?);
    let (month, day) = (two_digits(bytes, 5)?, two_digits(bytes, 8)?);
    (year >= 1 && (1..=12).contains(&month) && (1..=days_in_month(year, month)).contains(&day))
        .then_some((year, month, day))
}

/// Whether `text` is a time of day written exactly `HH:MM`.
pub fn is_clock(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 5
        && bytes[2] == b':'
        && two_digits(bytes, 0).is_some_and(|hour| hour < 24)
        && two_digits(bytes, 3).is_some_and(|minute| minute < 60)
}

/// Whether `text` is a moment written exactly `YYYY-MM-DDTHH:MM:SSZ`. One spelling per
/// moment, so comparing the text compares the times.
pub fn is_time(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 20
        && text.is_ascii()
        && parse_date(&text[..10]).is_some()
        && bytes[10] == b'T'
        && is_clock(&text[11..16])
        && bytes[16] == b':'
        && two_digits(bytes, 17).is_some_and(|second| second < 60)
        && bytes[19] == b'Z'
}

/// Days since 1970-01-01 of a civil date, and back (proleptic Gregorian).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted = i64::from((month + 9) % 12);
    let day_of_year = (153 * shifted + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Seconds since 1970 of an [`is_time`] text.
pub fn unix_seconds(time: &str) -> Option<i64> {
    if !is_time(time) {
        return None;
    }
    let (year, month, day) = parse_date(&time[..10])?;
    let part = |at: usize| two_digits(time.as_bytes(), at).map(i64::from);
    let seconds = part(11)? * 3_600 + part(14)? * 60 + part(17)?;
    Some(days_from_civil(year, month, day) * 86_400 + seconds)
}

/// Length of a time bucket. Buckets are in UTC; weeks start on Monday.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Every {
    Hour,
    Day,
    Week,
    Month,
    Year,
}

impl Every {
    /// The start of the bucket holding `time` (a valid [`is_time`] text).
    pub fn start(self, time: &str) -> Option<String> {
        if !is_time(time) {
            return None;
        }
        Some(match self {
            Self::Hour => format!("{}:00:00Z", &time[..13]),
            Self::Day => format!("{}T00:00:00Z", &time[..10]),
            Self::Month => format!("{}-01T00:00:00Z", &time[..7]),
            Self::Year => format!("{}-01-01T00:00:00Z", &time[..4]),
            Self::Week => {
                let (year, month, day) = parse_date(&time[..10])?;
                let days = days_from_civil(year, month, day);
                // 1970-01-01 was a Thursday.
                let (year, month, day) = civil_from_days(days - (days + 3).rem_euclid(7));
                format!("{year:04}-{month:02}-{day:02}T00:00:00Z")
            }
        })
    }
}

/// An indexed value, comparable with others of its type.
#[derive(Debug, Clone, PartialEq, PartialOrd)]
pub enum IndexValue {
    Text(String),
    Integer(i64),
    Number(f64),
    Boolean(bool),
}

impl IndexType {
    /// `value` as an indexed value of this type (`None`: it has another type).
    pub fn read(self, value: &Value) -> Option<IndexValue> {
        match (self, value) {
            (Self::Text, Value::String(text)) if text.len() <= MAX_INDEXED_TEXT_BYTES => {
                Some(IndexValue::Text(text.clone()))
            }
            (Self::Time, Value::String(text)) if is_time(text) => {
                Some(IndexValue::Text(text.clone()))
            }
            (Self::Integer, value) => value.as_i64().map(IndexValue::Integer),
            (Self::Number, value) => value.as_f64().map(IndexValue::Number),
            (Self::Boolean, Value::Bool(flag)) => Some(IndexValue::Boolean(*flag)),
            _ => None,
        }
    }

    fn is_numeric(self) -> bool {
        matches!(self, Self::Integer | Self::Number)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Integer => "integer",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Time => "time",
        }
    }
}

type Checked<T = ()> = Result<T, ServiceError>;

fn invalid<T>(message: impl Into<String>) -> Checked<T> {
    Err(ServiceError::invalid(message))
}

/// Record ids are chosen by the plugin: 1 to [`MAX_RECORD_ID_BYTES`] bytes without control
/// characters.
pub fn check_record_id(id: &str) -> Checked {
    if id.is_empty() || id.chars().any(char::is_control) {
        return invalid("a record id must be non-empty and free of control characters");
    }
    if id.len() > MAX_RECORD_ID_BYTES {
        return Err(ServiceError::too_large(format!(
            "a record id is at most {MAX_RECORD_ID_BYTES} bytes"
        )));
    }
    Ok(())
}

/// How long the sentence of [`Collection::not_personal`] is.
const MIN_REASON_CHARS: usize = 10;
const MAX_REASON_CHARS: usize = 200;

impl Collection {
    /// Whether it says whom its records are about, or that they are about nobody.
    pub fn says_whom(&self) -> bool {
        self.personal.is_some()
            || self.personal_id.is_some()
            || self.personal_by_hook
            || self.not_personal.is_some()
    }

    /// What is wrong with the declaration, for the manifest check.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.indexes.len() > MAX_INDEXES {
            problems.push(format!("at most {MAX_INDEXES} indexes"));
        }
        for field in self.indexes.keys().filter(|field| !is_name(field)) {
            problems.push(format!("`{field}` is not a field name"));
        }
        let mut seen = std::collections::BTreeSet::new();
        for field in &self.unique {
            if !self.indexes.contains_key(field) {
                problems.push(format!("unique field `{field}` is not an index"));
            }
            if !seen.insert(field) {
                problems.push(format!("unique field `{field}` is listed twice"));
            }
        }
        if let Some(days) = self.retain_days
            && !(1..=MAX_RETAIN_DAYS).contains(&days)
        {
            problems.push(format!("retain_days is 1 to {MAX_RETAIN_DAYS}"));
        }
        for field in self.personal.iter().chain(&self.personal_id) {
            if self.indexes.get(field) != Some(&IndexType::Text) {
                problems.push(format!("personal field `{field}` must be a `text` index"));
            }
        }
        if let Some(why) = &self.not_personal {
            if self.personal.is_some() || self.personal_id.is_some() || self.personal_by_hook {
                problems.push("not_personal contradicts the other personal keys".to_owned());
            }
            if !(MIN_REASON_CHARS..=MAX_REASON_CHARS).contains(&why.trim().chars().count()) {
                problems.push(format!(
                    "not_personal is a sentence of {MIN_REASON_CHARS} to {MAX_REASON_CHARS} characters"
                ));
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for field in &self.searchable {
            if self.indexes.get(field) != Some(&IndexType::Text) {
                problems.push(format!("searchable field `{field}` must be a `text` index"));
            }
            if !seen.insert(field) {
                problems.push(format!("searchable field `{field}` is listed twice"));
            }
        }
        problems
    }

    fn index(&self, field: &str) -> Checked<IndexType> {
        self.indexes
            .get(field)
            .copied()
            .ok_or_else(|| ServiceError::invalid(format!("`{field}` is not an index")))
    }

    /// Whether `value` may be stored: an object of bounded size whose indexed fields, where
    /// present, have their declared types.
    pub fn check_record(&self, value: &Value) -> Checked {
        let Value::Object(object) = value else {
            return invalid("a record is a JSON object");
        };
        if value.to_string().len() > MAX_RECORD_BYTES {
            return Err(ServiceError::too_large(format!(
                "a record is at most {MAX_RECORD_BYTES} bytes"
            )));
        }
        for (field, kind) in &self.indexes {
            match object.get(field) {
                None | Some(Value::Null) => {}
                Some(value) if kind.read(value).is_some() => {}
                Some(_) => {
                    return invalid(format!("`{field}` must be a valid {} value", kind.name()));
                }
            }
        }
        Ok(())
    }

    /// The indexed value of `field` in `record`, if it has one.
    pub fn value_of(&self, record: &Value, field: &str) -> Option<IndexValue> {
        self.indexes.get(field)?.read(record.get(field)?)
    }
}

/// How a [`Condition`] compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Lte,
    Gt,
    Gte,
    /// `value` is a list of at most [`MAX_IN_VALUES`].
    In,
    /// Text fields only.
    StartsWith,
    /// The record has no value for the field; `value` is left out.
    Missing,
    /// The record has a value for the field; `value` is left out.
    Present,
}

/// One condition of a query; all conditions of a query must hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub field: String,
    pub op: Op,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub value: Value,
}

impl Condition {
    pub fn new(field: impl Into<String>, op: Op, value: impl Into<Value>) -> Self {
        Self {
            field: field.into(),
            op,
            value: value.into(),
        }
    }

    fn check(&self, collection: &Collection) -> Checked {
        let kind = collection.index(&self.field)?;
        let field = &self.field;
        let fits = match self.op {
            Op::Missing | Op::Present => self.value.is_null(),
            Op::In => match &self.value {
                Value::Array(values) => {
                    values.len() <= MAX_IN_VALUES
                        && values.iter().all(|value| kind.read(value).is_some())
                }
                _ => false,
            },
            Op::StartsWith => kind == IndexType::Text && kind.read(&self.value).is_some(),
            _ => kind.read(&self.value).is_some(),
        };
        if fits {
            Ok(())
        } else {
            invalid(format!("the condition on `{field}` has an unusable value"))
        }
    }

    fn matches(&self, collection: &Collection, record: &Value) -> bool {
        let Some(found) = collection.value_of(record, &self.field) else {
            return self.op == Op::Missing;
        };
        let Some(kind) = collection.indexes.get(&self.field) else {
            return false;
        };
        let compare = || {
            kind.read(&self.value)
                .and_then(|wanted| found.partial_cmp(&wanted))
        };
        match self.op {
            Op::Missing => false,
            Op::Present => true,
            Op::Eq => compare() == Some(Ordering::Equal),
            Op::Ne => compare().is_some_and(Ordering::is_ne),
            Op::Lt => compare().is_some_and(Ordering::is_lt),
            Op::Lte => compare().is_some_and(Ordering::is_le),
            Op::Gt => compare().is_some_and(Ordering::is_gt),
            Op::Gte => compare().is_some_and(Ordering::is_ge),
            Op::In => self.value.as_array().is_some_and(|values| {
                values
                    .iter()
                    .any(|value| kind.read(value).as_ref() == Some(&found))
            }),
            Op::StartsWith => match (&found, self.value.as_str()) {
                (IndexValue::Text(text), Some(prefix)) => text.starts_with(prefix),
                _ => false,
            },
        }
    }
}

fn check_filter(filter: &[Condition], collection: &Collection) -> Checked {
    if filter.len() > MAX_CONDITIONS {
        return invalid(format!("at most {MAX_CONDITIONS} conditions"));
    }
    filter
        .iter()
        .try_for_each(|condition| condition.check(collection))
}

/// The order of a query's records: by one indexed field, then by id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sort {
    pub field: String,
    #[serde(default)]
    pub descending: bool,
}

/// A query over one collection. Without `sort`, records come in id order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filter: Vec<Condition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<Sort>,
    /// 1 to [`MAX_QUERY_LIMIT`]; [`DEFAULT_QUERY_LIMIT`] when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// [`Page::next`] of the previous page of the same query.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Words the record's `searchable` fields must hold, all of them: each word is the start
    /// of a word in one of the fields, whatever its case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matches: Option<String>,
}

impl Query {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a condition (builder style).
    pub fn with(mut self, field: impl Into<String>, op: Op, value: impl Into<Value>) -> Self {
        self.filter.push(Condition::new(field, op, value));
        self
    }

    pub fn sort(mut self, field: impl Into<String>, descending: bool) -> Self {
        self.sort = Some(Sort {
            field: field.into(),
            descending,
        });
        self
    }

    pub fn limit(mut self, limit: u32) -> Self {
        self.limit = Some(limit);
        self
    }

    pub fn after(mut self, cursor: Option<String>) -> Self {
        self.cursor = cursor;
        self
    }

    /// Only records holding these words in their searchable fields.
    pub fn matching(mut self, words: impl Into<String>) -> Self {
        self.matches = Some(words.into());
        self
    }

    /// Whether the query names only indexes, with values of their types, within the limits.
    pub fn check(&self, collection: &Collection) -> Checked {
        check_filter(&self.filter, collection)?;
        if let Some(sort) = &self.sort {
            collection.index(&sort.field)?;
        }
        if let Some(limit) = self.limit
            && !(1..=MAX_QUERY_LIMIT).contains(&limit)
        {
            return invalid(format!("limit is 1 to {MAX_QUERY_LIMIT}"));
        }
        if self
            .cursor
            .as_ref()
            .is_some_and(|cursor| cursor.len() > MAX_CURSOR_BYTES)
        {
            return invalid("the cursor is not one this host made");
        }
        if let Some(words) = &self.matches {
            crate::services::check_line("the words", words, true)?;
            if collection.searchable.is_empty() {
                return invalid("the collection declares no `searchable` field");
            }
            if words_of(words).count() > MAX_WORDS {
                return invalid(format!("at most {MAX_WORDS} words"));
            }
        }
        Ok(())
    }
}

/// The words of `text` as a search compares them: runs of letters and digits, in lower case.
pub fn words_of(text: &str) -> impl Iterator<Item = String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

/// Whether `record` holds every one of `words` ([`Query::matches`]).
fn holds_words(collection: &Collection, record: &Value, words: &str) -> bool {
    let text: Vec<String> = collection
        .searchable
        .iter()
        .filter_map(|field| record.get(field)?.as_str())
        .flat_map(words_of)
        .collect();
    words_of(words).all(|word| text.iter().any(|held| held.starts_with(&word)))
}

/// A stored record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stored {
    pub id: String,
    /// Changes with every write and is never used twice for one id: what `records-put` and
    /// `records-delete` compare with.
    pub version: u64,
    pub value: Value,
}

/// One page of a query.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub items: Vec<Stored>,
    /// The cursor of the next page, if there may be one.
    #[serde(default)]
    pub next: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MeasureOp {
    /// How many records (no `field`).
    Count,
    /// `integer` and `number` fields only.
    Sum,
    Min,
    Max,
    /// `integer` and `number` fields only.
    Avg,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measure {
    pub op: MeasureOp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

/// Group by when: the bucket of a `time` field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bucket {
    pub field: String,
    pub every: Every,
}

/// Counts, sums and the like over one collection, grouped by indexed fields and time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aggregate {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filter: Vec<Condition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_by: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<Bucket>,
    /// What to compute, by a name of the plugin's choice.
    pub measures: BTreeMap<String, Measure>,
    /// A measure: groups with the largest value first. Otherwise by bucket, then by group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub largest: Option<String>,
    /// 1 to [`MAX_GROUPS`]; [`DEFAULT_GROUPS`] when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

impl Aggregate {
    /// Count the records matching what is added next.
    pub fn count() -> Self {
        Self::default().measure("count", MeasureOp::Count, None)
    }

    pub fn measure(mut self, name: impl Into<String>, op: MeasureOp, field: Option<&str>) -> Self {
        self.measures.insert(
            name.into(),
            Measure {
                op,
                field: field.map(str::to_owned),
            },
        );
        self
    }

    pub fn with(mut self, field: impl Into<String>, op: Op, value: impl Into<Value>) -> Self {
        self.filter.push(Condition::new(field, op, value));
        self
    }

    pub fn group_by(mut self, field: impl Into<String>) -> Self {
        self.group_by.push(field.into());
        self
    }

    pub fn every(mut self, field: impl Into<String>, every: Every) -> Self {
        self.bucket = Some(Bucket {
            field: field.into(),
            every,
        });
        self
    }

    pub fn largest(mut self, measure: impl Into<String>, limit: u32) -> Self {
        self.largest = Some(measure.into());
        self.limit = Some(limit);
        self
    }

    pub fn check(&self, collection: &Collection) -> Checked {
        check_filter(&self.filter, collection)?;
        if self.group_by.len() > MAX_GROUP_BY {
            return invalid(format!("at most {MAX_GROUP_BY} fields to group by"));
        }
        for (at, field) in self.group_by.iter().enumerate() {
            collection.index(field)?;
            if self.group_by[..at].contains(field) {
                return invalid(format!("`{field}` is grouped by twice"));
            }
        }
        if let Some(bucket) = &self.bucket
            && collection.index(&bucket.field)? != IndexType::Time
        {
            return invalid(format!("`{}` is not a `time` index", bucket.field));
        }
        if self.measures.is_empty() || self.measures.len() > MAX_MEASURES {
            return invalid(format!("1 to {MAX_MEASURES} measures"));
        }
        for (name, measure) in &self.measures {
            if !is_name(name) {
                return invalid(format!("`{name}` is not a measure name"));
            }
            match (&measure.field, measure.op) {
                (None, MeasureOp::Count) => {}
                (Some(_), MeasureOp::Count) | (None, _) => {
                    return invalid(format!("measure `{name}`: `count` alone has no field"));
                }
                (Some(field), MeasureOp::Sum | MeasureOp::Avg)
                    if !collection.index(field)?.is_numeric() =>
                {
                    return invalid(format!("measure `{name}`: `{field}` is not a number"));
                }
                (Some(field), _) => {
                    collection.index(field)?;
                }
            }
        }
        if let Some(largest) = &self.largest
            && !self.measures.contains_key(largest)
        {
            return invalid(format!("`{largest}` is not one of the measures"));
        }
        if let Some(limit) = self.limit
            && !(1..=MAX_GROUPS).contains(&limit)
        {
            return invalid(format!("limit is 1 to {MAX_GROUPS}"));
        }
        Ok(())
    }
}

/// One group of an [`Aggregate`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    /// The start of its time bucket, when the aggregate has one.
    #[serde(default)]
    pub bucket: Option<String>,
    /// The value of each field grouped by (`null`: records without one).
    #[serde(default)]
    pub key: BTreeMap<String, Value>,
    /// The value of each measure (`null`: no record of the group has the field).
    pub values: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Groups {
    pub groups: Vec<Group>,
    /// Whether there were more groups than the limit.
    #[serde(default)]
    pub truncated: bool,
}

/// An atomic change of one `integer` index of one record. A record without the field counts
/// from 0; a result outside the bounds changes nothing and is a `conflict`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Increment {
    pub field: String,
    pub by: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ceiling: Option<i64>,
}

impl Increment {
    pub fn new(field: impl Into<String>, by: i64) -> Self {
        Self {
            field: field.into(),
            by,
            floor: None,
            ceiling: None,
        }
    }

    pub fn floor(mut self, floor: i64) -> Self {
        self.floor = Some(floor);
        self
    }

    pub fn ceiling(mut self, ceiling: i64) -> Self {
        self.ceiling = Some(ceiling);
        self
    }

    pub fn check(&self, collection: &Collection) -> Checked {
        if collection.index(&self.field)? != IndexType::Integer {
            return invalid(format!("`{}` is not an `integer` index", self.field));
        }
        if let (Some(floor), Some(ceiling)) = (self.floor, self.ceiling)
            && floor > ceiling
        {
            return invalid("the floor is above the ceiling");
        }
        Ok(())
    }

    /// The new value given the current one.
    pub fn apply(&self, current: i64) -> Checked<i64> {
        let next = current
            .checked_add(self.by)
            .ok_or_else(|| ServiceError::invalid("the result does not fit an integer"))?;
        if self.floor.is_some_and(|floor| next < floor)
            || self.ceiling.is_some_and(|ceiling| next > ceiling)
        {
            return Err(ServiceError::conflict(format!(
                "`{}` would leave its bounds",
                self.field
            )));
        }
        Ok(next)
    }
}

/// `expected` of a put or delete that must find no record.
pub const ABSENT: u64 = 0;

/// One change of a batch (`records-batch`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Put {
        collection: String,
        id: String,
        value: Value,
        /// As in `records-put`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected: Option<u64>,
    },
    Delete {
        collection: String,
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected: Option<u64>,
    },
    Increment {
        collection: String,
        id: String,
        change: Increment,
    },
}

impl Change {
    pub fn collection(&self) -> &str {
        match self {
            Self::Put { collection, .. }
            | Self::Delete { collection, .. }
            | Self::Increment { collection, .. } => collection,
        }
    }
}

/// What one change of a batch did, in the order of the batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Changed {
    Put { version: u64 },
    Delete { existed: bool },
    Increment { value: i64 },
}

/// Whether every change of a batch may be tried: 1 to [`MAX_BATCH`] of them, each on a
/// collection of `declared` and within its rules.
pub fn check_batch(changes: &[Change], declared: &BTreeMap<String, Collection>) -> Checked {
    if !(1..=MAX_BATCH).contains(&changes.len()) {
        return invalid(format!("a batch has 1 to {MAX_BATCH} changes"));
    }
    for change in changes {
        let collection = declared.get(change.collection()).ok_or_else(|| {
            ServiceError::invalid("the manifest declares no such `[records.<collection>]`")
        })?;
        match change {
            Change::Put { id, value, .. } => {
                check_record_id(id)?;
                collection.check_record(value)?;
            }
            Change::Delete { id, .. } => check_record_id(id)?,
            Change::Increment { id, change, .. } => {
                check_record_id(id)?;
                change.check(collection)?;
            }
        }
    }
    Ok(())
}

/// The records of one plugin, in memory: the reference behaviour of every host.
#[derive(Debug, Clone)]
pub struct MemoryRecords {
    data: BTreeMap<String, BTreeMap<String, (u64, Value)>>,
    writes: u64,
    /// Quota: records over all collections. Going over it is a `limit` error.
    pub max_records: usize,
}

impl Default for MemoryRecords {
    fn default() -> Self {
        Self {
            data: BTreeMap::new(),
            writes: 0,
            max_records: 100_000,
        }
    }
}

/// Where a page ended: the sort value of its last record, and its id.
#[derive(Debug, Serialize, Deserialize)]
struct Position {
    value: Value,
    id: String,
}

impl MemoryRecords {
    pub fn new() -> Self {
        Self::default()
    }

    fn compare_version(found: Option<u64>, expected: Option<u64>) -> Checked {
        match expected {
            None => Ok(()),
            Some(expected) if found.unwrap_or(ABSENT) == expected => Ok(()),
            Some(_) => Err(ServiceError::conflict("the record changed")),
        }
    }

    /// Store `value` under `id`; returns its new version.
    pub fn put(
        &mut self,
        name: &str,
        collection: &Collection,
        id: &str,
        value: Value,
        expected: Option<u64>,
    ) -> Checked<u64> {
        check_record_id(id)?;
        collection.check_record(&value)?;
        let held: usize = self.data.values().map(BTreeMap::len).sum();
        let records = self.data.entry(name.to_owned()).or_default();
        let found = records.get(id).map(|(version, _)| *version);
        Self::compare_version(found, expected)?;
        for field in &collection.unique {
            if let Some(wanted) = collection.value_of(&value, field)
                && records.iter().any(|(other, (_, record))| {
                    other != id && collection.value_of(record, field).as_ref() == Some(&wanted)
                })
            {
                return Err(ServiceError::conflict(format!(
                    "another record has this `{field}`"
                )));
            }
        }
        if found.is_none() && held >= self.max_records {
            return Err(ServiceError::limit("the plugin's record quota is used up"));
        }
        self.writes += 1;
        records.insert(id.to_owned(), (self.writes, value));
        Ok(self.writes)
    }

    pub fn get(&self, name: &str, id: &str) -> Checked<Option<Stored>> {
        check_record_id(id)?;
        Ok(self
            .data
            .get(name)
            .and_then(|records| records.get(id))
            .map(|(version, value)| Stored {
                id: id.to_owned(),
                version: *version,
                value: value.clone(),
            }))
    }

    /// Delete `id`; whether it existed.
    pub fn delete(&mut self, name: &str, id: &str, expected: Option<u64>) -> Checked<bool> {
        check_record_id(id)?;
        let Some(records) = self.data.get_mut(name) else {
            return Self::compare_version(None, expected).map(|()| false);
        };
        Self::compare_version(records.get(id).map(|(version, _)| *version), expected)?;
        Ok(records.remove(id).is_some())
    }

    fn matching<'a>(
        &'a self,
        name: &str,
        collection: &'a Collection,
        filter: &'a [Condition],
    ) -> impl Iterator<Item = (&'a String, u64, &'a Value)> {
        self.data
            .get(name)
            .into_iter()
            .flatten()
            .map(|(id, (version, value))| (id, *version, value))
            .filter(move |(_, _, value)| {
                filter
                    .iter()
                    .all(|condition| condition.matches(collection, value))
            })
    }

    pub fn query(&self, name: &str, collection: &Collection, query: &Query) -> Checked<Page> {
        query.check(collection)?;
        // Records without the sort field come last in either direction.
        let order = |a: (&Option<IndexValue>, &str), b: (&Option<IndexValue>, &str)| {
            let by_value = match (a.0, b.0) {
                (Some(a), Some(b)) => {
                    let order = a.partial_cmp(b).unwrap_or(Ordering::Equal);
                    if query.sort.as_ref().is_some_and(|sort| sort.descending) {
                        order.reverse()
                    } else {
                        order
                    }
                }
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            };
            by_value.then_with(|| a.1.cmp(b.1))
        };
        let key = |value: &Value| {
            query
                .sort
                .as_ref()
                .and_then(|sort| collection.value_of(value, &sort.field))
        };
        let mut found: Vec<(Option<IndexValue>, Stored)> = self
            .matching(name, collection, &query.filter)
            .filter(|(_, _, value)| {
                let words = query.matches.as_deref();
                words.is_none_or(|words| holds_words(collection, value, words))
            })
            .map(|(id, version, value)| {
                (
                    key(value),
                    Stored {
                        id: id.clone(),
                        version,
                        value: value.clone(),
                    },
                )
            })
            .collect();
        found.sort_by(|a, b| order((&a.0, &a.1.id), (&b.0, &b.1.id)));
        if let Some(cursor) = &query.cursor {
            let position: Position = serde_json::from_str(cursor)
                .map_err(|_| ServiceError::invalid("the cursor is not one this host made"))?;
            let value = query.sort.as_ref().and_then(|sort| {
                collection
                    .indexes
                    .get(&sort.field)
                    .and_then(|kind| kind.read(&position.value))
            });
            found.retain(|(key, stored)| order((key, &stored.id), (&value, &position.id)).is_gt());
        }
        let limit = query.limit.unwrap_or(DEFAULT_QUERY_LIMIT) as usize;
        let more = found.len() > limit;
        found.truncate(limit);
        let next = match found.last() {
            Some((_, last)) if more => {
                let value = query
                    .sort
                    .as_ref()
                    .and_then(|sort| last.value.get(&sort.field))
                    .cloned()
                    .unwrap_or(Value::Null);
                serde_json::to_string(&Position {
                    value,
                    id: last.id.clone(),
                })
                .ok()
            }
            _ => None,
        };
        Ok(Page {
            items: found.into_iter().map(|(_, stored)| stored).collect(),
            next,
        })
    }

    pub fn aggregate(
        &self,
        name: &str,
        collection: &Collection,
        aggregate: &Aggregate,
    ) -> Checked<Groups> {
        aggregate.check(collection)?;
        type Key = (Option<String>, Vec<String>);
        // Grouped by the JSON text of each value, in which equal values are equal.
        let mut groups: BTreeMap<Key, Vec<&Value>> = BTreeMap::new();
        for (_, _, record) in self.matching(name, collection, &aggregate.filter) {
            let bucket = aggregate.bucket.as_ref().and_then(|bucket| {
                let time = record.get(&bucket.field)?.as_str()?;
                bucket.every.start(time)
            });
            let key = aggregate
                .group_by
                .iter()
                .map(|field| record.get(field).unwrap_or(&Value::Null).to_string())
                .collect();
            groups.entry((bucket, key)).or_default().push(record);
        }
        if groups.is_empty() && aggregate.group_by.is_empty() && aggregate.bucket.is_none() {
            // "How many" over nothing is one answer: none.
            groups.insert((None, Vec::new()), Vec::new());
        }
        let mut out = Vec::with_capacity(groups.len());
        for ((bucket, _), records) in groups {
            let key = aggregate
                .group_by
                .iter()
                .map(|field| {
                    let value = records.first().and_then(|record| record.get(field));
                    (field.clone(), value.cloned().unwrap_or(Value::Null))
                })
                .collect();
            let mut values = BTreeMap::new();
            for (name, measure) in &aggregate.measures {
                values.insert(name.clone(), measured(collection, measure, &records)?);
            }
            out.push(Group {
                bucket,
                key,
                values,
            });
        }
        if let Some(largest) = &aggregate.largest {
            let size = |group: &Group| match group.values.get(largest) {
                Some(Value::String(text)) => (None, Some(text.clone())),
                Some(value) => (value.as_f64(), None),
                None => (None, None),
            };
            // Stable: equal values keep the key order.
            out.sort_by(|a, b| size(b).partial_cmp(&size(a)).unwrap_or(Ordering::Equal));
        }
        let limit = aggregate.limit.unwrap_or(DEFAULT_GROUPS) as usize;
        let truncated = out.len() > limit;
        out.truncate(limit);
        Ok(Groups {
            groups: out,
            truncated,
        })
    }

    /// Make every change, in order, or none: the error is that of the first that fails.
    pub fn batch(
        &mut self,
        declared: &BTreeMap<String, Collection>,
        changes: &[Change],
    ) -> Checked<Vec<Changed>> {
        check_batch(changes, declared)?;
        let mut next = self.clone();
        let mut done = Vec::with_capacity(changes.len());
        for change in changes {
            let name = change.collection();
            let Some(collection) = declared.get(name) else {
                continue; // `check_batch` refused it.
            };
            done.push(match change {
                Change::Put {
                    id,
                    value,
                    expected,
                    ..
                } => Changed::Put {
                    version: next.put(name, collection, id, value.clone(), *expected)?,
                },
                Change::Delete { id, expected, .. } => Changed::Delete {
                    existed: next.delete(name, id, *expected)?,
                },
                Change::Increment { id, change, .. } => Changed::Increment {
                    value: next.increment(name, collection, id, change)?,
                },
            });
        }
        *self = next;
        Ok(done)
    }

    /// Change one integer; returns its new value.
    pub fn increment(
        &mut self,
        name: &str,
        collection: &Collection,
        id: &str,
        increment: &Increment,
    ) -> Checked<i64> {
        check_record_id(id)?;
        increment.check(collection)?;
        let Some((version, record)) = self
            .data
            .get(name)
            .and_then(|records| records.get(id))
            .cloned()
        else {
            return Err(ServiceError::not_found("no such record"));
        };
        let current = record
            .get(&increment.field)
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let next = increment.apply(current)?;
        let mut changed = record;
        if let Value::Object(object) = &mut changed {
            object.insert(increment.field.clone(), Value::from(next));
        }
        self.put(name, collection, id, changed, Some(version))?;
        Ok(next)
    }
}

fn measured(collection: &Collection, measure: &Measure, records: &[&Value]) -> Checked<Value> {
    let Some(field) = &measure.field else {
        return Ok(Value::from(records.len()));
    };
    let present: Vec<(IndexValue, &Value)> = records
        .iter()
        .filter_map(|record| Some((collection.value_of(record, field)?, record.get(field)?)))
        .collect();
    let extreme = |wanted: Ordering| {
        let mut best: Option<&(IndexValue, &Value)> = None;
        for candidate in &present {
            if best.is_none_or(|best| candidate.0.partial_cmp(&best.0) == Some(wanted)) {
                best = Some(candidate);
            }
        }
        best.map_or(Value::Null, |(_, value)| (*value).clone())
    };
    let number = |value: &IndexValue| match value {
        IndexValue::Integer(value) => *value as f64,
        IndexValue::Number(value) => *value,
        _ => 0.0,
    };
    Ok(match measure.op {
        MeasureOp::Count => Value::from(records.len()),
        MeasureOp::Min => extreme(Ordering::Less),
        MeasureOp::Max => extreme(Ordering::Greater),
        _ if present.is_empty() => Value::Null,
        MeasureOp::Avg => {
            let sum: f64 = present.iter().map(|(value, _)| number(value)).sum();
            Value::from(sum / present.len() as f64)
        }
        MeasureOp::Sum if collection.indexes.get(field) == Some(&IndexType::Integer) => {
            let sum = present
                .iter()
                .try_fold(0_i64, |sum, (value, _)| match value {
                    IndexValue::Integer(value) => sum.checked_add(*value),
                    _ => Some(sum),
                });
            Value::from(
                sum.ok_or_else(|| ServiceError::invalid("the sum does not fit an integer"))?,
            )
        }
        MeasureOp::Sum => Value::from(present.iter().map(|(value, _)| number(value)).sum::<f64>()),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn orders() -> Collection {
        serde_json::from_value(json!({
            "indexes": {
                "email": "text", "total": "integer", "weight": "number",
                "paid": "boolean", "placed": "time", "number": "text",
            },
            "unique": ["number"],
            "retain_days": 90,
            "personal": "email",
        }))
        .expect("declaration")
    }

    fn code<T: std::fmt::Debug>(result: Checked<T>) -> &'static str {
        result.expect_err("refused").code
    }

    fn filled() -> (MemoryRecords, Collection) {
        let collection = orders();
        let mut records = MemoryRecords::new();
        for (id, value) in [
            (
                "a",
                json!({"email": "x@example.com", "total": 500, "paid": true, "placed": "2026-03-01T10:15:00Z", "number": "1"}),
            ),
            (
                "b",
                json!({"email": "y@example.com", "total": 1500, "paid": false, "placed": "2026-03-01T10:45:00Z", "number": "2"}),
            ),
            (
                "c",
                json!({"email": "x@example.com", "total": 700, "paid": true, "placed": "2026-03-08T00:00:00Z", "weight": 1.5}),
            ),
            ("d", json!({"email": "z@example.com", "paid": true})),
        ] {
            records
                .put("orders", &collection, id, value, None)
                .expect("stored");
        }
        (records, collection)
    }

    fn ids(page: &Page) -> Vec<&str> {
        page.items.iter().map(|item| item.id.as_str()).collect()
    }

    #[test]
    fn declarations_are_checked() {
        assert!(orders().problems().is_empty());
        for (bad, needle) in [
            (json!({"indexes": {"Bad": "text"}}), "field name"),
            (
                json!({"indexes": {"a": "text"}, "unique": ["b"]}),
                "not an index",
            ),
            (
                json!({"indexes": {"a": "text"}, "unique": ["a", "a"]}),
                "twice",
            ),
            (json!({"retain_days": 0}), "retain_days"),
            (json!({"retain_days": 99_999}), "retain_days"),
            (json!({"personal": "email"}), "personal"),
            (
                json!({"indexes": {"email": "integer"}, "personal": "email"}),
                "personal",
            ),
            (json!({"personal_id": "guest"}), "personal field `guest`"),
            (
                json!({"personal_by_hook": true, "not_personal": "Nobody is named here."}),
                "contradicts",
            ),
            (json!({"not_personal": "no"}), "a sentence"),
            (json!({"not_personal": "x".repeat(201)}), "a sentence"),
            (
                json!({"indexes": {"email": "text"}, "personal": "email", "not_personal": "Nobody is named here."}),
                "contradicts",
            ),
        ] {
            let collection: Collection = serde_json::from_value(bad).expect("shape");
            assert!(collection.problems().join(";").contains(needle), "{needle}");
        }
        let many = Collection {
            indexes: (0..=MAX_INDEXES)
                .map(|n| (format!("f{n}"), IndexType::Text))
                .collect(),
            ..Collection::default()
        };
        assert!(!many.problems().is_empty());
        assert!(serde_json::from_value::<Collection>(json!({"owner": "x"})).is_err());
        assert!(serde_json::from_value::<Collection>(json!({"indexes": {"a": "blob"}})).is_err());
    }

    #[test]
    fn records_are_bounded_typed_objects() {
        let collection = orders();
        assert!(
            collection
                .check_record(&json!({"free": [1, 2], "total": null}))
                .is_ok()
        );
        for bad in [
            json!([1]),
            json!("text"),
            json!({"total": 1.5}),
            json!({"total": "1"}),
            json!({"paid": 1}),
            json!({"placed": "2026-03-01"}),
            json!({"placed": "2026-02-30T00:00:00Z"}),
            json!({"placed": "2026-03-01T00:00:00+01:00"}),
            json!({"email": "x".repeat(MAX_INDEXED_TEXT_BYTES + 1)}),
        ] {
            assert_eq!(code(collection.check_record(&bad)), "invalid", "{bad}");
        }
        let big = json!({"free": "x".repeat(MAX_RECORD_BYTES)});
        assert_eq!(code(collection.check_record(&big)), "too_large");
        assert_eq!(code(check_record_id("")), "invalid");
        assert_eq!(code(check_record_id("a\nb")), "invalid");
        assert_eq!(code(check_record_id(&"x".repeat(129))), "too_large");
    }

    #[test]
    fn puts_compare_and_swap_and_keep_unique_fields_unique() {
        let (mut records, collection) = filled();
        let first = records.get("orders", "a").expect("ok").expect("found");
        let mut put = |id: &str, number: &str, expected| {
            records.put(
                "orders",
                &collection,
                id,
                json!({"number": number}),
                expected,
            )
        };
        assert_eq!(code(put("a", "1", Some(ABSENT))), "conflict");
        let second = put("a", "1", Some(first.version)).expect("current version");
        assert!(second > first.version);
        assert_eq!(code(put("a", "1", Some(first.version))), "conflict");
        assert_eq!(code(put("new", "2", None)), "conflict", "taken by `b`");
        assert_eq!(code(put("gone", "9", Some(7))), "conflict");
        assert!(put("new", "3", Some(ABSENT)).is_ok());
        // Deleting and creating again never brings an old version back.
        assert_eq!(
            code(records.delete("orders", "a", Some(first.version))),
            "conflict"
        );
        assert!(
            records
                .delete("orders", "a", Some(second))
                .expect("deleted")
        );
        assert!(!records.delete("orders", "a", None).expect("already gone"));
        assert!(
            !records
                .delete("nothing", "a", None)
                .expect("no such collection")
        );
        let again = records
            .put("orders", &collection, "a", json!({}), Some(ABSENT))
            .expect("created");
        assert!(again > second);
    }

    #[test]
    fn the_quota_stops_new_records_only() {
        let (mut records, collection) = filled();
        records.max_records = 4;
        assert_eq!(
            code(records.put("orders", &collection, "e", json!({}), None)),
            "limit"
        );
        assert!(
            records
                .put("orders", &collection, "a", json!({}), None)
                .is_ok()
        );
    }

    #[test]
    fn conditions_follow_the_index_types() {
        let (records, collection) = filled();
        let find = |query: Query| {
            records
                .query("orders", &collection, &query)
                .map(|page| ids(&page).join(""))
        };
        for (query, expected) in [
            (Query::new(), "abcd"),
            (Query::new().with("email", Op::Eq, "x@example.com"), "ac"),
            (Query::new().with("total", Op::Ne, 500), "bc"),
            (Query::new().with("total", Op::Gt, 500), "bc"),
            (
                Query::new()
                    .with("total", Op::Gte, 700)
                    .with("paid", Op::Eq, true),
                "c",
            ),
            (Query::new().with("total", Op::Lt, 700), "a"),
            (Query::new().with("total", Op::Lte, 700), "ac"),
            (Query::new().with("total", Op::In, json!([500, 1500])), "ab"),
            (Query::new().with("email", Op::StartsWith, "z@"), "d"),
            (Query::new().with("total", Op::Missing, Value::Null), "d"),
            (Query::new().with("weight", Op::Present, Value::Null), "c"),
            (
                Query::new().with("placed", Op::Gte, "2026-03-02T00:00:00Z"),
                "c",
            ),
        ] {
            assert_eq!(find(query.clone()).expect("valid"), expected, "{query:?}");
        }
        for query in [
            Query::new().with("free", Op::Eq, 1),
            Query::new().with("total", Op::Eq, "500"),
            Query::new().with("total", Op::In, 500),
            Query::new().with("total", Op::In, json!(["x"])),
            Query::new().with("total", Op::In, json!(vec![1; MAX_IN_VALUES + 1])),
            Query::new().with("total", Op::StartsWith, "5"),
            Query::new().with("total", Op::Missing, 1),
            Query::new().sort("free", false),
            Query::new().limit(0),
            Query::new().limit(MAX_QUERY_LIMIT + 1),
            Query::new().after(Some("x".repeat(MAX_CURSOR_BYTES + 1))),
            Query::new().after(Some("not json".into())),
            Query {
                filter: vec![Condition::new("paid", Op::Eq, true); MAX_CONDITIONS + 1],
                ..Query::new()
            },
        ] {
            assert_eq!(code(find(query.clone())), "invalid", "{query:?}");
        }
        assert!(serde_json::from_value::<Query>(json!({"where": "1=1"})).is_err());
    }

    #[test]
    fn pages_follow_each_other_in_either_direction() {
        let (records, collection) = filled();
        for (descending, expected) in [(false, "acbd"), (true, "bcad")] {
            let mut seen = String::new();
            let mut cursor = None;
            loop {
                let query = Query::new()
                    .sort("total", descending)
                    .limit(1)
                    .after(cursor);
                let page = records.query("orders", &collection, &query).expect("page");
                seen.push_str(&ids(&page).join(""));
                cursor = page.next;
                if cursor.is_none() {
                    break;
                }
            }
            assert_eq!(seen, expected);
        }
    }

    #[test]
    fn aggregates_group_and_measure() {
        let (records, collection) = filled();
        let run = |aggregate: &Aggregate| records.aggregate("orders", &collection, aggregate);
        let all = Aggregate::count()
            .measure("sum", MeasureOp::Sum, Some("total"))
            .measure("avg", MeasureOp::Avg, Some("total"))
            .measure("first", MeasureOp::Min, Some("placed"))
            .measure("last", MeasureOp::Max, Some("placed"))
            .measure("weight", MeasureOp::Sum, Some("weight"));
        let groups = run(&all).expect("valid").groups;
        assert_eq!(
            serde_json::to_value(&groups[0].values).expect("json"),
            json!({"count": 4, "sum": 2700, "avg": 900.0, "weight": 1.5,
                   "first": "2026-03-01T10:15:00Z", "last": "2026-03-08T00:00:00Z"})
        );
        let by_mail =
            run(&Aggregate::count().group_by("email").largest("count", 1)).expect("valid");
        assert!(by_mail.truncated);
        assert_eq!(by_mail.groups[0].key["email"], json!("x@example.com"));
        assert_eq!(by_mail.groups[0].values["count"], json!(2));
        let weekly = run(&Aggregate::count().every("placed", Every::Week)).expect("valid");
        let buckets: Vec<_> = weekly
            .groups
            .iter()
            .map(|group| (group.bucket.as_deref(), group.values["count"].clone()))
            .collect();
        // 2026-03-01 and 2026-03-08 are Sundays: the last days of their weeks.
        assert_eq!(
            buckets,
            [
                (None, json!(1)),
                (Some("2026-02-23T00:00:00Z"), json!(2)),
                (Some("2026-03-02T00:00:00Z"), json!(1)),
            ]
        );
        let nothing = Aggregate::count()
            .measure("sum", MeasureOp::Sum, Some("total"))
            .with("total", Op::Gt, 9_999);
        let groups = run(&nothing).expect("valid").groups;
        assert_eq!(groups[0].values["count"], json!(0));
        assert_eq!(groups[0].values["sum"], Value::Null);
        for bad in [
            Aggregate::default(),
            Aggregate::count().group_by("free"),
            Aggregate::count().group_by("paid").group_by("paid"),
            Aggregate::count().every("total", Every::Day),
            Aggregate::count().measure("x", MeasureOp::Sum, Some("email")),
            Aggregate::count().measure("x", MeasureOp::Sum, None),
            Aggregate::count().measure("x", MeasureOp::Count, Some("total")),
            Aggregate::count().measure("Bad Name", MeasureOp::Count, None),
            Aggregate::count().largest("other", 5),
            Aggregate::count().largest("count", MAX_GROUPS + 1),
            Aggregate::count()
                .group_by("email")
                .group_by("total")
                .group_by("paid")
                .group_by("number"),
        ] {
            assert_eq!(code(run(&bad)), "invalid", "{bad:?}");
        }
    }

    #[test]
    fn sums_that_overflow_are_refused() {
        let collection = orders();
        let mut records = MemoryRecords::new();
        for id in ["a", "b"] {
            records
                .put("orders", &collection, id, json!({"total": i64::MAX}), None)
                .expect("stored");
        }
        let sum = Aggregate::count().measure("sum", MeasureOp::Sum, Some("total"));
        assert_eq!(
            code(records.aggregate("orders", &collection, &sum)),
            "invalid"
        );
    }

    #[test]
    fn increments_stay_within_their_bounds() {
        let (mut records, collection) = filled();
        let mut add = |id: &str, increment: Increment| {
            records.increment("orders", &collection, id, &increment)
        };
        assert_eq!(
            add("a", Increment::new("total", -200).floor(0)).expect("ok"),
            300
        );
        assert_eq!(
            code(add("a", Increment::new("total", -301).floor(0))),
            "conflict"
        );
        assert_eq!(
            code(add("a", Increment::new("total", 1).ceiling(300))),
            "conflict"
        );
        assert_eq!(
            add("d", Increment::new("total", 1)).expect("from nothing"),
            1
        );
        assert_eq!(code(add("a", Increment::new("total", i64::MAX))), "invalid");
        assert_eq!(code(add("a", Increment::new("weight", 1))), "invalid");
        assert_eq!(code(add("a", Increment::new("free", 1))), "invalid");
        assert_eq!(
            code(add("a", Increment::new("total", 1).floor(2).ceiling(1))),
            "invalid"
        );
        assert_eq!(code(add("none", Increment::new("total", 1))), "not_found");
        let kept = records.get("orders", "a").expect("ok").expect("found");
        assert_eq!(kept.value["total"], json!(300));
        assert_eq!(kept.value["email"], json!("x@example.com"));
    }

    #[test]
    fn times_and_buckets() {
        for good in [
            "2026-01-01T00:00:00Z",
            "2024-02-29T23:59:59Z",
            "0001-01-01T00:00:00Z",
        ] {
            assert!(is_time(good), "{good}");
        }
        for bad in [
            "",
            "2026-01-01",
            "2026-01-01T00:00:00",
            "2026-01-01 00:00:00Z",
            "2025-02-29T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-01-01T24:00:00Z",
            "2026-01-01T00:60:00Z",
            "2026-01-01T00:00:60Z",
            "0000-01-01T00:00:00Z",
            "2026-01-01T00:00:00.5Z",
            "２026-01-01T00:00:0Z",
        ] {
            assert!(!is_time(bad), "{bad}");
            assert_eq!(Every::Day.start(bad), None);
        }
        let time = "2026-12-31T23:59:59Z";
        for (every, start) in [
            (Every::Hour, "2026-12-31T23:00:00Z"),
            (Every::Day, "2026-12-31T00:00:00Z"),
            (Every::Week, "2026-12-28T00:00:00Z"),
            (Every::Month, "2026-12-01T00:00:00Z"),
            (Every::Year, "2026-01-01T00:00:00Z"),
        ] {
            assert_eq!(every.start(time).as_deref(), Some(start));
        }
        // Every day of 800 years survives the conversion there and back.
        for day in days_from_civil(1700, 1, 1)..days_from_civil(2500, 1, 1) {
            let (year, month, date) = civil_from_days(day);
            assert_eq!(days_from_civil(year, month as u32, date as u32), day);
        }
    }

    fn put(id: &str, value: Value) -> Change {
        Change::Put {
            collection: "orders".into(),
            id: id.into(),
            value,
            expected: None,
        }
    }

    #[test]
    fn a_batch_is_all_or_nothing() {
        let (mut records, collection) = filled();
        let declared = BTreeMap::from([("orders".to_owned(), collection)]);
        let take = |by: i64| Change::Increment {
            collection: "orders".into(),
            id: "a".into(),
            change: Increment::new("total", by).floor(0),
        };
        let done = records
            .batch(&declared, &[take(-100), put("new", json!({"total": 1}))])
            .expect("done");
        assert_eq!(done[0], Changed::Increment { value: 400 });
        let before = records.get("orders", "a").expect("ok");
        let gone = Change::Delete {
            collection: "orders".into(),
            id: "a".into(),
            expected: Some(9_999),
        };
        for last in [
            take(-9_999),
            gone,
            put("x", json!({"number": "2"})),
            Change::Increment {
                collection: "orders".into(),
                id: "nobody".into(),
                change: Increment::new("total", 1),
            },
        ] {
            let changes = [put("half", json!({"total": 1})), take(-1), last];
            assert!(records.batch(&declared, &changes).is_err());
            assert_eq!(records.get("orders", "half").expect("ok"), None);
            assert_eq!(records.get("orders", "a").expect("ok"), before);
        }
        for bad in [
            vec![],
            vec![put("a", json!({})); MAX_BATCH + 1],
            vec![put("", json!({}))],
            vec![put("a", json!({"total": "1"}))],
            vec![Change::Delete {
                collection: "others".into(),
                id: "a".into(),
                expected: None,
            }],
        ] {
            assert_eq!(code(records.batch(&declared, &bad)), "invalid");
        }
    }

    #[test]
    fn words_are_found_in_searchable_fields_only() {
        let mut collection = orders();
        let find = |collection: &Collection, records: &MemoryRecords, words: &str| {
            let query = Query::new().matching(words);
            records
                .query("orders", collection, &query)
                .map(|page| page.items.len())
        };
        let (records, _) = filled();
        assert_eq!(code(find(&collection, &records, "x")), "invalid");
        collection.searchable = vec!["email".into()];
        assert!(collection.problems().is_empty());
        assert_eq!(find(&collection, &records, "EXAMPLE x"), Ok(2));
        assert_eq!(find(&collection, &records, "ample"), Ok(0));
        assert_eq!(code(find(&collection, &records, " ")), "invalid");
        for many in ["a ", "a-"] {
            let many = many.repeat(MAX_WORDS + 1);
            assert_eq!(code(find(&collection, &records, &many)), "invalid");
        }
        collection.searchable = vec!["total".into(), "email".into(), "email".into()];
        assert_eq!(collection.problems().len(), 2);
    }
}
