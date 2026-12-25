//! [`Scope`]: one open transaction that services written against [`Db`] can run in.
//!
//! [`Scope::db`] is a `Db` handle whose statements all run in the scope's transaction, on
//! its one connection. A transaction begun on that handle ([`Db::begin`],
//! [`Db::begin_write`]) is a savepoint: committing it releases the savepoint, dropping or
//! rolling it back undoes only its own work. So a service that opens its own transaction
//! keeps its all-or-nothing behaviour, and several services' changes commit together when
//! the scope does — or not at all.
//!
//! Every statement run directly on a scoped handle (outside a savepoint of its own) is
//! wrapped in a savepoint of its own, on every backend: a failure undoes that statement
//! only (on Postgres a failed statement would otherwise abort the whole transaction).
//!
//! The savepoints also tell when the transaction itself is gone. A backend may roll the
//! whole transaction back on its own (a MySQL deadlock, a full or failing SQLite disk), and
//! later statements would then run in autocommit mode. When a savepoint cannot be
//! released or rolled back to, the scope is *poisoned*: every later statement on its
//! handles and [`Scope::commit`] fail, and the commit rolls back whatever is left.
//!
//! The same holds once a statement was cut off in it (its future dropped before it ended, as a
//! caller's time limit does): it may or may not have taken effect, so the scope is given up
//! whole: the connection itself refuses what follows ([`crate::progress`]). Giving up the wait for a
//! statement's turn cuts nothing off. And it holds for a statement that failed once the time of the
//! work was over ([`corlith_core::deadline`]).

use std::sync::PoisonError;
use std::sync::atomic::{AtomicU64, Ordering};

use corlith_core::boxed::Boxed;
use corlith_core::{Error, Opaque, Result};

use crate::backend::Backend;
use crate::db::{After, BaseTx, CUT_OFF, cut_off_by_time};
use crate::exec::Conn;
use crate::{Db, Tx};

/// An open transaction that [`Db`]-based services can share; see the module docs.
///
/// Dropping it without [`Scope::commit`] rolls the transaction back (once no statement is
/// running on it).
#[derive(Debug)]
pub struct Scope {
    shared: Opaque<Shared>,
    db: Db,
}

#[derive(Debug)]
pub(crate) struct Shared {
    backend: Backend,
    state: tokio::sync::Mutex<State>,
    /// Savepoints dropped without being released, undone before the next statement.
    dropped: std::sync::Mutex<Vec<u64>>,
    next: AtomicU64,
    /// What is done once the whole transaction has committed.
    after: std::sync::Mutex<After>,
}

#[derive(Debug)]
struct State {
    /// `None` once the scope committed or rolled back.
    tx: Option<BaseTx>,
    /// Open savepoints, innermost last.
    live: Vec<u64>,
    /// Why the transaction can no longer be trusted, once a savepoint could not be
    /// released or rolled back to (see [`Scope`]): every later statement and the commit
    /// fail with this, so nothing runs outside the transaction and nothing is reported
    /// committed that was rolled back.
    poisoned: Option<String>,
}

const ENDED: &str = "the transaction this handle belongs to has ended";
const POISONED: &str = "the transaction was rolled back and nothing more runs in it";

impl Scope {
    /// Begin a write transaction on `db` ([`Db::begin_locked`]: on SQLite it holds the
    /// database write lock) and share it.
    pub async fn begin(db: &Db) -> Result<Self> {
        Self::begin_within(db, None).await
    }

    /// [`Scope::begin`], with every wait bounded by `limit` when given: taking SQLite's write
    /// lock ([`Db::begin_locked_within`]) and every lock wait of the transaction's statements
    /// ([`Tx::bound_lock_waits`]; a failure to bound them rolls back explicitly).
    pub async fn begin_within(db: &Db, limit: Option<std::time::Duration>) -> Result<Self> {
        let Some(limit) = limit else {
            return db.begin_locked().await?.into_scope(db);
        };
        let mut tx = db.begin_locked_within(limit).await?;
        if let Err(error) = tx.bound_lock_waits(limit).await {
            if let Err(rollback) = tx.rollback().await {
                tracing::warn!(%rollback, %error, "rolling back after a failure failed");
            }
            return Err(error);
        }
        tx.into_scope(db)
    }

