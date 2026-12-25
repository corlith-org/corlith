use std::collections::HashMap;
use std::sync::{LazyLock, PoisonError, RwLock};

use corlith_core::Error;
use sqlx::error::{DatabaseError, ErrorKind};
use sqlx::mysql::MySqlDatabaseError;
use sqlx::sqlite::SqliteError;

/// Convert a database failure into a framework error.
///
/// The classification uses the driver's [`DatabaseError::kind`], so it is the same on every
/// backend:
///
/// * a unique or foreign-key violation becomes [`Error::Conflict`], naming only the
///   constraint, never the offending values;
/// * a missing row becomes [`Error::NotFound`];
/// * a deadlock or a serialization failure (SQLSTATE `40001` or `40P01`; MySQL's 1213) is an
///   [`Error::Storage`] that [`is_transient`] recognises: running the whole transaction again
///   may succeed ([`crate::Db::retry_transient`]);
/// * `SQLITE_BUSY` is an [`Error::Storage`] that this crate recognises, to wait on where nothing
///   was begun yet ([`crate::SQLITE_WRITE_WAIT`]);
/// * everything else (including lock-wait timeouts) is an opaque [`Error::Storage`].
///
/// The constraint name is the one the schema declared, on every backend: Postgres reports
/// it; MySQL and MariaDB name the key in the message; SQLite names only the columns, which
/// are resolved through the names the schema DSL registered (see [`register_unique`]).
pub fn map_error(error: sqlx::Error) -> Error {
    match &error {
        sqlx::Error::RowNotFound => Error::not_found("record"),
        sqlx::Error::Database(db) => match kind(db.as_ref()) {
            ErrorKind::UniqueViolation => {
                Error::conflict(format!("{}{UNIQUE_SUFFIX}", constraint_name(db.as_ref())))
            }
            ErrorKind::ForeignKeyViolation => Error::conflict(format!(
                "{} references a missing or in-use record",
                constraint_name(db.as_ref())
            )),
            _ if transient(db.as_ref()) => Error::storage(format!("{TRANSIENT}: {error}")),
            _ if locked(db.as_ref()) => Error::storage(format!("{BUSY}: {error}")),
            _ if timed_out(db.as_ref()) => Error::storage(format!("{TIMED_OUT}: {error}")),
            _ if refused_text(db.as_ref()) => Error::storage(format!("{REFUSED_TEXT}: {error}")),
            _ => Error::storage(error),
        },
        _ => Error::storage(error),
    }
}

/// How [`map_error`] words a unique violation, after the constraint name.
const UNIQUE_SUFFIX: &str = " already exists";

/// How [`map_error`] begins a deadlock or serialization failure (thirty-third review Z5).
const TRANSIENT: &str = "the transaction lost a lock conflict";

/// A deadlock or a serialization failure: SQLSTATE `40001` (PostgreSQL's serialization
/// failure, and MySQL's and MariaDB's deadlock, 1213) or `40P01` (PostgreSQL's deadlock).
fn transient(db: &dyn DatabaseError) -> bool {
    if let Some(mysql) = db.try_downcast_ref::<MySqlDatabaseError>() {
        return mysql.number() == 1213 || mysql.code() == Some("40001");
    }
    matches!(db.code().as_deref(), Some("40001" | "40P01"))
}

/// Whether `error` is a deadlock or serialization failure [`map_error`] produced: the whole
/// transaction may be run again.
pub fn is_transient(error: &Error) -> bool {
    matches!(error, Error::Storage(message) if message.starts_with(TRANSIENT))
}

/// How [`map_error`] begins what SQLite refused because another connection was writing.
const BUSY: &str = "another write held the database";

/// `SQLITE_BUSY` or `SQLITE_LOCKED`, including their extended codes.
pub(crate) fn locked(db: &dyn DatabaseError) -> bool {
    db.try_downcast_ref::<SqliteError>().is_some()
        && db
            .code()
            .and_then(|code| code.parse::<i32>().ok())
            .is_some_and(|code| matches!(code & 0xff, 5 | 6))
}

/// Whether `error` is SQLite's "busy", as [`map_error`] says it.
pub(crate) fn is_locked(error: &Error) -> bool {
    matches!(error, Error::Storage(message) if message.starts_with(BUSY))
}

/// How [`map_error`] begins the end of a statement by the server's own limit of time.
const TIMED_OUT: &str = "the server ended the statement for its time";

/// A statement ended by `statement_timeout` (PostgreSQL, which has no other code for one that was
/// cancelled), `max_statement_time` (MariaDB) or `max_execution_time` (MySQL).
fn timed_out(db: &dyn DatabaseError) -> bool {
    if let Some(mysql) = db.try_downcast_ref::<MySqlDatabaseError>() {
        return matches!(mysql.number(), 1969 | 3024);
    }
    db.code().as_deref() == Some("57014")
}

/// Whether `error` is a statement the server ended for its time, as [`map_error`] says it.
pub(crate) fn is_timed_out(error: &Error) -> bool {
    matches!(error, Error::Storage(message) if message.starts_with(TIMED_OUT))
}

