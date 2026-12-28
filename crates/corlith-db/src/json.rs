//! The JSON layer: operations on JSON documents stored in a [`Type::Json`] column, with the
//! same meaning on every backend.
//!
//! [`JsonDialect`] has one implementation per dialect family ([`for_backend`]); MySQL and
//! MariaDB share one, which copes with their differences (MySQL turns a JSON `null` element
//! of `JSON_TABLE` into SQL `NULL`, MariaDB keeps it as `'null'`).
//!
//! Semantics, identical everywhere:
//!
//! * **Elements.** A field holding an array is tested element by element; any other value
//!   counts as one element, and an absent field as one JSON `null` ([`JsonDialect::any_element`]).
//! * **Typed tests.** A [`Test`] never compares JSON text: [`Scalar`] equality first checks
//!   the JSON type, so `"1"` never equals `1` and `true` never equals `1`.
//! * **Numbers** compare numerically: exactly on Postgres (`numeric`) and MySQL/MariaDB
//!   (`DECIMAL(65,30)`, so within ±10³⁵ and to 30 decimal places); on SQLite integers are
//!   exact (64-bit) and other numbers compare as IEEE doubles.
//! * **Text** compares by UTF-8 bytes (code point order), with trailing spaces significant.
//!   Substring search ([`Test::Contains`]) is byte-wise too; callers fold case in Rust and
//!   search a folded mirror of the document.
//! * **Sorting** ([`JsonDialect::sort_keys`]) ranks by JSON type (boolean, number, string,
//!   array, object), then by number, then by text; a missing or `null` value has no rank
//!   and the caller sorts it last.
//!
//! Field names are [`Identifier`]s; the JSON path is built from them here and always bound
//! as a value, never written into the SQL text. Everything is built with [`frag_with`].
//!
//! [`Type::Json`]: crate::schema::Type::Json

use std::fmt::Debug;

use corlith_core::{Identifier, Result};
use sea_query::{Expr, ExprTrait, Value};
use serde_json::Number;

use crate::backend::{Backend, Dialect};
use crate::sql::{frag, frag_with};

/// A JSON scalar a value can be tested against.
#[derive(Debug, Clone, PartialEq)]
pub enum Scalar {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
}

impl Scalar {
    /// The scalar for `value`; `None` for an object or array, which cannot be compared.
    pub fn from_json(value: &serde_json::Value) -> Option<Self> {
        match value {
            serde_json::Value::Null => Some(Self::Null),
            serde_json::Value::Bool(b) => Some(Self::Bool(*b)),
            serde_json::Value::Number(n) => Some(Self::Number(n.clone())),
            serde_json::Value::String(s) => Some(Self::String(s.clone())),
            serde_json::Value::Array(_) | serde_json::Value::Object(_) => None,
        }
    }
}

/// An ordering comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmp {
    Lt,
    Lte,
    Gt,
    Gte,
}

/// A test on one element. Every test is false (never `NULL`) for an element of another
/// type: a number bound never matches a string and vice versa.
#[derive(Debug, Clone, PartialEq)]
pub enum Test {
    /// Typed equality.
    Is(Scalar),
    /// Typed equality with any of these (none: false).
    In(Vec<Scalar>),
    /// A number compared with the bound.
    Number(Cmp, Number),
    /// A string compared byte-wise with the bound.
    Text(Cmp, String),
    /// A string containing this text, byte-wise.
    Contains(String),
    /// Anything but JSON `null`.
    Present,
    /// The inner test does not hold (`NULL` counts as not holding).
    Not(Box<Test>),
    /// Every test holds (none: true).
    All(Vec<Test>),
    /// A constant.
    Const(bool),
}

/// The three keys a field sorts by: type rank, number, text. Sort by `rank IS NULL` first
/// to put missing and `null` values last.
#[derive(Debug, Clone)]
pub struct SortKeys {
    pub rank: Expr,
    pub number: Expr,
    pub text: Expr,
}

