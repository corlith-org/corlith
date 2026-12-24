//! Redirect statuses and the loop and chain check made when a redirect is saved.

use std::collections::BTreeSet;
use std::fmt;

use corlith_core::{Message, Text, msg};
use serde::{Deserialize, Serialize};

/// Most redirects one request may be sent through before reaching a page. A redirect whose
/// target would start a longer chain is refused when it is saved.
pub const MAX_HOPS: usize = 5;

/// The status a redirect answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(try_from = "u16", into = "u16")]
pub enum Status {
    /// 301: moved for good (the default; what automatic redirects use).
    #[default]
    Moved,
    /// 302: found elsewhere for now.
    Found,
    /// 307: temporarily elsewhere, same method.
    Temporary,
    /// 308: moved for good, same method.
    Permanent,
}

impl Status {
    pub const ALL: [Self; 4] = [Self::Moved, Self::Found, Self::Temporary, Self::Permanent];

    pub fn code(self) -> u16 {
        match self {
            Self::Moved => 301,
            Self::Found => 302,
            Self::Temporary => 307,
            Self::Permanent => 308,
        }
    }

    pub fn from_code(code: u16) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.code() == code)
    }
}

impl TryFrom<u16> for Status {
    type Error = String;

    fn try_from(code: u16) -> Result<Self, String> {
        Self::from_code(code).ok_or_else(|| format!("{code} is not 301, 302, 307 or 308"))
    }
}

impl From<Status> for u16 {
    fn from(status: Status) -> Self {
        status.code()
    }
}

/// Why a redirect would make a loop or too long a chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChainError {
    /// The target leads back to the source (directly or through other redirects).
    Loop(Vec<String>),
    /// The target starts a chain of more than [`MAX_HOPS`] redirects.
    TooLong(Vec<String>),
}

impl ChainError {
    /// What is wrong, as a message.
    pub fn message(&self) -> Message {
        match self {
            Self::Loop(path) => msg!("paths-chain-loop", path = path.join(" → ")),
            Self::TooLong(path) => {
                msg!(
                    "paths-chain-too-long",
                    max = MAX_HOPS,
                    path = path.join(" → ")
                )
            }
        }
    }
}

impl fmt::Display for ChainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", Text::from(self.message()))
    }
}

impl std::error::Error for ChainError {}

/// Follows a new redirect's target through the existing redirects, one hop at a time
/// (the caller looks each hop up), refusing a cycle or a chain longer than [`MAX_HOPS`].
#[derive(Debug, Clone)]
pub struct ChainWalk {
    visited: BTreeSet<String>,
    trail: Vec<String>,
}

impl ChainWalk {
    /// A walk starting at the new redirect's `source` (canonical).
    pub fn new(source: &str) -> Self {
        Self {
            visited: BTreeSet::from([source.to_owned()]),
            trail: vec![source.to_owned()],
        }
    }

    /// The next path the chain reaches (the canonical path of an internal target). Errors
    /// when it was reached before (a loop) or the chain grew too long.
    pub fn step(&mut self, next: &str) -> Result<(), ChainError> {
        self.trail.push(next.to_owned());
        if !self.visited.insert(next.to_owned()) {
            return Err(ChainError::Loop(self.trail.clone()));
        }
        // The new redirect is the first hop; `trail` holds the source and every target.
        if self.trail.len() > MAX_HOPS + 1 {
            return Err(ChainError::TooLong(self.trail.clone()));
        }
        Ok(())
    }

    /// The whole chain, when `before` (the longest of the paths already redirected to the
    /// source, ending in the source) and this walk together send a request through more
    /// than [`MAX_HOPS`] redirects.
    pub fn joined(&self, mut before: Vec<String>) -> Option<Vec<String>> {
        let hops = before.len().saturating_sub(1) + self.trail.len() - 1;
        (hops > MAX_HOPS).then(|| {
            before.extend(self.trail.iter().skip(1).cloned());
            before
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses() {
        for status in Status::ALL {
            assert_eq!(Status::from_code(status.code()), Some(status));
        }
        assert_eq!(Status::from_code(200), None);
        assert!(serde_json::from_value::<Status>(serde_json::json!(303)).is_err());
        assert_eq!(
            serde_json::to_value(Status::Permanent).expect("json"),
            serde_json::json!(308)
        );
    }

    #[test]
    fn loops_and_long_chains_are_refused() {
        let mut walk = ChainWalk::new("/a");
        assert!(walk.step("/b").is_ok());
        assert!(matches!(walk.step("/a"), Err(ChainError::Loop(_))));

        let mut self_loop = ChainWalk::new("/a");
        assert!(matches!(self_loop.step("/a"), Err(ChainError::Loop(_))));

        let mut long = ChainWalk::new("/0");
        for n in 1..=MAX_HOPS {
            assert!(long.step(&format!("/{n}")).is_ok(), "hop {n}");
        }
        let error = long.step("/x").expect_err("too long");
        assert!(matches!(error, ChainError::TooLong(_)));
        assert!(error.to_string().contains("/0 → /1"));
    }
}