#[cfg(test)]
pub(crate) fn timed_out_for_tests() -> Error {
    Error::storage(format!("{TIMED_OUT}: the driver's own words"))
}

/// How [`map_error`] begins what the database answered about the text of a query.
const REFUSED_TEXT: &str = "the database refused the text of a query";

/// A database that answered that it cannot read a text it was given: PostgreSQL's syntax error
/// (`42601`, which `to_tsquery` raises), data exceptions (class `22`) and `54000` (a value too
/// long for the index), MySQL's and MariaDB's parse error (1064), and what SQLite's full-text
/// module says of a query. A connection that broke, a full disk or a missing table is none.
fn refused_text(db: &dyn DatabaseError) -> bool {
    if let Some(mysql) = db.try_downcast_ref::<MySqlDatabaseError>() {
        return mysql.number() == 1064;
    }
    if db.try_downcast_ref::<SqliteError>().is_some() {
        let message = db.message();
        return message.starts_with("fts5:") || message == "unterminated string";
    }
    db.code().is_some_and(|code| {
        code == "42601" || code == "54000" || (code.len() == 5 && code.starts_with("22"))
    })
}

/// Whether `error` is a database's refusal of a query's text, as [`map_error`] says it: the
/// database is there and answered, so the same query would be refused again.
pub fn is_refused_text(error: &Error) -> bool {
    matches!(error, Error::Storage(message) if message.starts_with(REFUSED_TEXT))
}

/// The constraint a unique violation names, when `error` is one that [`map_error`] produced
/// (the same name on every backend). Services use it to turn a duplicate into a field error.
pub fn unique_violation(error: &Error) -> Option<&str> {
    match error {
        Error::Conflict(message) => message
            .strip_suffix(UNIQUE_SUFFIX)
            .filter(|name| !name.is_empty() && !name.contains(' ')),
        _ => None,
    }
}

/// `.storage()` on any `sqlx` result.
pub trait DbResultExt<T> {
    fn storage(self) -> corlith_core::Result<T>;
}

impl<T> DbResultExt<T> for Result<T, sqlx::Error> {
    fn storage(self) -> corlith_core::Result<T> {
        self.map_err(map_error)
    }
}

/// The driver's classification, plus one case sqlx misses: SQLite implements `ON DELETE
/// RESTRICT` with an internal trigger, so that violation arrives as
/// `SQLITE_CONSTRAINT_TRIGGER` (1811) with the foreign-key message.
fn kind(db: &dyn DatabaseError) -> ErrorKind {
    match db.kind() {
        ErrorKind::Other
            if db.try_downcast_ref::<SqliteError>().is_some()
                && db.code().as_deref() == Some("1811")
                && db.message() == "FOREIGN KEY constraint failed" =>
        {
            ErrorKind::ForeignKeyViolation
        }
        kind => kind,
    }
}

/// Fallback when a backend does not say which constraint failed.
const UNNAMED: &str = "constraint";

fn constraint_name(db: &dyn DatabaseError) -> String {
    if let Some(name) = db.constraint() {
        return name.to_owned();
    }
    let message = db.message();
    let name = if db.try_downcast_ref::<MySqlDatabaseError>().is_some() {
        match kind(db) {
            ErrorKind::UniqueViolation => mysql_unique_key(message),
            _ => mysql_foreign_key(message),
        }
    } else if db.try_downcast_ref::<SqliteError>().is_some() {
        sqlite_unique(message)
    } else {
        None
    };
    name.unwrap_or_else(|| UNNAMED.to_owned())
}

/// `Duplicate entry '…' for key 'users.users_email_key'` (MySQL 8 prefixes the table;
/// MariaDB does not). The key is the last quoted item, so a value containing the same
/// words cannot spoof it. MySQL calls every primary key `PRIMARY`; it is reported as
/// `<table>_pkey`, the name Postgres and the schema DSL use.
fn mysql_unique_key(message: &str) -> Option<String> {
    let (_, key) = message.rsplit_once(" for key '")?;
    let key = key.strip_suffix('\'')?;
    Some(match key.split_once('.') {
        Some((table, "PRIMARY")) => format!("{table}_pkey"),
        Some((_, name)) => name.to_owned(),
        None if key == "PRIMARY" => "primary key".to_owned(),
        None => key.to_owned(),
    })
}

/// `… a foreign key constraint fails (`db`.`child`, CONSTRAINT `child_parent_fkey` FOREIGN
/// KEY …)`. Only the constraint is taken; the referenced values never appear in this part.
fn mysql_foreign_key(message: &str) -> Option<String> {
    let (_, rest) = message.rsplit_once("CONSTRAINT `")?;
    let (name, _) = rest.split_once('`')?;
    Some(name.to_owned())
}