/// The JSON path of a top-level field, `$."name"` (bound, never spliced).
pub fn path(field: &Identifier) -> String {
    format!("$.\"{field}\"")
}

/// The JSON operations of one dialect family. The required methods are the primitives;
/// the provided ones compose them identically for every dialect.
pub trait JsonDialect: Send + Sync + Debug {
    fn dialect(&self) -> Dialect;

    /// `true` when some element of `doc`'s `field` satisfies `predicate`, which refers to
    /// the element through [`null`](Self::null), [`number`](Self::number) and the like.
    fn elements(&self, doc: Expr, field: &Identifier, predicate: Expr) -> Result<Expr>;
    /// The element is JSON `null` (`Some(false)`: anything else; `None`: either).
    fn null(&self, is: bool) -> Result<Expr>;
    /// The element is the JSON boolean `value`.
    fn boolean(&self, value: bool) -> Result<Expr>;
    /// The element as an exact number, `NULL` unless it is a number.
    fn number(&self) -> Result<Expr>;
    /// A number bound comparable with [`number`](Self::number).
    fn number_bound(&self, value: &Number) -> Result<Expr>;
    /// The element as byte-comparable text, `NULL` unless it is a string.
    fn text(&self) -> Result<Expr>;
    /// A text bound comparable with [`text`](Self::text).
    fn text_bound(&self, value: &str) -> Result<Expr>;
    /// `haystack` (text) contains `needle`, byte-wise.
    fn contains(&self, haystack: Expr, needle: &str) -> Result<Expr>;
    /// Text in byte order, for `ORDER BY`.
    fn text_order(&self, text: Expr) -> Result<Expr>;
    /// `doc` without the top-level key `field`.
    fn remove_key(&self, doc: Expr, field: &Identifier) -> Result<Expr>;
    /// `doc` has the top-level key `field` (with any value, `null` included).
    fn has_key(&self, doc: Expr, field: &Identifier) -> Result<Expr>;
    /// How `doc`'s `field` sorts (see the module docs).
    fn sort_keys(&self, doc: Expr, field: &Identifier) -> Result<SortKeys>;
    /// `value` (a number, or text as [`text_order`](Self::text_order) or
    /// [`sort_keys`](Self::sort_keys) gives it) as text every backend decodes alike.
    fn as_text(&self, value: Expr) -> Result<Expr>;
    /// The sum of the numbers `number` over a group, as text (`NULL` counts as nothing).
    /// Exact on Postgres and MySQL/MariaDB; an IEEE double on SQLite, whose exact sum fails the
    /// whole statement when it passes 64 bits.
    fn sum(&self, number: Expr) -> Result<Expr>;

    /// `true` when some element of `doc`'s `field` passes `test`; never `NULL`.
    fn any_element(&self, doc: Expr, field: &Identifier, test: &Test) -> Result<Expr> {
        let predicate = self.test(test)?;
        self.elements(doc, field, predicate)
    }

    /// The element test as a boolean expression.
    fn test(&self, test: &Test) -> Result<Expr> {
        let d = self.dialect();
        match test {
            Test::Is(scalar) => self.is(scalar),
            Test::In(items) => {
                let mut parts = Vec::new();
                let mut numbers = Vec::new();
                let mut texts = Vec::new();
                for item in items {
                    match item {
                        Scalar::Number(n) => numbers.push(self.number_bound(n)?),
                        Scalar::String(s) => texts.push(self.text_bound(s)?),
                        other => parts.push(self.is(other)?),
                    }
                }
                if !numbers.is_empty() {
                    parts.push(self.number()?.is_in(numbers));
                }
                if !texts.is_empty() {
                    parts.push(self.text()?.is_in(texts));
                }
                fold(d, parts, "(? OR ?)", false)
            }
            Test::Number(op, bound) => compare(d, *op, self.number()?, self.number_bound(bound)?),
            Test::Text(op, bound) => compare(d, *op, self.text()?, self.text_bound(bound)?),
            Test::Contains(needle) => self.contains(self.text()?, needle),
            Test::Present => self.null(false),
            Test::Not(inner) => frag_with(d, "(NOT COALESCE(?, FALSE))", [self.test(inner)?]),
            Test::All(items) => fold(
                d,
                items
                    .iter()
                    .map(|item| self.test(item))
                    .collect::<Result<_>>()?,
                "(? AND ?)",
                true,
            ),
            Test::Const(value) => constant(d, *value),
        }
    }

