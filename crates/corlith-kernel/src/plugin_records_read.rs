//! Queries and aggregates over plugins' records ([`crate::plugin_records`]): every condition,
//! order and group is on index rows, whose text sorts as the values do.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use corlith_core::{Error, Identifier, Result};
use corlith_db::sea_query::{
    Cond, Expr, ExprTrait, JoinType, Order, Query as Sql, SelectStatement, SimpleExpr,
};
use corlith_db::sqlx::{self, ColumnIndex, Decode, FromRow, Row, Type};
use corlith_db::{Db, Dialect, frag, frag_with};
use corlith_plugin::ServiceResult;
use corlith_plugin::records::{
    Aggregate, Collection, Condition, DEFAULT_GROUPS, DEFAULT_QUERY_LIMIT, Every, Group, Groups,
    IndexType, MeasureOp, Op, Page, Query, Stored, words_of,
};
use corlith_plugin::services::ServiceError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::plugin_records::{decode, from_sort_key, number, sort_key, storable};
use crate::plugin_services::{RECORD_INDEX, RECORD_WORDS, RECORDS};

/// Groups read at most when they are ordered, or weeks put together from days, here instead of
/// in the database.
const MAX_READ_GROUPS: u64 = 50_000;

/// The records in a statement.
const R: &str = "r";

fn col(table: &str, column: &'static str) -> Expr {
    Expr::col((table.to_owned(), column))
}

/// The index row of `field` of each record of `select`, as `alias`: none leaves its columns
/// null.
fn join_index(
    select: &mut SelectStatement,
    alias: &str,
    plugin: &Identifier,
    name: &str,
    field: &str,
) {
    select.join_as(
        JoinType::LeftJoin,
        RECORD_INDEX,
        alias.to_owned(),
        Cond::all()
            .add(col(alias, "plugin").eq(plugin.as_str()))
            .add(col(alias, "collection").eq(name))
            .add(col(alias, "field").eq(field))
            .add(col(alias, "id").equals((R, "id"))),
    );
}

/// The records of the collection that meet every condition of `filter` (checked before).
fn matching(
    dialect: Dialect,
    plugin: &Identifier,
    name: &str,
    collection: &Collection,
    filter: &[Condition],
) -> ServiceResult<SelectStatement> {
    let mut select = Sql::select();
    select
        .from_as(RECORDS, R)
        .and_where(col(R, "plugin").eq(plugin.as_str()))
        .and_where(col(R, "collection").eq(name));
    for condition in filter {
        let kind = *collection
            .indexes
            .get(&condition.field)
            .ok_or_else(|| ServiceError::invalid("a condition on a field that is no index"))?;
        let key = |value: &Value| {
            let value = kind
                .read(value)
                .ok_or_else(|| ServiceError::invalid("a condition has an unusable value"))?;
            let key = sort_key(&value);
            storable(&key)?;
            Ok::<_, ServiceError>(key)
        };
        let mut having = Sql::select();
        having
            .column("id")
            .from(RECORD_INDEX)
            .and_where(Expr::col("plugin").eq(plugin.as_str()))
            .and_where(Expr::col("collection").eq(name))
            .and_where(Expr::col("field").eq(condition.field.as_str()));
        let found = Expr::col("sort_key");
        let value = &condition.value;
        let test: Option<SimpleExpr> = match condition.op {
            Op::Missing | Op::Present => None,
            Op::Eq => Some(found.eq(key(value)?)),
            Op::Ne => Some(found.ne(key(value)?)),
            Op::Lt => Some(found.lt(key(value)?)),
            Op::Lte => Some(found.lte(key(value)?)),
            Op::Gt => Some(found.gt(key(value)?)),
            Op::Gte => Some(found.gte(key(value)?)),
            Op::In => {
                let values = value.as_array().map(Vec::as_slice).unwrap_or_default();
                Some(found.is_in(values.iter().map(key).collect::<ServiceResult<Vec<_>>>()?))
            }
            Op::StartsWith => Some(starts_with(dialect, found, &key(value)?)?),
        };
        if let Some(test) = test {
            having.and_where(test);
        }
        select.and_where(if condition.op == Op::Missing {
            col(R, "id").not_in_subquery(having)
        } else {
            col(R, "id").in_subquery(having)
        });
    }
    Ok(select)
}

