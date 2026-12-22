//! Statement helpers that differ between dialects: static SQL fragments with bound values,
//! upserts and insert-ignore.

use std::borrow::Cow;

use corlith_core::{Error, Result};
use sea_query::{Expr, IntoIden, OnConflict, Value};

use crate::backend::Dialect;

/// A custom SQL fragment for `dialect`, made only of static text and bound values.
///
/// Write one `?` per value, in order, on every dialect. Postgres numbers its placeholders
/// (`$1`, `$2`, …) and MySQL/SQLite use positional `?`, so the fragment is rewritten here
/// for the dialect it will run on; sea-query then renumbers the values into the
/// statement's global sequence. A value needed twice is passed twice.
///
/// Refused, so that only the intended text reaches the server: a `?` count that does not
/// match `values`, a `?` inside a quoted string or identifier, `??` or `?` directly followed
/// by a word character, unterminated quotes, comments (`--`, `/*`) and `;`.
///
/// Built on [`frag_with`], the only constructor of custom expressions in the crate (see
/// `tests/trust_boundary.rs`); everything else is built from sea-query's typed API.
/// A statement that reads the database's clock: the statement's time, not the transaction's
/// start (`CURRENT_TIMESTAMP`), so a time read after a wait inside a transaction is not earlier
/// than it (thirty-sixth review AC5), at the precision [`crate::Timestamp`] stores. One for the
/// whole workspace: the media module's leases and the revisions' recorded time.
pub fn database_clock(dialect: Dialect) -> Result<sea_query::SelectStatement> {
    let now = match dialect {
        Dialect::Postgres => frag(dialect, "statement_timestamp()", Vec::<Value>::new())?,
        Dialect::MySql => frag(dialect, "UTC_TIMESTAMP(6)", Vec::<Value>::new())?,
        // The fixed-width text form of `Timestamp` (microseconds; SQLite gives milliseconds).
        Dialect::Sqlite => frag(
            dialect,
            "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            Vec::<Value>::new(),
        )?,
    };
    Ok(sea_query::Query::select().expr(now).to_owned())
}

pub fn frag<V, I>(dialect: Dialect, sql: &'static str, values: I) -> Result<Expr>
where
    V: Into<Value>,
    I: IntoIterator<Item = V>,
{
    frag_with(
        dialect,
        sql,
        values.into_iter().map(|value| Expr::Value(value.into())),
    )
}

/// [`frag`] whose placeholders take expressions instead of values: each `?` is replaced by
/// one expression, in order. An expression is a bound value (`Expr::val`), a column, a
/// typed sea-query expression or another fragment, so composing fragments never puts
/// outside text into the SQL. The same checks as [`frag`] apply.
///
/// An expression needed twice is passed twice (it is rendered, and its values bound, at
/// each use).
#[allow(clippy::disallowed_methods)]
pub fn frag_with<I>(dialect: Dialect, sql: &'static str, args: I) -> Result<Expr>
where
    I: IntoIterator<Item = Expr>,
{
    let args: Vec<Expr> = args.into_iter().collect();
    let (text, placeholders) = rewrite(dialect, sql)?;
    if placeholders != args.len() {
        return Err(invalid(
            sql,
            &format!("has {placeholders} placeholders for {} values", args.len()),
        ));
    }
    Ok(Expr::cust_with_exprs(text, args))
}

/// The most values one `IN (…)` list binds (thirty-third review Z4): well below SQLite's
/// default limit of 32 766 bound parameters (PostgreSQL, MySQL and MariaDB allow 65 535),
/// leaving room for a statement's other parameters.
pub const IN_LIST_MAX: usize = 1000;

/// `values` in slices of at most [`IN_LIST_MAX`]: every `IN (…)` list built from a list of
/// any length (ids a value names, a page of candidates) is bound one slice at a time, so no
/// statement exceeds a backend's limit on bound parameters.
pub fn in_chunks<T>(values: &[T]) -> std::slice::Chunks<'_, T> {
    values.chunks(IN_LIST_MAX)
}

fn invalid(sql: &str, why: &str) -> Error {
    Error::internal(format!("SQL fragment `{sql}` {why}"))
}

/// Check `sql` and rewrite its placeholders for `dialect`. Returns the text and the
/// number of placeholders.
fn rewrite(dialect: Dialect, sql: &'static str) -> Result<(Cow<'static, str>, usize)> {
    let mut out = String::with_capacity(sql.len() + 8);
    let mut placeholders = 0;
    let mut closing: Option<char> = None;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(end) = closing {
            if c == '?' {
                return Err(invalid(sql, "has `?` inside quotes"));
            }
            if c == end {
                closing = None;
            }
            out.push(c);
            continue;
        }
        match c {
            '\'' | '"' | '`' => closing = Some(c),
            '[' => closing = Some(']'),
            ';' => return Err(invalid(sql, "contains `;`")),
            '-' if chars.peek() == Some(&'-') => return Err(invalid(sql, "contains a comment")),
            '/' if chars.peek() == Some(&'*') => return Err(invalid(sql, "contains a comment")),
            '?' => {
                if chars
                    .peek()
                    .is_some_and(|next| *next == '?' || next.is_alphanumeric() || *next == '_')
                {
                    return Err(invalid(sql, "has an ambiguous `?`"));
                }
                placeholders += 1;
                if dialect == Dialect::Postgres {
                    out.push('$');
                    out.push_str(&placeholders.to_string());
                } else {
                    out.push('?');
                }
                continue;
            }
            // sea-query reads `$` as a placeholder on Postgres; `$$` is a literal `$`.
            '$' if dialect == Dialect::Postgres => out.push('$'),
            _ => {}
        }
        out.push(c);
    }
    if closing.is_some() {
        return Err(invalid(sql, "has an unterminated quote"));
    }
    let text = if out == sql {
        Cow::Borrowed(sql)
    } else {
        Cow::Owned(out)
    };
    Ok((text, placeholders))
}