    /// Typed equality with `scalar`.
    fn is(&self, scalar: &Scalar) -> Result<Expr> {
        let d = self.dialect();
        match scalar {
            Scalar::Null => self.null(true),
            Scalar::Bool(b) => self.boolean(*b),
            Scalar::Number(n) => frag_with(d, "(? = ?)", [self.number()?, self.number_bound(n)?]),
            Scalar::String(s) => frag_with(d, "(? = ?)", [self.text()?, self.text_bound(s)?]),
        }
    }

    /// `doc` without any of `fields`.
    fn remove_keys(&self, doc: Expr, fields: &[Identifier]) -> Result<Expr> {
        fields
            .iter()
            .try_fold(doc, |doc, field| self.remove_key(doc, field))
    }

    /// `doc` has at least one of `fields` (none: false).
    fn has_any_key(&self, doc: Expr, fields: &[Identifier]) -> Result<Expr> {
        let keys = fields
            .iter()
            .map(|field| self.has_key(doc.clone(), field))
            .collect::<Result<Vec<_>>>()?;
        fold(self.dialect(), keys, "(? OR ?)", false)
    }
}

/// `TRUE` or `FALSE`.
fn constant(dialect: Dialect, value: bool) -> Result<Expr> {
    let none: [Expr; 0] = [];
    frag_with(dialect, if value { "TRUE" } else { "FALSE" }, none)
}

/// Join `parts` with a binary `joiner`; `empty` when there are none.
fn fold(dialect: Dialect, parts: Vec<Expr>, joiner: &'static str, empty: bool) -> Result<Expr> {
    let mut parts = parts.into_iter();
    let Some(first) = parts.next() else {
        return constant(dialect, empty);
    };
    parts.try_fold(first, |joined, part| {
        frag_with(dialect, joiner, [joined, part])
    })
}

fn compare(dialect: Dialect, op: Cmp, left: Expr, right: Expr) -> Result<Expr> {
    let sql = match op {
        Cmp::Lt => "(? < ?)",
        Cmp::Lte => "(? <= ?)",
        Cmp::Gt => "(? > ?)",
        Cmp::Gte => "(? >= ?)",
    };
    frag_with(dialect, sql, [left, right])
}

/// The JSON layer of `backend`.
pub fn for_backend(backend: Backend) -> &'static dyn JsonDialect {
    match backend.dialect() {
        Dialect::Postgres => &Postgres,
        Dialect::MySql => &MySql,
        Dialect::Sqlite => &Sqlite,
    }
}

fn key(field: &Identifier) -> Expr {
    Expr::val(field.as_str())
}

fn json_path(field: &Identifier) -> Expr {
    Expr::val(path(field))
}

/// `jsonb`: elements from `jsonb_array_elements`, as `el.value`.
#[derive(Debug)]
struct Postgres;

