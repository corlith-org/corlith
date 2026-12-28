//! Grouping the rows of an [`EntityQuery`]: how many share a value of a field, or name the same
//! item through a reference field, with figures of their numbers and dates.
//!
//! One statement, whatever the number of groups: an inner select gives each row its group and
//! the values to be summed up, an outer one groups by them. What applies to a query applies
//! here: every row counted passed the query with its access restrictions, and an item a
//! reference names groups rows only if it passes the reference's own query ([`Through`]) — one
//! that does not is as good as not named, so its rows fall into the group of those without.
//!
//! A row is in one group of a field's value (a field holding a list counts as empty), and in
//! one group for **each** item its reference field names.

use corlith_core::{Identifier, Result};
use corlith_db::Db;
use corlith_db::json::{self, JsonDialect};
use corlith_db::sea_query::{
    Asterisk, Expr, ExprTrait, Func, JoinType, Order, Query, SelectStatement,
};
use corlith_db::sqlx::{self, ColumnIndex, Decode, FromRow, Row, Type};
use serde_json::{Number, Value};
use uuid::Uuid;

use crate::entity::{E, col};
use crate::query::{Direction, EntityQuery, Through};

/// Most groups one question answers.
pub const MAX_GROUPS: u32 = 101;

/// What rows are grouped by.
#[derive(Debug, Clone, PartialEq)]
pub enum GroupBy {
    /// The one value of a field.
    Field(Identifier),
    /// Each item a reference field names, of those that pass its query.
    Reference(Through),
}

/// The order of groups; the group of rows without a value is always last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupOrder {
    /// By value, or by the title of the item.
    Key,
    /// By how many rows they have, then by key.
    Count,
}

/// How to group, and which fields to sum up.
#[derive(Debug, Clone, PartialEq)]
pub struct Grouping {
    pub by: GroupBy,
    /// The number and date fields [`Group::figures`] are given for, in this order.
    pub fields: Vec<Identifier>,
    pub order: GroupOrder,
    pub direction: Direction,
    /// Clamped to `1..=`[`MAX_GROUPS`].
    pub limit: u32,
}

/// What the rows of a group share.
#[derive(Debug, Clone, PartialEq)]
pub enum GroupKey {
    /// They have no value, or name no item that passes.
    None,
    /// A boolean, a number or a text.
    Value(Value),
    Item(Uuid),
}

/// The figures of one field over a group.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Figures {
    /// How many rows have a number or a text (a date) in the field.
    pub count: u64,
    /// The sum of its numbers; none without any.
    pub sum: Option<Number>,
    pub average: Option<Number>,
    /// The smallest and the largest number, or for dates (stored in a form whose text order is
    /// the order of time) the earliest and the latest.
    pub min: Option<Value>,
    pub max: Option<Value>,
}

/// One group of rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub key: GroupKey,
    pub count: u64,
    /// One for each of [`Grouping::fields`].
    pub figures: Vec<Figures>,
}

/// The columns of the inner select by place, so that no name is made from outside text.
fn value_column(index: usize, what: char) -> String {
    format!("{what}{index}")
}

impl Grouping {
    pub(crate) async fn run(&self, db: &Db, query: &EntityQuery) -> Result<Vec<Group>> {
        let statement = self.statement(json::for_backend(db.backend()), query)?;
        Ok(match self.by {
            GroupBy::Field(_) => db
                .fetch_all::<ValueRow>(&statement)
                .await?
                .into_iter()
                .map(|row| row.group)
                .collect(),
            GroupBy::Reference(_) => db
                .fetch_all::<ItemRow>(&statement)
                .await?
                .into_iter()
                .map(|row| row.group)
                .collect(),
        })
    }

    fn statement(&self, json: &dyn JsonDialect, query: &EntityQuery) -> Result<SelectStatement> {
        let x = |column: String| Expr::col(("x", column));
        let key = |column: &'static str| Expr::col(("x", column));
        let mut outer = Query::select();
        // What the groups are told apart by; the first says whether there is a value.
        let keys: &[&'static str] = match self.by {
            GroupBy::Field(_) => &["k_rank", "k_number", "k_text"],
            GroupBy::Reference(_) => &["k_id", "k_text"],
        };
        match self.by {
            GroupBy::Field(_) => {
                for column in keys {
                    outer.expr(json.as_text(key(column))?);
                }
            }
            GroupBy::Reference(_) => {
                outer.column(("x", "k_id"));
            }
        }
        outer.expr(Func::count(Expr::col(Asterisk)));
        for index in 0..self.fields.len() {
            let (number, text) = (value_column(index, 'n'), value_column(index, 't'));
            outer
                .expr(json.sum(x(number.clone()))?)
                .expr(x(number.clone()).count())
                .expr(json.as_text(x(number.clone()).min())?)
                .expr(json.as_text(x(number).max())?)
                .expr(x(text.clone()).count())
                .expr(json.as_text(x(text.clone()).min())?)
                .expr(json.as_text(x(text).max())?);
        }
        outer.from_subquery(self.rows(json, query)?, "x");
        for column in keys {
            outer.group_by_col(("x", *column));
        }
        let direction = match self.direction {
            Direction::Asc => Order::Asc,
            Direction::Desc => Order::Desc,
        };
        outer.order_by_expr(key(keys[0]).is_null(), Order::Asc);
        let by_key = match self.order {
            GroupOrder::Key => direction,
            GroupOrder::Count => {
                outer.order_by_expr(Func::count(Expr::col(Asterisk)).into(), direction);
                Order::Asc
            }
        };
        let order: &[&'static str] = match self.by {
            GroupBy::Field(_) => keys,
            GroupBy::Reference(_) => &["k_text", "k_id"],
        };
        for column in order {
            outer.order_by(("x", *column), by_key.clone());
        }
        outer.limit(u64::from(self.limit.clamp(1, MAX_GROUPS)));
        Ok(outer)
    }