    pub(crate) fn new(db: &Db, tx: BaseTx, after: After) -> Self {
        let shared = Opaque::new(Shared {
            backend: tx.backend(),
            state: tokio::sync::Mutex::new(State {
                tx: Some(tx),
                live: Vec::new(),
                poisoned: None,
            }),
            dropped: std::sync::Mutex::new(Vec::new()),
            next: AtomicU64::new(1),
            after: std::sync::Mutex::new(after),
        });
        Self {
            db: db.scoped(shared.clone()),
            shared,
        }
    }

    /// Bound, on the database server, each later lock wait of this transaction's statements by
    /// `limit`, or (`None`) set it back to the server's default — as [`Tx::bound_lock_waits`]
    /// does, on the transaction itself, never inside a savepoint (whose rollback could undo
    /// it): refused while a savepoint is open.
    pub async fn bound_lock_waits(&self, limit: Option<std::time::Duration>) -> Result<()> {
        let mut guard = self.shared.enter().await?;
        if !guard.state.live.is_empty() {
            return Err(Error::internal(
                "lock waits are bounded on the transaction itself, not inside a savepoint",
            ));
        }
        guard
            .state
            .tx
            .as_mut()
            .ok_or_else(|| Error::storage(ENDED))?
            .bound(limit)
            .await
    }

    /// A handle whose statements run in this transaction.
    pub fn db(&self) -> Db {
        self.db.clone()
    }

    pub fn backend(&self) -> Backend {
        self.shared.backend
    }

    /// Commit everything done through the scope's handles. Handles still held afterwards
    /// fail with an error.
    pub async fn commit(self) -> Result<()> {
        let entered = self.shared.enter().await;
        let mut guard = match entered {
            Ok(guard) => guard,
            Err(error) => {
                // Poisoned: roll back whatever is left and report the failure.
                let mut state = self.shared.state.lock().await;
                if let Some(tx) = state.tx.take() {
                    drop(tx.rollback().await);
                }
                return Err(error);
            }
        };
        let tx = guard.state.tx.take().ok_or_else(|| Error::storage(ENDED))?;
        drop(guard);
        tx.commit().await?;
        std::mem::take(&mut *self.shared.after()).run();
        Ok(())
    }

    /// Undo everything done through the scope's handles.
    pub async fn rollback(self) -> Result<()> {
        let mut state = self.shared.state.lock().await;
        match state.tx.take() {
            Some(tx) => tx.rollback().await,
            None => Ok(()),
        }
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        // Dropping the transaction rolls it back; if a statement is running right now the
        // transaction goes when the last handle does.
        if let Ok(mut state) = self.shared.state.try_lock() {
            state.tx.take();
        }
    }
}

/// Exclusive use of the scope's connection, after undoing dropped savepoints.
pub(crate) struct Guard<'a> {
    state: tokio::sync::MutexGuard<'a, State>,
}

impl Shared {
    pub(crate) fn backend(&self) -> Backend {
        self.backend
    }

    fn after(&self) -> std::sync::MutexGuard<'_, After> {
        self.after.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) async fn enter(&self) -> Result<Guard<'_>> {
        let mut guard = Guard {
            state: self.state.lock().await,
        };
        if let Some(why) = &guard.state.poisoned {
            return Err(Error::storage(format!("{POISONED}: {why}")));
        }
        let dropped =
            std::mem::take(&mut *self.dropped.lock().unwrap_or_else(PoisonError::into_inner));
        // Rolling back to the outermost dropped savepoint undoes every one inside it.
        if let Some(outermost) = dropped
            .into_iter()
            .filter(|id| guard.state.live.contains(id))
            .min()
        {
            guard.undo(outermost).await?;
        }
        Ok(guard)
    }
}