impl JsonDialect for Postgres {
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }

    fn elements(&self, doc: Expr, field: &Identifier, predicate: Expr) -> Result<Expr> {
        frag_with(
            Dialect::Postgres,
            "EXISTS (SELECT 1 FROM jsonb_array_elements(CASE WHEN jsonb_typeof(? -> ?) = \
             'array' THEN ? -> ? ELSE jsonb_build_array(? -> ?) END) AS el WHERE ?)",
            [
                doc.clone(),
                key(field),
                doc.clone(),
                key(field),
                doc,
                key(field),
                predicate,
            ],
        )
    }

    fn null(&self, is: bool) -> Result<Expr> {
        let sql = if is {
            "(jsonb_typeof(el.value) = 'null')"
        } else {
            "(jsonb_typeof(el.value) <> 'null')"
        };
        frag(Dialect::Postgres, sql, Vec::<Value>::new())
    }

    fn boolean(&self, value: bool) -> Result<Expr> {
        let sql = if value {
            "(el.value = 'true'::jsonb)"
        } else {
            "(el.value = 'false'::jsonb)"
        };
        frag(Dialect::Postgres, sql, Vec::<Value>::new())
    }

    fn number(&self) -> Result<Expr> {
        frag(
            Dialect::Postgres,
            "(CASE WHEN jsonb_typeof(el.value) = 'number' THEN (el.value #>> '{}')::numeric END)",
            Vec::<Value>::new(),
        )
    }

    fn number_bound(&self, value: &Number) -> Result<Expr> {
        frag(Dialect::Postgres, "CAST(? AS numeric)", [value.to_string()])
    }

    fn text(&self) -> Result<Expr> {
        frag(
            Dialect::Postgres,
            "(CASE WHEN jsonb_typeof(el.value) = 'string' THEN (el.value #>> '{}') END)",
            Vec::<Value>::new(),
        )
    }

    fn text_bound(&self, value: &str) -> Result<Expr> {
        frag(
            Dialect::Postgres,
            "(CAST(? AS text) COLLATE \"C\")",
            [value],
        )
    }

    fn contains(&self, haystack: Expr, needle: &str) -> Result<Expr> {
        frag_with(
            Dialect::Postgres,
            "(strpos(?, ?) > 0)",
            [haystack, self.text_bound(needle)?],
        )
    }

    fn text_order(&self, text: Expr) -> Result<Expr> {
        frag_with(Dialect::Postgres, "(? COLLATE \"C\")", [text])
    }

    fn remove_key(&self, doc: Expr, field: &Identifier) -> Result<Expr> {
        frag_with(
            Dialect::Postgres,
            "(? - CAST(? AS text))",
            [doc, key(field)],
        )
    }

    fn has_key(&self, doc: Expr, field: &Identifier) -> Result<Expr> {
        frag_with(
            Dialect::Postgres,
            "((? -> ?) IS NOT NULL)",
            [doc, key(field)],
        )
    }

    fn sort_keys(&self, doc: Expr, field: &Identifier) -> Result<SortKeys> {
        let value = frag_with(Dialect::Postgres, "(? -> ?)", [doc, key(field)])?;
        Ok(SortKeys {
            rank: frag_with(
                Dialect::Postgres,
                "(CASE jsonb_typeof(?) WHEN 'boolean' THEN 1 WHEN 'number' THEN 2 WHEN 'string' \
                 THEN 3 WHEN 'array' THEN 4 WHEN 'object' THEN 5 END)",
                [value.clone()],
            )?,
            number: frag_with(
                Dialect::Postgres,
                "(CASE jsonb_typeof(?) WHEN 'number' THEN (? #>> '{}')::numeric WHEN 'boolean' \
                 THEN CASE WHEN ? = 'true'::jsonb THEN 1 ELSE 0 END END)",
                [value.clone(), value.clone(), value.clone()],
            )?,
            text: self.text_order(frag_with(
                Dialect::Postgres,
                "(CASE WHEN jsonb_typeof(?) = 'string' THEN (? #>> '{}') END)",
                [value.clone(), value],
            )?)?,
        })
    }

    fn as_text(&self, value: Expr) -> Result<Expr> {
        frag_with(Dialect::Postgres, "CAST(? AS text)", [value])
    }

    fn sum(&self, number: Expr) -> Result<Expr> {
        frag_with(Dialect::Postgres, "CAST(SUM(?) AS text)", [number])
    }
}

/// MySQL and MariaDB: elements from `JSON_TABLE`, as `el.v`.
///
/// The test is a scalar subquery (`(SELECT 1 … LIMIT 1) IS NOT NULL`), not `EXISTS`: MySQL
/// 8.4 returns no rows for `EXISTS` over a `JSON_TABLE` that references the outer row
/// (its semijoin rewrite), while the scalar form is right on both servers.
#[derive(Debug)]
struct MySql;

