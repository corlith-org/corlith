//! Values shared behind a type that does not say what is in them.
//!
//! Nearly all work holds the services of the application, or a database handle. Wherever work
//! becomes a `dyn Future + Send` ([`crate::boxed`]) the compiler asks whether what it holds is
//! `Send`, and looks through every field down to the last type of every library for the answer:
//! for each method of an `#[async_trait]` anew. This took most of the time the kernel took to
//! compile. An [`Opaque`] is `Send` and `Sync` whatever it holds, because only what is both can
//! be put into one; the compiler looks no further.
//!
//! It is an [`Arc`] otherwise. Reading it costs a call through a table, a nanosecond or two.

use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, Weak};

trait Holds<T> {
    fn held(&self) -> &T;
}

impl<T> Holds<T> for T {
    fn held(&self) -> &T {
        self
    }
}

/// A shared `T`, as `Arc<T>` is, that the compiler does not look into.
pub struct Opaque<T: 'static>(Arc<dyn Holds<T> + Send + Sync>);

impl<T: Send + Sync> Opaque<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(value))
    }
}

impl<T> Opaque<T> {
    /// A reference that does not keep the value alive.
    pub fn downgrade(&self) -> WeakOpaque<T> {
        WeakOpaque(Arc::downgrade(&self.0))
    }
}

impl<T> Deref for Opaque<T> {
    type Target = T;

    fn deref(&self) -> &T {
        Holds::<T>::held(&*self.0)
    }
}

impl<T> Clone for Opaque<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: fmt::Debug> fmt::Debug for Opaque<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&**self, f)
    }
}

/// A reference to what an [`Opaque`] holds that does not keep it alive, as [`Weak`] is.
pub struct WeakOpaque<T: 'static>(Weak<dyn Holds<T> + Send + Sync>);

impl<T: Send + Sync> WeakOpaque<T> {
    /// One whose value is gone.
    pub fn gone() -> Self {
        Self(Weak::<T>::new())
    }
}

impl<T> WeakOpaque<T> {
    pub fn upgrade(&self) -> Option<Opaque<T>> {
        self.0.upgrade().map(Opaque)
    }

    /// Whether the value still exists.
    pub fn alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

impl<T> Clone for WeakOpaque<T> {
    fn clone(&self) -> Self {
        Self(Weak::clone(&self.0))
    }
}

impl<T> fmt::Debug for WeakOpaque<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(Weak)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_shared_and_dropped_as_an_arc_is() {
        let first = Opaque::new(vec![1, 2]);
        let second = first.clone();
        let weak = first.downgrade();
        assert_eq!(*second, [1, 2]);
        assert_eq!(format!("{first:?} {weak:?}"), "[1, 2] (Weak)");
        drop(first);
        assert_eq!(weak.upgrade().map(|value| value.len()), Some(2));
        drop(second);
        assert!(!weak.alive() && weak.upgrade().is_none());
        assert!(!WeakOpaque::<String>::gone().alive());
    }
}