/// Whether the text `found` starts with `prefix`.
fn starts_with(dialect: Dialect, found: Expr, prefix: &str) -> Result<Expr> {
    let length = i64::try_from(prefix.chars().count()).unwrap_or(i64::MAX);
    let start = frag_with(
        dialect,
        "SUBSTR(?, 1, ?)",
        [found.clone(), integer(dialect, length)?],
    )?;
    // The first comparison is what an index can answer.
    Ok(found.gte(prefix).and(start.eq(prefix)))
}

/// A bound integer of the type PostgreSQL's `SUBSTR` takes.
fn integer(dialect: Dialect, value: i64) -> Result<Expr> {
    match dialect {
        Dialect::Postgres => frag(dialect, "CAST(? AS INTEGER)", [value]),
        _ => Ok(Expr::val(value)),
    }
}

/// Nulls after everything else, on every database.
fn nulls_last(value: Expr) -> Expr {
    Expr::case(value.is_null(), Expr::val(1_i64))
        .finally(Expr::val(0_i64))
        .into()
}

/// Where a page ended: the sort key of its last record (none: it has no value), and its id.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Position {
    key: Option<String>,
    id: String,
}

pub(crate) async fn query(
    db: &Db,
    plugin: &Identifier,
    name: &str,
    collection: &Collection,
    query: &Query,
) -> ServiceResult<Page> {
    const S: &str = "s";
    query.check(collection)?;
    let mut select = matching(db.dialect(), plugin, name, collection, &query.filter)?;
    for word in words_of(query.matches.as_deref().unwrap_or_default()) {
        let holding = Sql::select()
            .column("id")
            .from(RECORD_WORDS)
            .and_where(Expr::col("plugin").eq(plugin.as_str()))
            .and_where(Expr::col("collection").eq(name))
            .and_where(starts_with(db.dialect(), Expr::col("word"), &word)?)
            .to_owned();
        select.and_where(col(R, "id").in_subquery(holding));
    }
    select.columns([(R, "id"), (R, "version"), (R, "value")]);
    let position: Option<Position> = query
        .cursor
        .as_deref()
        .map(|cursor| {
            serde_json::from_str::<Position>(cursor)
                .ok()
                .filter(|at| {
                    storable(&at.id).is_ok()
                        && at.key.as_deref().is_none_or(|key| storable(key).is_ok())
                })
                .ok_or_else(|| ServiceError::invalid("the cursor is not one this host made"))
        })
        .transpose()?;
    if let Some(sort) = &query.sort {
        join_index(&mut select, S, plugin, name, &sort.field);
        select.column((S, "sort_key"));
        if let Some(Position { key, id }) = &position {
            let later = col(R, "id").gt(id.as_str());
            select.cond_where(match key {
                Some(key) => {
                    let beyond = if sort.descending {
                        col(S, "sort_key").lt(key.as_str())
                    } else {
                        col(S, "sort_key").gt(key.as_str())
                    };
                    Cond::any()
                        .add(beyond)
                        .add(col(S, "sort_key").eq(key.as_str()).and(later))
                        .add(col(S, "sort_key").is_null())
                }
                None => Cond::all().add(col(S, "sort_key").is_null()).add(later),
            });
        }
        let order = if sort.descending {
            Order::Desc
        } else {
            Order::Asc
        };
        select
            .order_by_expr(nulls_last(col(S, "sort_key")), Order::Asc)
            .order_by((S, "sort_key"), order);
    } else {
        select.expr(Expr::val(Option::<String>::None));
        if let Some(position) = &position {
            select.and_where(col(R, "id").gt(position.id.as_str()));
        }
    }
    let limit = query.limit.unwrap_or(DEFAULT_QUERY_LIMIT);
    select
        .order_by((R, "id"), Order::Asc)
        .limit(u64::from(limit) + 1);
    let mut rows: Vec<(String, i64, String, Option<String>)> = db.fetch_all(&select).await?;
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = rows.len() > limit;
    rows.truncate(limit);
    let next = match rows.last() {
        Some((id, _, _, key)) if more => Some(
            serde_json::to_string(&Position {
                key: key.clone(),
                id: id.clone(),
            })
            .map_err(Error::internal)?,
        ),
        _ => None,
    };
    let items = rows
        .into_iter()
        .map(|(id, version, value, _)| {
            Ok(Stored {
                id,
                version: version.cast_unsigned(),
                value: decode(&value)?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(Page { items, next })
}

/// A row of any number of text columns.
struct Cells(Vec<Option<String>>);

impl<'r, R> FromRow<'r, R> for Cells
where
    R: Row,
    usize: ColumnIndex<R>,
    Option<String>: Decode<'r, R::Database> + Type<R::Database>,
{
    fn from_row(row: &'r R) -> sqlx::Result<Self> {
        (0..row.len())
            .map(|at| row.try_get(at))
            .collect::<sqlx::Result<_>>()
            .map(Self)
    }
}

/// `value` as text that reads back as the same number.
fn as_text(dialect: Dialect, value: Expr) -> Result<Expr> {
    let sql = match dialect {
        Dialect::Postgres | Dialect::Sqlite => "CAST(? AS TEXT)",
        Dialect::MySql => "CAST(? AS CHAR)",
    };
    frag_with(dialect, sql, [value])
}

/// The first `length` characters of a time: its hour, day, month or year.
fn bucket_start(dialect: Dialect, every: Every, key: Expr) -> Result<Expr> {
    let sql = match every {
        Every::Hour => "SUBSTR(?, 1, 13)",
        Every::Day | Every::Week => "SUBSTR(?, 1, 10)",
        Every::Month => "SUBSTR(?, 1, 7)",
        Every::Year => "SUBSTR(?, 1, 4)",
    };
    frag_with(dialect, sql, [key])
}

/// What [`bucket_start`] cut a time to, as the start of the bucket.
fn bucket_time(every: Every, cut: &str) -> Option<String> {
    const REST: &str = "0001-01-01T00:00:00Z";
    every.start(&format!("{cut}{}", REST.get(cut.len()..)?))
}

/// What the database computes of one field in one group, from which every measure of it (and
/// of a week put together from days) follows.
#[derive(Debug, Clone, Default, PartialEq)]
struct Part {
    /// Records with a value.
    count: i64,
    min: Option<String>,
    max: Option<String>,
    /// The sum of an integer field.
    whole: i128,
    /// The sum of a number field.
    fraction: f64,
}

/// The columns of a [`Part`], in order.
const PART: usize = 6;

/// 2^32: sums of the halves of 64-bit integers cannot overflow one.
const HALF: i128 = 1 << 32;

impl Part {
    /// The expressions of the columns, over index rows `alias`.
    fn columns(dialect: Dialect, alias: &str) -> Result<[Expr; PART]> {
        let whole = || [col(alias, "whole")];
        let (high, low) = match dialect {
            Dialect::MySql => (
                frag_with(dialect, "SUM(? DIV 4294967296)", whole())?,
                frag_with(dialect, "SUM(? % 4294967296)", whole())?,
            ),
            _ => (
                frag_with(dialect, "SUM(? / 4294967296)", whole())?,
                frag_with(dialect, "SUM(? % 4294967296)", whole())?,
            ),
        };
        let fraction = [col(alias, "fraction")];
        let fraction = match dialect {
            Dialect::Postgres => frag_with(
                dialect,
                "CAST(SUM(CAST(? AS DOUBLE PRECISION)) AS TEXT)",
                fraction,
            )?,
            Dialect::MySql => frag_with(dialect, "CAST(SUM(CAST(? AS DOUBLE)) AS CHAR)", fraction)?,
            // SQLite's own cast to text keeps 15 digits only.
            Dialect::Sqlite => {
                frag_with(dialect, "printf('%!.17g', SUM(CAST(? AS REAL)))", fraction)?
            }
        };
        Ok([
            as_text(dialect, col(alias, "sort_key").count())?,
            col(alias, "sort_key").min(),
            col(alias, "sort_key").max(),
            as_text(dialect, high)?,
            as_text(dialect, low)?,
            fraction,
        ])
    }

    fn read(cells: &[Option<String>]) -> Result<Self> {
        let cell = |at: usize| cells.get(at).and_then(Option::as_deref);
        let whole = |at: usize| cell(at).map_or(Ok(0), whole::<i128>);
        Ok(Self {
            count: cell(0).map_or(Ok(0), whole_count)?,
            min: cell(1).map(str::to_owned),
            max: cell(2).map(str::to_owned),
            whole: whole(3)? * HALF + whole(4)?,
            fraction: match cell(5) {
                Some(text) => text.parse().map_err(Error::internal)?,
                None => 0.0,
            },
        })
    }

    fn add(&mut self, other: Self) {
        self.count += other.count;
        self.min = [self.min.take(), other.min].into_iter().flatten().min();
        self.max = Ord::max(self.max.take(), other.max);
        self.whole += other.whole;
        self.fraction += other.fraction;
    }

    fn value(&self, op: MeasureOp, kind: IndexType) -> ServiceResult<Value> {
        let read = |key: &Option<String>| {
            key.as_deref()
                .map_or(Value::Null, |key| from_sort_key(kind, key))
        };
        Ok(match op {
            MeasureOp::Min => read(&self.min),
            MeasureOp::Max => read(&self.max),
            _ if self.count == 0 => Value::Null,
            MeasureOp::Count => Value::from(self.count),
            MeasureOp::Sum if kind == IndexType::Integer => Value::from(
                i64::try_from(self.whole)
                    .map_err(|_| ServiceError::invalid("the sum does not fit an integer"))?,
            ),
            MeasureOp::Sum => number(self.fraction),
            MeasureOp::Avg if kind == IndexType::Integer => {
                Value::from(self.whole as f64 / self.count as f64)
            }
            MeasureOp::Avg => Value::from(self.fraction / self.count as f64),
        })
    }
}

fn whole<T: std::str::FromStr>(text: &str) -> Result<T>
where
    T::Err: std::fmt::Display,
{
    text.parse().map_err(Error::internal)
}

fn whole_count(text: &str) -> Result<i64> {
    whole(text)
}

/// One group as the database, or a week put together here, has it.
#[derive(Debug, Clone, Default)]
struct Tally {
    records: i64,
    parts: Vec<Part>,
}

/// The time bucket and the sort key of each field grouped by; `None` sorts first.
type GroupKey = (Option<String>, Vec<Option<String>>);

pub(crate) async fn aggregate(
    db: &Db,
    plugin: &Identifier,
    name: &str,
    collection: &Collection,
    aggregate: &Aggregate,
) -> ServiceResult<Groups> {
    aggregate.check(collection)?;
    let dialect = db.dialect();
    let measured: Vec<&str> = {
        let fields: std::collections::BTreeSet<&str> = aggregate
            .measures
            .values()
            .filter_map(|measure| measure.field.as_deref())
            .collect();
        fields.into_iter().collect()
    };
    let mut select = matching(dialect, plugin, name, collection, &aggregate.filter)?;
    let mut group_by = Vec::new();
    match &aggregate.bucket {
        Some(bucket) => {
            join_index(&mut select, "b", plugin, name, &bucket.field);
            let start = bucket_start(dialect, bucket.every, col("b", "sort_key"))?;
            select.expr_as(start.clone(), "bucket");
            group_by.push(start);
        }
        None => {
            select.expr_as(Expr::val(Option::<String>::None), "bucket");
        }
    }
    for (at, field) in aggregate.group_by.iter().enumerate() {
        let alias = format!("g{at}");
        join_index(&mut select, &alias, plugin, name, field);
        let key = col(&alias, "sort_key");
        select.expr_as(key.clone(), alias);
        group_by.push(key);
    }
    select.expr_as(as_text(dialect, col(R, "id").count())?, "records");
    for (at, field) in measured.iter().enumerate() {
        let alias = format!("m{at}");
        join_index(&mut select, &alias, plugin, name, field);
        for (part, column) in Part::columns(dialect, &alias)?.into_iter().enumerate() {
            select.expr_as(column, format!("{alias}_{part}"));
        }
    }
    if !group_by.is_empty() {
        select.add_group_by(group_by);
    }
    let limit = aggregate.limit.unwrap_or(DEFAULT_GROUPS);
    let weekly = aggregate
        .bucket
        .as_ref()
        .is_some_and(|bucket| bucket.every == Every::Week);
    // The first groups in key order are chosen by the database; the largest are found, and
    // weeks put together from days, here.
    let statement = if weekly || aggregate.largest.is_some() {
        select.limit(MAX_READ_GROUPS + 1);
        select
    } else {
        ordered(select, aggregate, u64::from(limit) + 1)
    };
    let rows: Vec<Cells> = db.fetch_all(&statement).await?;
    if rows.len() as u64 > MAX_READ_GROUPS {
        return Err(ServiceError::too_large(
            "too many groups to put together: narrow the filter",
        ));
    }
    let mut tallies: BTreeMap<GroupKey, Tally> = BTreeMap::new();
    for Cells(cells) in rows {
        let fields = aggregate.group_by.len();
        let bucket = match (&aggregate.bucket, cells.first()) {
            (Some(bucket), Some(Some(cut))) => bucket_time(bucket.every, cut),
            _ => None,
        };
        let keys = cells.iter().skip(1).take(fields).cloned().collect();
        let records = match cells.get(1 + fields) {
            Some(Some(count)) => whole_count(count)?,
            _ => 0,
        };
        let parts = cells
            .get(2 + fields..)
            .unwrap_or_default()
            .chunks(PART)
            .map(Part::read)
            .collect::<Result<Vec<_>>>()?;
        let tally = tallies.entry((bucket, keys)).or_insert_with(|| Tally {
            records: 0,
            parts: vec![Part::default(); parts.len()],
        });
        tally.records += records;
        for (sum, part) in tally.parts.iter_mut().zip(parts) {
            sum.add(part);
        }
    }
    let mut groups = tallies
        .into_iter()
        .map(|((bucket, keys), tally)| {
            let key = aggregate
                .group_by
                .iter()
                .zip(keys)
                .map(|(field, key)| {
                    let kind = collection.indexes.get(field);
                    let value = match (kind, key) {
                        (Some(kind), Some(key)) => from_sort_key(*kind, &key),
                        _ => Value::Null,
                    };
                    (field.clone(), value)
                })
                .collect();
            let values = aggregate
                .measures
                .iter()
                .map(|(name, measure)| {
                    let part = measure.field.as_deref().and_then(|field| {
                        let at = measured.binary_search(&field).ok()?;
                        Some((tally.parts.get(at)?, *collection.indexes.get(field)?))
                    });
                    let value = match part {
                        Some((part, kind)) => part.value(measure.op, kind)?,
                        None => Value::from(tally.records),
                    };
                    Ok((name.clone(), value))
                })
                .collect::<ServiceResult<_>>()?;
            Ok(Group {
                bucket,
                key,
                values,
            })
        })
        .collect::<ServiceResult<Vec<_>>>()?;
    if let Some(largest) = &aggregate.largest {
        // Stable: equal values keep the key order.
        groups.sort_by(|a, b| descending(a.values.get(largest), b.values.get(largest)));
    }
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let truncated = groups.len() > limit;
    groups.truncate(limit);
    Ok(Groups { groups, truncated })
}

/// The first `limit` groups by bucket, then by group, those without a value first.
fn ordered(grouped: SelectStatement, aggregate: &Aggregate, limit: u64) -> SelectStatement {
    let mut select = Sql::select();
    select
        .column(corlith_db::sea_query::Asterisk)
        .from_subquery(grouped, "grouped");
    let keys = (0..aggregate.group_by.len()).map(|at| format!("g{at}"));
    for key in std::iter::once("bucket".to_owned()).chain(keys) {
        select
            .order_by_expr(nulls_last(Expr::col(key.clone())), Order::Desc)
            .order_by(key, Order::Asc);
    }
    select.limit(limit);
    select
}

/// Larger values first, none last.
fn descending(a: Option<&Value>, b: Option<&Value>) -> Ordering {
    let rank = |value: Option<&Value>| value.is_some_and(|value| !value.is_null());
    let by_value = match (a, b) {
        (Some(Value::String(a)), Some(Value::String(b))) => b.cmp(a),
        (Some(Value::Bool(a)), Some(Value::Bool(b))) => b.cmp(a),
        (Some(a), Some(b)) => match (a.as_i64(), b.as_i64()) {
            (Some(a), Some(b)) => b.cmp(&a),
            _ => b
                .as_f64()
                .partial_cmp(&a.as_f64())
                .unwrap_or(Ordering::Equal),
        },
        _ => Ordering::Equal,
    };
    rank(b).cmp(&rank(a)).then(by_value)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_cut_time_is_the_start_of_its_bucket() {
        for (every, cut, start) in [
            (Every::Hour, "2026-12-31T23", "2026-12-31T23:00:00Z"),
            (Every::Day, "2026-12-31", "2026-12-31T00:00:00Z"),
            (Every::Week, "2026-12-31", "2026-12-28T00:00:00Z"),
            (Every::Month, "2026-12", "2026-12-01T00:00:00Z"),
            (Every::Year, "2026", "2026-01-01T00:00:00Z"),
        ] {
            assert_eq!(bucket_time(every, cut).as_deref(), Some(start));
        }
    }

    #[test]
    fn larger_values_come_first_and_none_last() {
        let mut values = [json!(null), json!(1.5), json!(9), json!(null), json!(10)];
        values.sort_by(|a, b| descending(Some(a), Some(b)));
        assert_eq!(json!(values), json!([10, 9, 1.5, null, null]));
        let mut texts = [json!("a"), json!(null), json!("b")];
        texts.sort_by(|a, b| descending(Some(a), Some(b)));
        assert_eq!(json!(texts), json!(["b", "a", null]));
    }
}