impl JsonDialect for MySql {
    fn dialect(&self) -> Dialect {
        Dialect::MySql
    }

    fn elements(&self, doc: Expr, field: &Identifier, predicate: Expr) -> Result<Expr> {
        frag_with(
            Dialect::MySql,
            "((SELECT 1 FROM JSON_TABLE(IF(JSON_TYPE(JSON_EXTRACT(?, ?)) = 'ARRAY', \
             JSON_EXTRACT(?, ?), JSON_ARRAY(JSON_EXTRACT(?, ?))), '$[*]' COLUMNS (v JSON PATH \
             '$')) AS el WHERE ? LIMIT 1) IS NOT NULL)",
            [
                doc.clone(),
                json_path(field),
                doc.clone(),
                json_path(field),
                doc,
                json_path(field),
                predicate,
            ],
        )
    }

    fn null(&self, is: bool) -> Result<Expr> {
        let sql = if is {
            "(COALESCE(JSON_TYPE(el.v), 'NULL') = 'NULL')"
        } else {
            "(COALESCE(JSON_TYPE(el.v), 'NULL') <> 'NULL')"
        };
        frag(Dialect::MySql, sql, Vec::<Value>::new())
    }

    fn boolean(&self, value: bool) -> Result<Expr> {
        let sql = if value {
            "(JSON_TYPE(el.v) = 'BOOLEAN' AND CAST(JSON_UNQUOTE(el.v) AS BINARY) = CAST('true' \
             AS BINARY))"
        } else {
            "(JSON_TYPE(el.v) = 'BOOLEAN' AND CAST(JSON_UNQUOTE(el.v) AS BINARY) = CAST('false' \
             AS BINARY))"
        };
        frag(Dialect::MySql, sql, Vec::<Value>::new())
    }

    fn number(&self) -> Result<Expr> {
        frag(
            Dialect::MySql,
            "(CASE WHEN JSON_TYPE(el.v) IN ('INTEGER', 'UNSIGNED INTEGER', 'DOUBLE', 'DECIMAL') \
             THEN CAST(JSON_UNQUOTE(el.v) AS DECIMAL(65,30)) END)",
            Vec::<Value>::new(),
        )
    }

    fn number_bound(&self, value: &Number) -> Result<Expr> {
        frag(
            Dialect::MySql,
            "CAST(? AS DECIMAL(65,30))",
            [value.to_string()],
        )
    }

    fn text(&self) -> Result<Expr> {
        frag(
            Dialect::MySql,
            "(CASE WHEN JSON_TYPE(el.v) = 'STRING' THEN CAST(JSON_UNQUOTE(el.v) AS BINARY) END)",
            Vec::<Value>::new(),
        )
    }

    fn text_bound(&self, value: &str) -> Result<Expr> {
        frag(Dialect::MySql, "CAST(? AS BINARY)", [value])
    }

    fn contains(&self, haystack: Expr, needle: &str) -> Result<Expr> {
        frag_with(
            Dialect::MySql,
            "(INSTR(CAST(? AS BINARY), ?) > 0)",
            [haystack, self.text_bound(needle)?],
        )
    }

    fn text_order(&self, text: Expr) -> Result<Expr> {
        frag_with(Dialect::MySql, "CAST(? AS BINARY)", [text])
    }

    fn remove_key(&self, doc: Expr, field: &Identifier) -> Result<Expr> {
        frag_with(Dialect::MySql, "JSON_REMOVE(?, ?)", [doc, json_path(field)])
    }

    fn has_key(&self, doc: Expr, field: &Identifier) -> Result<Expr> {
        frag_with(
            Dialect::MySql,
            "(JSON_CONTAINS_PATH(?, 'one', ?) = 1)",
            [doc, json_path(field)],
        )
    }

