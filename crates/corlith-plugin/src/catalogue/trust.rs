//! Whose signature on a catalogue counts, and which catalogue is newer.
//!
//! There are two kinds of keys, and each does one thing:
//!
//! * **Working keys** sign lists. They can say nothing about keys, their own included.
//! * **The reserve**, kept apart from them, signs no list. It says in one numbered statement
//!   ([`Charter`]) which working keys count from now on: all of them, so that one it does not
//!   name counts no more. The highest number wins, in whatever order statements arrive and
//!   whatever anybody else has said.
//!
//! A site starts from its [`Anchors`]: the working keys built into Corlith or named in its
//! settings, with the number they have, and the reserve. So whoever steals a working key can
//! sign lists until the reserve speaks once, and has nothing to say about what comes after.
//!
//! Every list names the charter it was made under, inside what is signed, and lists are compared
//! by that number first and their own second. A new charter therefore begins a new count,
//! however high a thief's numbers were, and no list from before it is taken again.
//!
//! What a site has once taken it keeps ([`Kept`]): the charter, the newest list's numbers, and
//! which versions were named as withdrawn.

use std::collections::BTreeMap;

use ed25519_dalek::{Signer, SigningKey};
use serde::{Deserialize, Serialize};

use super::{Catalogue, SignedCatalogue, is_hex_32, sha256};
use crate::package::signed;

/// Working keys one charter names at most.
pub const MAX_KEYS: usize = 8;
/// Withdrawn versions a site remembers at most.
const MAX_WITHDRAWN: usize = 5_000;
/// Prefix of the signed message.
const DOMAIN: &[u8] = b"corlith-plugin-catalogue-charter-v1\0";

/// Which working keys count, said by the reserve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Charter {
    /// Higher than any before.
    pub number: u64,
    /// Hex keys that sign lists from now on; every other one no longer does.
    pub keys: Vec<String>,
    /// The reserve (hex).
    pub by: String,
    pub signature: String,
}

fn normal(key: &str) -> String {
    key.trim().to_ascii_lowercase()
}

impl Charter {
    /// Name `keys` as the working keys. The number is the time (Unix seconds), so that it cannot
    /// be lost, and higher than `previous`.
    pub fn sign(reserve: &SigningKey, keys: &[String], now: u64, previous: u64) -> Self {
        let mut charter = Self {
            number: now.max(previous.saturating_add(1)),
            keys: keys.iter().map(|key| normal(key)).collect(),
            by: hex::encode(reserve.verifying_key().to_bytes()),
            signature: String::new(),
        };
        charter.signature = hex::encode(reserve.sign(&charter.message()).to_bytes());
        charter
    }

    fn message(&self) -> Vec<u8> {
        let mut message = DOMAIN.to_vec();
        message.extend_from_slice(&self.number.to_be_bytes());
        // Of one length each, so that their borders are plain.
        for key in &self.keys {
            message.extend_from_slice(key.as_bytes());
        }
        message
    }

    /// Well formed, and signed by one of `reserve`.
    fn is_by(&self, reserve: &[String]) -> bool {
        (1..=MAX_KEYS).contains(&self.keys.len())
            && self.keys.iter().all(|key| is_hex_32(key))
            && is_hex_32(&self.by)
            && reserve.iter().any(|key| normal(key) == self.by)
            && signed(&self.by, &self.message(), &self.signature)
    }
}

/// What a site trusts from the start (hex keys).
#[derive(Debug, Clone, Default)]
pub struct Anchors {
    pub working: Vec<String>,
    /// The number of the charter the working keys above are from; 0 before there was one.
    pub charter: u64,
    pub reserve: Vec<String>,
}

/// What a site remembers of the catalogue.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub charter: Option<Charter>,
    /// The newest list taken.
    pub seen: Option<Seen>,
    /// `<id> <version>` to the reason, for every version named as withdrawn under this charter:
    /// a list that leaves it out does not bring it back.
    pub withdrawn: BTreeMap<String, String>,
}

/// Which list is newer: by its charter, then by its own number.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Seen {
    pub charter: u64,
    pub sequence: u64,
    /// Of the list's text.
    pub sha256: String,
}

impl Seen {
    fn number(&self) -> (u64, u64) {
        (self.charter, self.sequence)
    }

    fn of(catalogue: &Catalogue, text: &str) -> Self {
        Self {
            charter: catalogue.charter,
            sequence: catalogue.sequence,
            sha256: sha256(text.as_bytes()),
        }
    }
}

/// Why a catalogue is not taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Refusal {
    /// There is no key to check it with: none is built in or set.
    NoKeys,
    /// No key that counts signed it.
    NotSigned,
    /// It is older than one this site has seen, or from before the working keys changed.
    Older,
    /// It has the number of one this site has seen, and says something else.
    Changed,
    /// What is signed is no catalogue this version of Corlith reads.
    Unreadable { why: String },
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoKeys => f.write_str("this site has no key to check a catalogue with"),
            Self::NotSigned => f.write_str("it is not signed by a key this site trusts"),
            Self::Older => f.write_str("it is older than one this site has already seen"),
            Self::Changed => {
                f.write_str("it differs from one with the same number this site has already seen")
            }
            Self::Unreadable { why } => f.write_str(why),
        }
    }
}