impl Guard<'_> {
    pub(crate) fn conn(&mut self) -> Result<Conn<'_>> {
        self.state
            .tx
            .as_mut()
            .ok_or_else(|| Error::storage(ENDED))?
            .conn()
    }

    /// Run savepoint bookkeeping. A failure means the savepoints are gone — the backend
    /// rolled the whole transaction back (a MySQL deadlock, a full SQLite disk) or the
    /// connection broke — so the scope is poisoned.
    ///
    /// Boxed ([`corlith_core::boxed`]).
    fn run(&mut self, sql: String) -> Boxed<'_, Result<()>> {
        Box::pin(self.run_now(sql))
    }

    async fn run_now(&mut self, sql: String) -> Result<()> {
        let outcome = self.conn()?.run_rendered(sql).await;
        if let Err(error) = &outcome {
            self.state.poisoned = Some(error.to_string());
        }
        outcome
    }

    /// Note how a statement ended. One that failed once the time of the work was over gives up the
    /// whole scope, as it does a [`Tx`]: undoing that statement alone would leave the first half
    /// of the work to be committed (PostgreSQL and MariaDB; SQLite has rolled back everything).
    pub(crate) fn note<T>(&mut self, outcome: &Result<T>) {
        if cut_off_by_time(outcome) {
            self.state.poisoned = Some(CUT_OFF.to_owned());
        }
    }

    /// Roll back to savepoint `id` and drop it (and every savepoint inside it).
    async fn undo(&mut self, id: u64) -> Result<()> {
        self.run(format!("ROLLBACK TO SAVEPOINT {}", name(id)))
            .await?;
        self.run(format!("RELEASE SAVEPOINT {}", name(id))).await?;
        self.state.live.retain(|open| *open < id);
        Ok(())
    }

    /// Open a savepoint around one statement (see the module docs).
    pub(crate) async fn mark(&mut self, shared: &Shared) -> Result<Option<u64>> {
        let id = shared.next.fetch_add(1, Ordering::Relaxed);
        self.run(format!("SAVEPOINT {}", name(id))).await?;
        self.state.live.push(id);
        Ok(Some(id))
    }

    /// Close the savepoint [`mark`](Self::mark) opened: keep the statement's effect if it
    /// succeeded, undo it if it failed.
    pub(crate) async fn settle(&mut self, mark: Option<u64>, succeeded: bool) -> Result<()> {
        let Some(id) = mark else { return Ok(()) };
        if succeeded {
            self.run(format!("RELEASE SAVEPOINT {}", name(id))).await?;
            self.state.live.retain(|open| *open < id);
            Ok(())
        } else {
            self.undo(id).await
        }
    }
}

/// Savepoint names are generated from a counter, so they need no quoting.
fn name(id: u64) -> String {
    format!("corlith_sp_{id}")
}

/// A transaction begun on a scoped handle: a savepoint.
#[derive(Debug)]
pub(crate) struct Nested {
    shared: Opaque<Shared>,
    id: u64,
    done: bool,
}

impl Nested {
    pub(crate) fn begin(shared: &Opaque<Shared>) -> Boxed<'_, Result<Self>> {
        Box::pin(Self::begin_now(shared))
    }

    async fn begin_now(shared: &Opaque<Shared>) -> Result<Self> {
        let mut guard = shared.enter().await?;
        let id = shared.next.fetch_add(1, Ordering::Relaxed);
        guard.run(format!("SAVEPOINT {}", name(id))).await?;
        guard.state.live.push(id);
        Ok(Self {
            shared: shared.clone(),
            id,
            done: false,
        })
    }

    pub(crate) fn backend(&self) -> Backend {
        self.shared.backend
    }

    pub(crate) async fn enter(&self) -> Result<Guard<'_>> {
        let guard = self.shared.enter().await?;
        if !guard.state.live.contains(&self.id) {
            return Err(Error::storage(
                "this transaction was undone by a rollback of an enclosing one",
            ));
        }
        Ok(guard)
    }

    /// Keep what was done in it; `after` is done once the scope has committed.
    pub(crate) fn release(self, after: After) -> Boxed<'static, Result<()>> {
        Box::pin(self.release_now(after))
    }

    async fn release_now(mut self, after: After) -> Result<()> {
        self.done = true;
        let mut guard = self.enter().await?;
        guard
            .run(format!("RELEASE SAVEPOINT {}", name(self.id)))
            .await?;
        let id = self.id;
        guard.state.live.retain(|open| *open < id);
        self.shared.after().append(after);
        Ok(())
    }

    pub(crate) fn rollback(self) -> Boxed<'static, Result<()>> {
        Box::pin(self.rollback_now())
    }

    async fn rollback_now(mut self) -> Result<()> {
        self.done = true;
        let mut guard = self.shared.enter().await?;
        if guard.state.live.contains(&self.id) {
            guard.undo(self.id).await?;
        }
        Ok(())
    }
}

impl Drop for Nested {
    fn drop(&mut self) {
        if !self.done {
            self.shared
                .dropped
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(self.id);
        }
    }
}

impl Tx {
    /// Whether this transaction is a savepoint in a [`Scope`].
    pub fn is_nested(&self) -> bool {
        matches!(self.inner, crate::db::TxInner::Nested(_))
    }
}
