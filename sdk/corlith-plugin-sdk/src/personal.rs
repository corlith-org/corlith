//! What a package keeps about one person that the host cannot read as being about anybody — in its
//! key/value store, or in collections it declares `personal_by_hook` —: the hooks `<id>.personal_export` and `<id>.personal_erase`.
//!
//! Both get a [`Person`]. The first answers [`Found`], the second deletes and answers [`Erased`].
//! The host waits a limited time; an error, no answer or another answer is reported to the
//! administrator as not done. An erasure must bear being asked for again.
//!
//! **Much to go through**: answer a part of it and `next`, and the hook is called again with that in
//! [`Person::next`], each call within a limit of its own, [`MAX_CALLS`] in all. The same `next`
//! twice is a failure.
//!
//! Records of collections that name a person, queued jobs and messages, uploads and file grants
//! are the host's to find: a package does nothing for those.
//!
//! Like [`crate::records`] this file is compiled into both the guest SDK and the host, so it
//! may only depend on `serde`, `serde_json` and `std`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The ends of the hooks' names, behind `<id>.`.
pub const EXPORT: &str = "personal_export";
pub const ERASE: &str = "personal_erase";

/// Most calls one export or erasure takes a package.
pub const MAX_CALLS: usize = 100;
/// Longest `next`, in bytes.
pub const MAX_NEXT_BYTES: usize = 1024;
/// Most sentences of [`Erased::left`] an administrator is shown, and the longest, in characters.
pub const MAX_LEFT: usize = 50;
pub const MAX_LEFT_CHARS: usize = 300;

/// Whom an administrator asks about.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    /// Their e-mail address, in lower case.
    pub address: String,
    /// The ids of their account, if they have one.
    #[serde(default)]
    pub accounts: Vec<String>,
    /// The guest ids records say are theirs.
    #[serde(default)]
    pub guests: Vec<String>,
    /// The `next` of the answer before this call; none in the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// The answer to [`EXPORT`]: what is kept, in any shape a person can read.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub found: Vec<Value>,
    /// There is more: call again with this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// The answer to [`ERASE`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Erased {
    /// How many things no longer say anything of the person.
    pub erased: u64,
    /// What still does and what to do about it, one plain sentence each: "The form “Contact” sends
    /// its mail to this address only: choose another, then erase again." While there is any, the
    /// erasure is not reported as complete.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<String>,
    /// There is more: call again with this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}