/// A catalogue that was taken.
#[derive(Debug, Clone)]
pub struct Accepted {
    pub catalogue: Catalogue,
    /// A key that counts and signed it.
    pub signed_by: String,
}

/// The trust of one site in one catalogue: its anchors and what it kept.
#[derive(Debug, Clone)]
pub struct Trust {
    anchors: Anchors,
    kept: Kept,
}

impl Trust {
    pub fn new(anchors: Anchors, kept: Kept) -> Self {
        Self { anchors, kept }
    }

    /// What to keep now, also after a refusal: the reserve's word counts whatever came with it.
    pub fn kept(&self) -> &Kept {
        &self.kept
    }

    /// The charter in force and its working keys.
    fn in_force(&self) -> (u64, Vec<String>) {
        match &self.kept.charter {
            Some(charter)
                if charter.number > self.anchors.charter
                    && charter.is_by(&self.anchors.reserve) =>
            {
                (charter.number, charter.keys.clone())
            }
            _ => {
                let working = self.anchors.working.iter();
                (
                    self.anchors.charter,
                    working.map(|key| normal(key)).collect(),
                )
            }
        }
    }

    /// Take `file`, or say why not. A new charter in it is kept either way.
    pub fn accept(&mut self, file: &SignedCatalogue) -> Result<Accepted, Refusal> {
        if self.anchors.working.is_empty() {
            return Err(Refusal::NoKeys);
        }
        let (number, _) = self.in_force();
        if let Some(charter) = &file.charter
            && charter.number > number
            && charter.is_by(&self.anchors.reserve)
        {
            self.kept.charter = Some(charter.clone());
        }
        let (number, accepted) = self.check(file)?;
        let new = Seen::of(&accepted.catalogue, &file.catalogue);
        match new.charter.cmp(&number) {
            std::cmp::Ordering::Less => return Err(Refusal::Older),
            // Only the reserve begins a new count.
            std::cmp::Ordering::Greater => {
                return Err(Refusal::Unreadable {
                    why: "it names a change of keys that nobody has signed".to_owned(),
                });
            }
            std::cmp::Ordering::Equal => {}
        }
        if let Some(seen) = &self.kept.seen {
            if new.number() < seen.number() {
                return Err(Refusal::Older);
            }
            if new.number() == seen.number() && new.sha256 != seen.sha256 {
                return Err(Refusal::Changed);
            }
        }
        // What a stolen key called withdrawn goes with the key.
        if self
            .kept
            .seen
            .as_ref()
            .is_some_and(|seen| seen.charter < number)
        {
            self.kept.withdrawn.clear();
        }
        self.remember_withdrawn(&accepted.catalogue);
        self.kept.seen = Some(new);
        Ok(self.with_what_was_withdrawn(accepted))
    }

    /// Read the list this site took last again: it must be exactly that one, by a key that still
    /// counts.
    pub fn read_again(&self, file: &SignedCatalogue) -> Result<Accepted, Refusal> {
        if self.anchors.working.is_empty() {
            return Err(Refusal::NoKeys);
        }
        let (number, accepted) = self.check(file)?;
        // A lower one is a list from before the reserve spoke, by a key that still counts. A higher
        // one means that the reserve's word was taken out of what is kept.
        if accepted.catalogue.charter > number {
            return Err(Refusal::Older);
        }
        let this = Seen::of(&accepted.catalogue, &file.catalogue);
        if self.kept.seen.as_ref() != Some(&this) {
            return Err(Refusal::Older);
        }
        Ok(self.with_what_was_withdrawn(accepted))
    }

    /// Signed by a working key, and readable. With the number of the charter in force.
    fn check(&self, file: &SignedCatalogue) -> Result<(u64, Accepted), Refusal> {
        let (number, working) = self.in_force();
        let signed_by = file
            .signed_by()
            .into_iter()
            .find(|key| working.contains(key))
            .ok_or(Refusal::NotSigned)?;
        // The numbers are inside what was signed, so nothing is read before this point.
        let catalogue = Catalogue::parse(&file.catalogue).map_err(|error| Refusal::Unreadable {
            why: error.to_string(),
        })?;
        Ok((
            number,
            Accepted {
                catalogue,
                signed_by,
            },
        ))
    }

    fn remember_withdrawn(&mut self, catalogue: &Catalogue) {
        for entry in &catalogue.plugins {
            for release in &entry.versions {
                if let Some(reason) = &release.withdrawn
                    && self.kept.withdrawn.len() < MAX_WITHDRAWN
                {
                    let version = format!("{} {}", entry.id, release.version);
                    self.kept.withdrawn.insert(version, reason.clone());
                }
            }
        }
    }

    fn with_what_was_withdrawn(&self, mut accepted: Accepted) -> Accepted {
        for entry in &mut accepted.catalogue.plugins {
            for release in &mut entry.versions {
                if release.withdrawn.is_none() {
                    let version = format!("{} {}", entry.id, release.version);
                    release.withdrawn = self.kept.withdrawn.get(&version).cloned();
                }
            }
        }
        accepted
    }
}

#[cfg(test)]
mod tests;
