//! Work kept on the heap.
//!
//! What an `async` function awaits is part of its own state, and of the stack of whoever runs it.
//! A long chain of large ones, such as a page that is laid out while a form is answered, took more
//! than 4 MiB of stack without optimisation, and an overflow ends the program (fiftieth review,
//! 50-BB4). A function that **returns** a [`Boxed`], instead of being `async`, costs its callers a
//! pointer.

use std::future::Future;
use std::pin::Pin;

pub(crate) type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