    /// Each row that passes `query` with its group and the values of the fields.
    fn rows(&self, json: &dyn JsonDialect, query: &EntityQuery) -> Result<SelectStatement> {
        let mut inner = Query::select();
        inner
            .from_as("entities", E)
            .and_where(query.filter(json)?)
            // Every row. A limit keeps the select apart from the one around it: MySQL would
            // make one of them, and then finds wrong rows for a condition on a field.
            .limit(i64::MAX.unsigned_abs());
        match &self.by {
            GroupBy::Field(field) => {
                let keys = json.sort_keys(col("fields"), field)?;
                // A list or an object is no value to group by.
                let scalar = keys.rank.clone().is_in([1, 2, 3]);
                inner
                    .expr_as(Expr::case(scalar, keys.rank), "k_rank")
                    .expr_as(keys.number, "k_number")
                    .expr_as(keys.text, "k_text");
            }
            GroupBy::Reference(through) => {
                inner
                    .expr_as(Expr::col(("t", "id")), "k_id")
                    .expr_as(json.text_order(Expr::col(("t", "title_folded")))?, "k_text")
                    .join_subquery(
                        JoinType::LeftJoin,
                        through.pairs(json)?,
                        "g",
                        Expr::col(("g", "source_id")).equals((E, "id")),
                    )
                    .join_as(
                        JoinType::LeftJoin,
                        "entities",
                        "t",
                        Expr::col(("t", "id")).equals(("g", "target_id")),
                    );
            }
        }
        for (index, field) in self.fields.iter().enumerate() {
            let keys = json.sort_keys(col("fields"), field)?;
            // A boolean sorts as a number, and is none.
            let number = Expr::case(keys.rank.eq(2), keys.number);
            inner
                .expr_as(number, value_column(index, 'n'))
                .expr_as(keys.text, value_column(index, 't'));
        }
        Ok(inner)
    }
}

/// The number `text` says: a whole one where it is one and fits, else the nearest double.
fn number(text: &str) -> Option<Number> {
    let text = text.trim();
    let whole = match text.split_once('.') {
        Some((whole, rest)) if rest.bytes().all(|digit| digit == b'0') => whole,
        _ => text,
    };
    if let Ok(whole) = whole.parse::<i64>() {
        return Some(whole.into());
    }
    text.parse().ok().and_then(Number::from_f64)
}

/// `sum` over `count` numbers.
fn average(sum: &Number, count: u64) -> Option<Number> {
    // Far more precise than any site shows it.
    #[allow(clippy::cast_precision_loss)]
    let average = sum.as_f64()? / (count as f64);
    number(&average.to_string())
}

/// A group whose first three columns are its key: rank, number and text.
struct ValueRow {
    group: Group,
}

/// A group whose first column is an item's id.
struct ItemRow {
    group: Group,
}

/// The count at `at` and the figures after it.
fn counted<'r, R>(row: &'r R, at: usize) -> sqlx::Result<(u64, Vec<Figures>)>
where
    R: Row,
    usize: ColumnIndex<R>,
    i64: Decode<'r, R::Database> + Type<R::Database>,
    Option<String>: Decode<'r, R::Database> + Type<R::Database>,
{
    let count = |at: usize| -> sqlx::Result<u64> {
        Ok(u64::try_from(row.try_get::<i64, _>(at)?).unwrap_or_default())
    };
    let text = |at: usize| row.try_get::<Option<String>, _>(at);
    let mut figures = Vec::new();
    let mut next = at + 1;
    while next < row.len() {
        let (numbers, texts) = (count(next + 1)?, count(next + 4)?);
        figures.push(if numbers > 0 {
            let of = |at: usize| Ok::<_, sqlx::Error>(text(at)?.as_deref().and_then(number));
            let sum = of(next)?;
            Figures {
                count: numbers,
                average: sum.as_ref().and_then(|sum| average(sum, numbers)),
                sum,
                min: of(next + 2)?.map(Value::Number),
                max: of(next + 3)?.map(Value::Number),
            }
        } else {
            Figures {
                count: texts,
                min: text(next + 5)?.map(Value::String),
                max: text(next + 6)?.map(Value::String),
                ..Figures::default()
            }
        });
        next += 7;
    }
    Ok((count(at)?, figures))
}