/// `ON CONFLICT (key) DO UPDATE SET col = excluded.col …` on Postgres and SQLite,
/// `ON DUPLICATE KEY UPDATE col = VALUES(col) …` on MySQL and MariaDB.
///
/// On MySQL the conflict target is whichever unique key the row collides with, so `key`
/// must be the table's only unique key besides those `update` cannot violate.
pub fn upsert(key: &[&'static str], update: &[&'static str]) -> OnConflict {
    OnConflict::columns(key.iter().map(|c| c.into_iden()))
        .update_columns(update.iter().map(|c| c.into_iden()))
        .to_owned()
}

/// `ON CONFLICT (key) DO NOTHING` on Postgres and SQLite; on MySQL and MariaDB, which have no
/// such clause, `ON DUPLICATE KEY UPDATE key = key` (a no-op update rather than
/// `INSERT IGNORE`, which would also swallow unrelated errors).
///
/// The affected-row count differs: 0 for an ignored row on Postgres and SQLite, 1 on MySQL
/// and MariaDB (sqlx connects with `CLIENT_FOUND_ROWS`). Do not branch on it; read the row
/// back when it matters.
pub fn insert_ignore(key: &[&'static str]) -> OnConflict {
    OnConflict::columns(key.iter().map(|c| c.into_iden()))
        .do_nothing_on(key.iter().map(|c| c.into_iden()))
        .to_owned()
}

#[cfg(test)]
mod tests {
    use sea_query::{MysqlQueryBuilder, PostgresQueryBuilder, Query, SqliteQueryBuilder};

    use super::*;

    fn render(dialect: Dialect, expr: Expr) -> (String, sea_query::Values) {
        let query = Query::select().expr(expr).to_owned();
        match dialect {
            Dialect::Postgres => query.build(PostgresQueryBuilder),
            Dialect::MySql => query.build(MysqlQueryBuilder),
            Dialect::Sqlite => query.build(SqliteQueryBuilder),
        }
    }

    #[test]
    fn placeholders_are_rewritten_per_dialect_and_renumbered() {
        let expected = [
            (Dialect::Postgres, "SELECT $1, $2 * $3"),
            (Dialect::MySql, "SELECT ?, ? * ?"),
            (Dialect::Sqlite, "SELECT ?, ? * ?"),
        ];
        for (dialect, sql) in expected {
            let query = Query::select()
                .expr(Expr::val(1))
                .expr(frag(dialect, "? * ?", [2, 3]).expect("valid"))
                .to_owned();
            let (text, values) = match dialect {
                Dialect::Postgres => query.build(PostgresQueryBuilder),
                Dialect::MySql => query.build(MysqlQueryBuilder),
                Dialect::Sqlite => query.build(SqliteQueryBuilder),
            };
            assert_eq!(text, sql, "{dialect:?}");
            assert_eq!(
                values.0,
                vec![Value::from(1), Value::from(2), Value::from(3)]
            );
        }
    }

    #[test]
    fn quoted_text_and_dollars_survive() {
        let (pg, values) = render(
            Dialect::Postgres,
            frag(
                Dialect::Postgres,
                "jsonb_path_exists(x, '$[*]') AND y = ?",
                ["a"],
            )
            .expect("valid"),
        );
        assert_eq!(pg, "SELECT jsonb_path_exists(x, '$[*]') AND y = $1");
        assert_eq!(values.0, vec![Value::from("a")]);
        let (my, _) = render(
            Dialect::MySql,
            frag(Dialect::MySql, "JSON_LENGTH(x, '$[*]') > ?", [0]).expect("valid"),
        );
        assert_eq!(my, "SELECT JSON_LENGTH(x, '$[*]') > ?");
        let (pg_dollar, _) = render(
            Dialect::Postgres,
            frag(Dialect::Postgres, "x $ y", Vec::<Value>::new()).expect("valid"),
        );
        assert_eq!(pg_dollar, "SELECT x $ y");
        let (brackets, _) = render(
            Dialect::Sqlite,
            frag(Dialect::Sqlite, "\"a\" = [b] AND `c` = ?", [1]).expect("valid"),
        );
        assert_eq!(brackets, "SELECT \"a\" = [b] AND `c` = ?");
    }

    #[test]
    fn refuses_fragments_that_could_smuggle_text() {
        let bad: [(&'static str, usize); 10] = [
            ("x = ?", 0),
            ("x = ?", 2),
            ("x = '?'", 1),
            ("x = ??", 1),
            ("x = ?1", 1),
            ("x = ?_a", 1),
            ("x = 1; DROP TABLE t", 0),
            ("x = 1 -- comment", 0),
            ("x = 1 /* comment */", 0),
            ("x = 'open", 0),
        ];
        for (sql, count) in bad {
            for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite] {
                let result = frag(dialect, sql, vec![Value::from(1); count]);
                assert!(
                    matches!(&result, Err(Error::Internal(m)) if m.contains(sql)),
                    "{dialect:?} {sql}"
                );
            }
        }
        // A minus that is not a comment is fine.
        assert!(frag(Dialect::MySql, "x - ?", [1]).is_ok());
    }

    #[test]
    fn upsert_and_insert_ignore_render_per_dialect() {
        let insert = |on: OnConflict| {
            Query::insert()
                .into_table("kv")
                .columns(["k", "v"])
                .values_panic(["a".into(), "b".into()])
                .on_conflict(on)
                .to_owned()
        };
        let up = insert(upsert(&["k"], &["v"]));
        assert_eq!(
            up.to_string(PostgresQueryBuilder),
            r#"INSERT INTO "kv" ("k", "v") VALUES ('a', 'b') ON CONFLICT ("k") DO UPDATE SET "v" = "excluded"."v""#
        );
        assert_eq!(
            up.to_string(SqliteQueryBuilder),
            r#"INSERT INTO "kv" ("k", "v") VALUES ('a', 'b') ON CONFLICT ("k") DO UPDATE SET "v" = "excluded"."v""#
        );
        assert_eq!(
            up.to_string(MysqlQueryBuilder),
            "INSERT INTO `kv` (`k`, `v`) VALUES ('a', 'b') ON DUPLICATE KEY UPDATE `v` = VALUES(`v`)"
        );
        let ignore = insert(insert_ignore(&["k"]));
        assert_eq!(
            ignore.to_string(PostgresQueryBuilder),
            r#"INSERT INTO "kv" ("k", "v") VALUES ('a', 'b') ON CONFLICT ("k") DO NOTHING"#
        );
        assert_eq!(
            ignore.to_string(SqliteQueryBuilder),
            r#"INSERT INTO "kv" ("k", "v") VALUES ('a', 'b') ON CONFLICT ("k") DO NOTHING"#
        );
        assert_eq!(
            ignore.to_string(MysqlQueryBuilder),
            "INSERT INTO `kv` (`k`, `v`) VALUES ('a', 'b') ON DUPLICATE KEY UPDATE `k` = `k`"
        );
    }
}