    fn sort_keys(&self, doc: Expr, field: &Identifier) -> Result<SortKeys> {
        let value = frag_with(
            Dialect::MySql,
            "JSON_EXTRACT(?, ?)",
            [doc, json_path(field)],
        )?;
        Ok(SortKeys {
            rank: frag_with(
                Dialect::MySql,
                "(CASE JSON_TYPE(?) WHEN 'BOOLEAN' THEN 1 WHEN 'INTEGER' THEN 2 WHEN 'UNSIGNED \
                 INTEGER' THEN 2 WHEN 'DOUBLE' THEN 2 WHEN 'DECIMAL' THEN 2 WHEN 'STRING' THEN 3 \
                 WHEN 'ARRAY' THEN 4 WHEN 'OBJECT' THEN 5 END)",
                [value.clone()],
            )?,
            number: frag_with(
                Dialect::MySql,
                "(CASE WHEN JSON_TYPE(?) IN ('INTEGER', 'UNSIGNED INTEGER', 'DOUBLE', 'DECIMAL') \
                 THEN CAST(JSON_UNQUOTE(?) AS DECIMAL(65,30)) WHEN JSON_TYPE(?) = 'BOOLEAN' THEN \
                 CASE WHEN CAST(JSON_UNQUOTE(?) AS BINARY) = CAST('true' AS BINARY) THEN 1 ELSE \
                 0 END END)",
                [value.clone(), value.clone(), value.clone(), value.clone()],
            )?,
            text: frag_with(
                Dialect::MySql,
                "(CASE WHEN JSON_TYPE(?) = 'STRING' THEN CAST(JSON_UNQUOTE(?) AS BINARY) END)",
                [value.clone(), value],
            )?,
        })
    }

    fn as_text(&self, value: Expr) -> Result<Expr> {
        frag_with(Dialect::MySql, "CONVERT(? USING utf8mb4)", [value])
    }

    fn sum(&self, number: Expr) -> Result<Expr> {
        frag_with(Dialect::MySql, "CONVERT(SUM(?) USING utf8mb4)", [number])
    }
}

/// SQLite: elements from `json_each`, as `el.type` / `el.value`.
#[derive(Debug)]
struct Sqlite;

impl JsonDialect for Sqlite {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    fn elements(&self, doc: Expr, field: &Identifier, predicate: Expr) -> Result<Expr> {
        // `json_each` would walk an object's members, so anything but an array is wrapped
        // in one (a missing field becomes `[null]`), as on the other backends.
        frag_with(
            Dialect::Sqlite,
            "EXISTS (SELECT 1 FROM json_each(CASE WHEN json_type(?, ?) = 'array' THEN ? -> ? \
             ELSE json_array(? -> ?) END) AS el WHERE ?)",
            [
                doc.clone(),
                json_path(field),
                doc.clone(),
                json_path(field),
                doc,
                json_path(field),
                predicate,
            ],
        )
    }

    fn null(&self, is: bool) -> Result<Expr> {
        let sql = if is {
            "(el.type = 'null')"
        } else {
            "(el.type <> 'null')"
        };
        frag(Dialect::Sqlite, sql, Vec::<Value>::new())
    }

    fn boolean(&self, value: bool) -> Result<Expr> {
        let sql = if value {
            "(el.type = 'true')"
        } else {
            "(el.type = 'false')"
        };
        frag(Dialect::Sqlite, sql, Vec::<Value>::new())
    }

    fn number(&self) -> Result<Expr> {
        frag(
            Dialect::Sqlite,
            "(CASE WHEN el.type IN ('integer', 'real') THEN el.value END)",
            Vec::<Value>::new(),
        )
    }

    fn number_bound(&self, value: &Number) -> Result<Expr> {
        let bound = match (value.as_i64(), value.as_f64()) {
            (Some(int), _) => Value::BigInt(Some(int)),
            (None, Some(float)) => Value::Double(Some(float)),
            (None, None) => Value::String(Some(value.to_string())),
        };
        Ok(Expr::Value(bound))
    }

    fn text(&self) -> Result<Expr> {
        frag(
            Dialect::Sqlite,
            "(CASE WHEN el.type = 'text' THEN el.value END)",
            Vec::<Value>::new(),
        )
    }