impl<'r, R> FromRow<'r, R> for ValueRow
where
    R: Row,
    usize: ColumnIndex<R>,
    i64: Decode<'r, R::Database> + Type<R::Database>,
    Option<String>: Decode<'r, R::Database> + Type<R::Database>,
{
    fn from_row(row: &'r R) -> sqlx::Result<Self> {
        let text = |at: usize| row.try_get::<Option<String>, _>(at);
        let of = text(1)?.as_deref().and_then(number);
        let key = match text(0)?.as_deref() {
            Some("1") => of.map(|number| Value::Bool(number.as_i64() == Some(1))),
            Some("2") => of.map(Value::Number),
            Some("3") => text(2)?.map(Value::String),
            _ => None,
        };
        let (count, figures) = counted(row, 3)?;
        Ok(Self {
            group: Group {
                key: key.map_or(GroupKey::None, GroupKey::Value),
                count,
                figures,
            },
        })
    }
}

impl<'r, R> FromRow<'r, R> for ItemRow
where
    R: Row,
    usize: ColumnIndex<R>,
    i64: Decode<'r, R::Database> + Type<R::Database>,
    Option<String>: Decode<'r, R::Database> + Type<R::Database>,
    Option<Uuid>: Decode<'r, R::Database> + Type<R::Database>,
{
    fn from_row(row: &'r R) -> sqlx::Result<Self> {
        let id: Option<Uuid> = row.try_get(0)?;
        let (count, figures) = counted(row, 1)?;
        Ok(Self {
            group: Group {
                key: id.map_or(GroupKey::None, GroupKey::Item),
                count,
                figures,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use corlith_db::Backend;
    use corlith_db::sea_query::{MysqlQueryBuilder, PostgresQueryBuilder, SqliteQueryBuilder};

    use super::*;
    use crate::query::Restriction;

    fn name(text: &str) -> Identifier {
        Identifier::new(text).expect("valid")
    }

    #[test]
    fn numbers_are_whole_where_they_are() {
        assert_eq!(number("5"), Some(5.into()));
        assert_eq!(number("5.000000"), Some(5.into()));
        assert_eq!(number("-12.0"), Some((-12).into()));
        assert_eq!(number("0.3"), Number::from_f64(0.3));
        assert_eq!(number("1e3"), Number::from_f64(1000.0));
        assert_eq!(number("many"), None);
        assert_eq!(number("Infinity"), None);
        assert_eq!(average(&10.into(), 4), Number::from_f64(2.5));
        assert_eq!(average(&10.into(), 5), Some(2.into()));
    }

    #[test]
    fn names_and_values_are_bound() {
        let evil = "x'); DROP TABLE entities; --";
        let query = EntityQuery::new(name("content")).title_contains(evil);
        let terms = EntityQuery::new(name("term"))
            .subtype(name("secret_set"))
            .restrict(Restriction::TitleContains(evil.to_owned()));
        for by in [
            GroupBy::Field(name("secret_field")),
            GroupBy::Reference(Through::new(name("secret_field"), terms)),
        ] {
            for order in [GroupOrder::Key, GroupOrder::Count] {
                let grouping = Grouping {
                    by: by.clone(),
                    fields: vec![name("secret_price"), name("secret_date")],
                    order,
                    direction: Direction::Desc,
                    limit: 5000,
                };
                for backend in Backend::ALL {
                    let statement = grouping
                        .statement(json::for_backend(backend), &query)
                        .expect("builds");
                    let (sql, values) = match backend {
                        Backend::Postgres => statement.build(PostgresQueryBuilder),
                        Backend::MySql | Backend::MariaDb => statement.build(MysqlQueryBuilder),
                        Backend::Sqlite => statement.build(SqliteQueryBuilder),
                    };
                    assert!(
                        !sql.contains("DROP") && !sql.contains("secret"),
                        "{backend:?}: {sql}"
                    );
                    let placeholders = match backend {
                        Backend::Postgres => sql.matches('$').count(),
                        _ => sql.matches('?').count(),
                    };
                    assert_eq!(placeholders, values.0.len(), "{backend:?}: {sql}");
                    let most = corlith_db::sea_query::Value::from(u64::from(MAX_GROUPS));
                    assert_eq!(values.0.last(), Some(&most), "{backend:?}");
                }
            }
        }
    }
}
