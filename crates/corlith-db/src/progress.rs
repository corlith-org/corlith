//! Whether the last statement on a connection ran to its end.
//!
//! A future dropped at an await (a visitor who went away, a time limit, an instance stopping)
//! leaves its statement anywhere: not sent, running on the server, or with half of its answer
//! read. Two rules follow, and both read the same mark, [`Progress`]. It is set *before* a
//! statement is first polled and taken back only once the statement has ended, so nothing has to
//! run when a future is dropped, and there is no moment at which a cut goes unnoticed.
//!
//! * A transaction in which a statement was cut off is given up, on every backend: nothing knows
//!   whether that statement took effect, so nothing more runs in it and it is never committed.
//! * On MySQL and MariaDB the connection is closed, not given back ([`MySqlConn`]). sqlx's driver
//!   (0.9.1) loses its place in what the server sends: it does not note that an answer is due
//!   while it prepares a statement, and it forgets a packet's header when it is dropped before
//!   the rest of the packet has come (any large row). From then on it takes content for protocol,
//!   and no question put to such a connection has an answer to be trusted. The drivers of
//!   PostgreSQL and SQLite keep their place, and finish or roll back what was under way.

use std::pin::Pin;

use corlith_core::{Error, Result};
use sqlx::Executor;
use sqlx::mysql::{MySql, MySqlConnection, MySqlPool};
use sqlx::pool::PoolConnection;

use crate::DbResultExt;
use crate::db::MYSQL_RETURN_LIMIT;

/// What became of the last statement on a connection.
#[derive(Debug, Default)]
pub(crate) enum Progress {
    /// It ran to its end, successfully or not (or there was none).
    #[default]
    Ended,
    /// It is running, or was cut off: a connection nobody is using that says this was cut off.
    Running,
    /// The connection failed under it, with this error.
    Broken(String),
}

impl Progress {
    /// Why nothing more may run, once a statement did not run to its end.
    fn unfinished(&self) -> Option<&str> {
        match self {
            Self::Ended => None,
            Self::Running => Some("a statement was cut off"),
            Self::Broken(error) => Some(error),
        }
    }

    /// Fails once a statement did not run to its end.
    pub(crate) fn check(&self) -> Result<()> {
        match self.unfinished() {
            None => Ok(()),
            Some(why) => Err(Error::storage(format!(
                "the transaction is given up and nothing of it is kept: {why}"
            ))),
        }
    }

    /// A statement begins; refused after one that did not run to its end. Its future is awaited
    /// next, with nothing in between, and what it comes to handed to [`ended`](Self::ended). (Two
    /// steps, not a wrapper around the future: every statement of the program would carry the
    /// wrapper in its type, which the compiler's depth limit does not allow.)
    pub(crate) fn begins(&mut self) -> Result<()> {
        self.check()?;
        *self = Self::Running;
        Ok(())
    }

    /// The statement ran to its end, and this is what it came to.
    pub(crate) fn ended<T>(&mut self, outcome: sqlx::Result<T>) -> Result<T> {
        *self = match &outcome {
            Err(error) if is_broken(error) => Self::Broken(error.to_string()),
            _ => Self::Ended,
        };
        outcome.storage()
    }
}

/// Whether `error` says that the connection failed, not that the statement did.
fn is_broken(error: &sqlx::Error) -> bool {
    use sqlx::Error::{Io, Protocol, Tls, WorkerCrashed};
    matches!(error, Io(_) | Tls(_) | Protocol(_) | WorkerCrashed)
}

/// A MySQL/MariaDB connection taken from the pool, for one statement or one transaction. Dropped,
/// it goes back to the pool, after a `ROLLBACK` if its transaction is still open; but a
/// connection whose last statement did not run to its end is closed at once and its place in the
/// pool is free. (A statement that is running on the server then ends there on its own.)
///
/// This and not sqlx's `Transaction`, which keeps its connection to itself: nobody else can say
/// that it is to be closed.
#[derive(Debug)]
pub(crate) struct MySqlConn {
    /// `None` only while it is being dropped.
    conn: Option<PoolConnection<MySql>>,
    progress: Progress,
    /// Whether the server may have a transaction open on it.
    open: bool,
}

impl MySqlConn {
    pub(crate) async fn acquire(pool: &MySqlPool) -> Result<Self> {
        // Boxed, as sqlx does for a statement on a pool: the wait for a connection is a deep type,
        // and part of that of everything that runs a statement.
        let conn: Pin<Box<dyn Future<Output = _> + Send>> = Box::pin(pool.acquire());
        Ok(Self {
            conn: Some(conn.await.storage()?),
            progress: Progress::Ended,
            open: false,
        })
    }

    /// Take a connection and begin a transaction on it.
    pub(crate) async fn begin(pool: &MySqlPool) -> Result<Self> {
        let mut held = Self::acquire(pool).await?;
        held.open = true;
        held.run("BEGIN").await?;
        Ok(held)
    }

    pub(crate) async fn commit(mut self) -> Result<()> {
        self.run("COMMIT").await?;
        self.open = false;
        Ok(())
    }

    pub(crate) async fn rollback(mut self) -> Result<()> {
        self.run("ROLLBACK").await?;
        self.open = false;
        Ok(())
    }

    /// The connection, and the mark every statement on it goes through.
    pub(crate) fn parts(&mut self) -> Result<(&mut MySqlConnection, &mut Progress)> {
        match &mut self.conn {
            Some(conn) => Ok((conn, &mut self.progress)),
            None => Err(Error::internal("a connection that was given back")),
        }
    }

    pub(crate) fn progress(&self) -> &Progress {
        &self.progress
    }

    async fn run(&mut self, sql: &'static str) -> Result<()> {
        let (conn, progress) = self.parts()?;
        progress.begins()?;
        let outcome = conn.execute(sql).await.map(drop);
        progress.ended(outcome)
    }
}

impl Drop for MySqlConn {
    fn drop(&mut self) {
        let Some(mut conn) = self.conn.take() else {
            return;
        };
        if let Some(why) = self.progress.unfinished() {
            tracing::info!(
                why,
                "closing a database connection instead of giving it back"
            );
            conn.close_on_drop();
        } else if self.open
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let mut held = Self {
                conn: Some(conn),
                // Until the task runs: one that a runtime coming to its end never runs closes the
                // connection.
                progress: Progress::Running,
                open: false,
            };
            runtime.spawn(async move {
                held.progress = Progress::Ended;
                // Out of time, the `ROLLBACK` itself is cut off, and the connection closed.
                let ended = tokio::time::timeout(MYSQL_RETURN_LIMIT, held.run("ROLLBACK")).await;
                if let Ok(Err(error)) = ended {
                    tracing::warn!(%error, "rolling back a dropped transaction failed");
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_statement_that_ran_to_its_end_lets_another_run() {
        let mut progress = Progress::default();
        progress.begins().expect("the first");
        progress.ended(Ok(())).expect("ran");
        progress.begins().expect("after one that succeeded");
        let failed = progress.ended(Err::<(), _>(sqlx::Error::RowNotFound));
        failed.expect_err("failed");
        progress.begins().expect("after one that failed");

        // Cut off: `ended` is never reached.
        let refused = progress.begins().expect_err("refused").to_string();
        assert!(refused.contains("cut off"), "{refused}");
        progress.check().expect_err("still refused");

        let mut broken = Progress::default();
        broken.begins().expect("the first");
        let failed = broken.ended(Err::<(), _>(sqlx::Error::Protocol("odd".into())));
        failed.expect_err("failed");
        let refused = broken.begins().expect_err("refused").to_string();
        assert!(refused.contains("odd"), "{refused}");
    }
}