    fn text_bound(&self, value: &str) -> Result<Expr> {
        Ok(Expr::val(value))
    }

    fn contains(&self, haystack: Expr, needle: &str) -> Result<Expr> {
        frag_with(
            Dialect::Sqlite,
            "(instr(?, ?) > 0)",
            [haystack, self.text_bound(needle)?],
        )
    }

    fn text_order(&self, text: Expr) -> Result<Expr> {
        Ok(text)
    }

    fn remove_key(&self, doc: Expr, field: &Identifier) -> Result<Expr> {
        frag_with(
            Dialect::Sqlite,
            "json_remove(?, ?)",
            [doc, json_path(field)],
        )
    }

    fn has_key(&self, doc: Expr, field: &Identifier) -> Result<Expr> {
        frag_with(
            Dialect::Sqlite,
            "(json_type(?, ?) IS NOT NULL)",
            [doc, json_path(field)],
        )
    }

    fn sort_keys(&self, doc: Expr, field: &Identifier) -> Result<SortKeys> {
        let (d, p) = (doc, json_path(field));
        Ok(SortKeys {
            rank: frag_with(
                Dialect::Sqlite,
                "(CASE json_type(?, ?) WHEN 'true' THEN 1 WHEN 'false' THEN 1 WHEN 'integer' \
                 THEN 2 WHEN 'real' THEN 2 WHEN 'text' THEN 3 WHEN 'array' THEN 4 WHEN 'object' \
                 THEN 5 END)",
                [d.clone(), p.clone()],
            )?,
            number: frag_with(
                Dialect::Sqlite,
                "(CASE json_type(?, ?) WHEN 'integer' THEN json_extract(?, ?) WHEN 'real' THEN \
                 json_extract(?, ?) WHEN 'true' THEN 1 WHEN 'false' THEN 0 END)",
                [
                    d.clone(),
                    p.clone(),
                    d.clone(),
                    p.clone(),
                    d.clone(),
                    p.clone(),
                ],
            )?,
            text: frag_with(
                Dialect::Sqlite,
                "(CASE WHEN json_type(?, ?) = 'text' THEN json_extract(?, ?) END)",
                [d.clone(), p.clone(), d, p],
            )?,
        })
    }

    fn as_text(&self, value: Expr) -> Result<Expr> {
        frag_with(Dialect::Sqlite, "CAST(? AS TEXT)", [value])
    }

    fn sum(&self, number: Expr) -> Result<Expr> {
        frag_with(Dialect::Sqlite, "CAST(TOTAL(?) AS TEXT)", [number])
    }
}

#[cfg(test)]
mod tests {
    use sea_query::{MysqlQueryBuilder, PostgresQueryBuilder, Query, SqliteQueryBuilder};

    use super::*;

    fn name(s: &str) -> Identifier {
        Identifier::new(s).expect("valid")
    }

    fn render(backend: Backend, expr: Expr) -> (String, Vec<sea_query::Value>) {
        let query = Query::select().expr(expr).to_owned();
        let (sql, values) = match backend.dialect() {
            Dialect::Postgres => query.build(PostgresQueryBuilder),
            Dialect::MySql => query.build(MysqlQueryBuilder),
            Dialect::Sqlite => query.build(SqliteQueryBuilder),
        };
        (sql, values.0)
    }

    fn every_test() -> Test {
        Test::All(vec![
            Test::Is(Scalar::Null),
            Test::Is(Scalar::Bool(true)),
            Test::Is(Scalar::Number(Number::from(3))),
            Test::Is(Scalar::String("evil'; DROP".into())),
            Test::In(vec![
                Scalar::Null,
                Scalar::Bool(false),
                Scalar::Number(Number::from(1)),
                Scalar::String("a".into()),
            ]),
            Test::In(vec![]),
            Test::Number(Cmp::Lt, Number::from_f64(1.5).expect("finite")),
            Test::Number(Cmp::Gte, Number::from(u64::MAX)),
            Test::Text(Cmp::Gt, "2024".into()),
            Test::Text(Cmp::Lte, "2025".into()),
            Test::Contains("needle".into()),
            Test::Present,
            Test::Not(Box::new(Test::Const(true))),
            Test::All(vec![]),
        ])
    }