/// `UNIQUE constraint failed: t.c1, t.c2`, resolved through the registry. SQLite does not
/// name foreign keys at all, so those keep the generic name.
fn sqlite_unique(message: &str) -> Option<String> {
    let columns = message.strip_prefix("UNIQUE constraint failed: ")?;
    let mut table = None;
    let mut names = Vec::new();
    for qualified in columns.split(", ") {
        let (t, column) = qualified.split_once('.')?;
        if table.is_some_and(|known| known != t) {
            return None;
        }
        table = Some(t);
        names.push(column.to_owned());
    }
    let table = table?;
    Some(lookup_unique(table, &names).unwrap_or_else(|| columns.to_owned()))
}

type Registry = HashMap<(String, Vec<String>), String>;

/// `(table, columns) → constraint name` for every primary key and unique constraint or
/// index the schema DSL declares. Filled by the migrator.
static UNIQUES: LazyLock<RwLock<Registry>> = LazyLock::new(Default::default);

/// Record the name of the unique constraint over `columns` (in declaration order).
pub fn register_unique(table: &str, columns: &[&str], name: &str) {
    let key = (
        table.to_owned(),
        columns.iter().map(|c| (*c).to_owned()).collect(),
    );
    UNIQUES
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, name.to_owned());
}

fn lookup_unique(table: &str, columns: &[String]) -> Option<String> {
    UNIQUES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&(table.to_owned(), columns.to_vec()))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sixteenth review G17: only the database's answer about a query's text reads as no match,
    /// never a connection that broke.
    #[test]
    fn a_lost_connection_is_no_refused_text() {
        for lost in [
            sqlx::Error::Io(std::io::ErrorKind::ConnectionReset.into()),
            sqlx::Error::PoolClosed,
            sqlx::Error::PoolTimedOut,
            sqlx::Error::WorkerCrashed,
        ] {
            assert!(!is_refused_text(&map_error(lost)));
        }
    }

    #[test]
    fn parses_mysql_key_names() {
        let cases = [
            (
                "Duplicate entry 'x' for key 'users.users_email_key'",
                "users_email_key",
            ),
            ("Duplicate entry '1' for key 'demo.PRIMARY'", "demo_pkey"),
            (
                "Duplicate entry 'x' for key 'users_email_key'",
                "users_email_key",
            ),
            ("Duplicate entry '1' for key 'PRIMARY'", "primary key"),
            (
                "Duplicate entry 'for key 'a.b'' for key 'demo.demo_label_key'",
                "demo_label_key",
            ),
        ];
        for (message, name) in cases {
            assert_eq!(
                mysql_unique_key(message).as_deref(),
                Some(name),
                "{message}"
            );
        }
        assert_eq!(mysql_unique_key("Duplicate entry"), None);
        assert_eq!(mysql_unique_key("Duplicate entry 'x' for key 'k"), None);
        assert_eq!(
            mysql_foreign_key(
                "Cannot add or update a child row: a foreign key constraint fails \
                 (`db`.`demo`, CONSTRAINT `demo_parent_fkey` FOREIGN KEY (`parent`) \
                 REFERENCES `demo` (`id`))"
            )
            .as_deref(),
            Some("demo_parent_fkey")
        );
        assert_eq!(mysql_foreign_key("no constraint here"), None);
        assert_eq!(mysql_foreign_key("CONSTRAINT `unterminated"), None);
    }

    #[test]
    fn resolves_sqlite_columns_through_the_registry() {
        register_unique("registry_t", &["a", "b"], "registry_t_a_b_key");
        assert_eq!(
            sqlite_unique("UNIQUE constraint failed: registry_t.a, registry_t.b").as_deref(),
            Some("registry_t_a_b_key")
        );
        // Unregistered columns fall back to the column list, never to values.
        assert_eq!(
            sqlite_unique("UNIQUE constraint failed: registry_t.b").as_deref(),
            Some("registry_t.b")
        );
        assert_eq!(sqlite_unique("UNIQUE constraint failed: t.a, u.b"), None);
        assert_eq!(sqlite_unique("UNIQUE constraint failed: nodot"), None);
        assert_eq!(sqlite_unique("FOREIGN KEY constraint failed"), None);
    }

    #[test]
    fn names_the_constraint_of_a_mapped_unique_violation() {
        let mapped = Error::conflict(format!("users_email_key{UNIQUE_SUFFIX}"));
        assert_eq!(unique_violation(&mapped), Some("users_email_key"));
        // Only the wording map_error uses, with a single name, counts.
        for other in [
            Error::conflict("role `x` is built in and cannot be deleted"),
            Error::conflict(format!("t.a, t.b{UNIQUE_SUFFIX}")),
            Error::conflict(UNIQUE_SUFFIX),
            Error::invalid("users_email_key", "already exists"),
        ] {
            assert_eq!(unique_violation(&other), None, "{other:?}");
        }
    }

    #[test]
    fn non_database_errors_are_storage_or_not_found() {
        assert!(matches!(
            map_error(sqlx::Error::RowNotFound),
            Error::NotFound(_)
        ));
        assert!(matches!(
            map_error(sqlx::Error::PoolTimedOut),
            Error::Storage(_)
        ));
    }
}
