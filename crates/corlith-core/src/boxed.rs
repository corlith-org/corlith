//! Work kept on the heap.
//!
//! What an `async` function awaits is part of its own state, of its type, and of the stack of
//! whoever runs it. A function that **returns** a [`Boxed`], instead of being `async`, costs its
//! callers a pointer, and one allocation each time it is called. That is worth it where long
//! chains of work meet:
//!
//! * A long chain of large ones, such as a page that is laid out while a form is answered, took
//!   more than 4 MiB of stack without optimisation, and an overflow ends the program (fiftieth
//!   review, 50-BB4).
//! * Wherever work becomes a `dyn Future + Send` (every method of an `#[async_trait]`, every tool,
//!   job and route), the compiler looks for what is not `Send` in everything that work may await,
//!   however deep. For a method with lifetimes, as `#[async_trait]` writes them, it keeps nothing
//!   of what it found for the next one. This took nine tenths of the time the kernel took to
//!   compile. It ends at a [`Boxed`], which says that it is `Send`. A plain `Box::pin(work).await`
//!   is no such end: its type still names the work.

use std::future::Future;
use std::pin::Pin;

/// Work on the heap, of a type that does not say what it is.
pub type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