    #[test]
    fn values_and_paths_are_bound_never_spliced() {
        for backend in Backend::ALL {
            let json = for_backend(backend);
            let doc = Expr::col("fields");
            let field = name("secret_field");
            let mut exprs = vec![
                json.any_element(doc.clone(), &field, &every_test())
                    .expect("renders"),
                json.remove_keys(doc.clone(), &[field.clone(), name("other")])
                    .expect("renders"),
                json.has_any_key(doc.clone(), std::slice::from_ref(&field))
                    .expect("renders"),
                json.has_any_key(doc.clone(), &[]).expect("renders"),
                json.contains(Expr::col("title"), "needle")
                    .expect("renders"),
                json.text_order(Expr::col("title")).expect("renders"),
                json.as_text(Expr::col("title")).expect("renders"),
                json.sum(Expr::col("title")).expect("renders"),
            ];
            let keys = json.sort_keys(doc, &field).expect("renders");
            exprs.extend([keys.rank, keys.number, keys.text]);
            for expr in exprs {
                let (sql, values) = render(backend, expr);
                for leaked in ["secret_field", "DROP", "needle", "2024", "1.5"] {
                    assert!(!sql.contains(leaked), "{backend:?}: {sql}");
                }
                let expected = match backend.dialect() {
                    Dialect::Postgres => sql.matches('$').count(),
                    _ => sql.matches('?').count(),
                };
                assert_eq!(values.len(), expected, "{backend:?}: {sql}");
            }
        }
    }

    #[test]
    fn element_sources_per_dialect() {
        let field = name("tags");
        let test = Test::Present;
        let render_of = |backend| {
            render(
                backend,
                for_backend(backend)
                    .any_element(Expr::col("fields"), &field, &test)
                    .expect("renders"),
            )
        };
        let (pg, pg_values) = render_of(Backend::Postgres);
        assert!(pg.contains("jsonb_array_elements(CASE WHEN jsonb_typeof(\"fields\" -> $1)"));
        assert_eq!(pg_values[0], Value::from("tags"));
        let (my, my_values) = render_of(Backend::MariaDb);
        assert!(my.contains("JSON_TABLE(IF(JSON_TYPE(JSON_EXTRACT(`fields`, ?))"));
        assert!(my.contains("LIMIT 1) IS NOT NULL"));
        assert_eq!(my_values[0], Value::from("$.\"tags\""));
        let (lite, _) = render_of(Backend::Sqlite);
        assert!(lite.contains("json_each(CASE WHEN json_type(\"fields\", ?) = 'array'"));
        assert_eq!(path(&field), "$.\"tags\"");
    }

    #[test]
    fn scalars_from_json_refuse_containers() {
        use serde_json::json;
        assert_eq!(Scalar::from_json(&json!(null)), Some(Scalar::Null));
        assert_eq!(Scalar::from_json(&json!(true)), Some(Scalar::Bool(true)));
        assert_eq!(
            Scalar::from_json(&json!(2)),
            Some(Scalar::Number(Number::from(2)))
        );
        assert_eq!(
            Scalar::from_json(&json!("x")),
            Some(Scalar::String("x".into()))
        );
        assert_eq!(Scalar::from_json(&json!([1])), None);
        assert_eq!(Scalar::from_json(&json!({ "a": 1 })), None);
        // SQLite binds numbers natively: exact integers, doubles otherwise.
        let sqlite = for_backend(Backend::Sqlite);
        let bound = |n: Number| render(Backend::Sqlite, sqlite.number_bound(&n).expect("b")).1;
        assert_eq!(bound(Number::from(7)), [Value::BigInt(Some(7))]);
        assert_eq!(
            bound(Number::from(u64::MAX)),
            [Value::Double(Some(u64::MAX as f64))]
        );
    }
}
