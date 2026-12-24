//! **The record of a content save** (forty-first review, content tools, conditions 1–3;
//! forty-second review AI1, AI4, AI7, AI8): who made each revision, and a hash chain per item.
//!
//! Each revision stores the SHA-256 of its content, its attribution and its place in its item's
//! chain in a fixed canonical form ([`revision_hash`]: every scalar tagged with its type, so a
//! number and a string never meet) and the hash of the item's revision before it
//! (`previous_hash`). The form is domain-separated from the audit log's hashing: it starts with
//! [`REVISION_FORM`], which no audit form is. Writing one costs one read of the item's chain head
//! (its highest place), made after the item's row was written in the same transaction (its row
//! lock orders the saves of one item), and no lock beyond it. The order of a history is the
//! chain's places, never the ids, which are each writing instance's clock (AI4).
//!
//! **What the chain proves alone, and what it does not.** A revision changed after it was written
//! without its hash recomputed, one taken out of the middle of a history, revisions put in another
//! order and one slipped in between two others each break the chain at that point
//! ([`verify_item`]). The chain is not keyed: whoever can write the database can rewrite a
//! history and recompute every hash, or cut its tail, and the chain alone stays consistent. What
//! catches that is the audit log, which the kernel's check compares each chain with
//! (`corlith_kernel::revisions::verify`): the revisions publications and unpublications name with
//! their hash, the chain heads recorded daily, the newest hash of every recorded destruction, and
//! the baseline of revisions written before the chain existed. A change made after the last record
//! that names an item — before the next heads record — is outside what any record can catch.

use std::collections::{BTreeMap, BTreeSet};

use corlith_db::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The first element of every revision's canonical form: names the form, and keeps it apart
/// from every form of the audit log's hashing.
///
/// The second form (forty-second review AI8, AI4): every string of a value written with a type
/// prefix as numbers are, so no string can stand for a number, and the revision's place in its
/// item's chain covered. The first form was never released; a revision hashed in it on a
/// development database verifies as changed.
pub const REVISION_FORM: &str = "corlith.content-revision.2";

/// The form of a revision an agent made: the second form's elements, then the agent. Used only
/// when there is one, so a revision without one hashes as it always did, and one whose agent was
/// taken away, changed or added after it was written no longer gives its stored hash.
pub const AGENT_REVISION_FORM: &str = "corlith.content-revision.3";

/// The form of a revision made by a call that a person approved: the second form's elements, then
/// the agent (null for none), then the approval request. Used only when there is a request, so
/// every revision without one hashes as before.
pub const APPROVED_REVISION_FORM: &str = "corlith.content-revision.4";

/// Who made a revision, as the save pipeline knew it — never from the input of the save
/// (forty-first review, content tools, condition 1). Recorded beside the account
/// (`author_id`) because an operator, the system or a plugin has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attribution {
    /// `operator`, `account`, `agent` (an agent, with its owner's authority narrowed: the
    /// revision's account is the owner's), `unattended` (an account's authority with no one
    /// present), `system`, `plugin`, `visitor` or `self_service`.
    pub kind: String,
    /// The agent that made it, by its id, when an agent did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Uuid>,
    /// The API token the change was made with (its id, never its secret).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<Uuid>,
    /// The front it came through: `cli`, `api`, `agent` or `admin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<String>,
    /// The audit log's source of the actor (`admin`, `cli`, `api`, `agent`, `import`, …).
    pub source: String,
    /// The tool that made it, when a tool did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// The approval request the change was asked for in, when a person approved one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Uuid>,
}

impl Default for Attribution {
    /// The system's own work (a reference removed after a deletion, a repair).
    fn default() -> Self {
        Self {
            kind: "system".to_owned(),
            agent: None,
            token: None,
            front: None,
            source: "system".to_owned(),
            tool: None,
            approval: None,
        }
    }
}

/// What a revision's hash covers: every column of the revision but the hash itself.
#[derive(Debug, Clone, Copy)]
pub struct Hashed<'a> {
    pub id: Uuid,
    pub entity_id: Uuid,
    pub title: &'a str,
    pub status: bool,
    pub fields: &'a serde_json::Map<String, Value>,
    pub author_id: Option<Uuid>,
    pub log: &'a str,
    pub created_at: Timestamp,
    pub stage: Option<&'a str>,
    pub parent_id: Option<Uuid>,
    pub attribution: &'a Attribution,
    pub recorded_at: Timestamp,
    pub previous_hash: Option<&'a str>,
    /// Its place in the item's chain.
    pub seq: Option<i64>,
}

/// SHA-256 (hex) of a revision's canonical form: [`REVISION_FORM`] (or
/// [`AGENT_REVISION_FORM`], for one an agent made, or [`APPROVED_REVISION_FORM`], for one an
/// approved call made), then every field in a fixed order, object keys sorted and numbers written one way, so a database that reorders JSON keys
/// or rewrites a number (`1.0` as `1`, `1e3` as `1000`) reads back the same hash.
pub fn revision_hash(revision: &Hashed<'_>) -> String {
    let attribution = revision.attribution;
    let mut canonical = json!([
        REVISION_FORM,
        revision.id.to_string(),
        revision.entity_id.to_string(),
        revision.title,
        revision.status,
        canonical(&Value::Object(revision.fields.clone())),
        revision.author_id.map(|id| id.to_string()),
        revision.log,
        revision.created_at.to_text(),
        revision.stage,
        revision.parent_id.map(|id| id.to_string()),
        attribution.kind,
        attribution.token.map(|id| id.to_string()),
        attribution.front,
        attribution.source,
        attribution.tool,
        revision.recorded_at.to_text(),
        revision.previous_hash,
        revision.seq,
    ]);
    let form = match (attribution.approval, attribution.agent) {
        (Some(_), _) => APPROVED_REVISION_FORM,
        (None, Some(_)) => AGENT_REVISION_FORM,
        (None, None) => REVISION_FORM,
    };
    if let (true, Some(elements)) = (form != REVISION_FORM, canonical.as_array_mut()) {
        if let Some(first) = elements.first_mut() {
            *first = json!(form);
        }
        elements.push(json!(attribution.agent.map(|id| id.to_string())));
        if let Some(approval) = attribution.approval {
            elements.push(json!(approval.to_string()));
        }
    }
    hex::encode(Sha256::digest(canonical.to_string().as_bytes()))
}

/// `value` with every object's keys sorted and every scalar but `true`, `false` and `null`
/// written as a string tagged with its type, so no two types meet (forty-second review AI8): a
/// string as `s` and itself, an integer as `n` and itself, any other number as `n` and the
/// integer it equals when it is one a 64-bit float holds exactly, else as `f` and its shortest
/// float form.
fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, Value> = map
                .iter()
                .map(|(key, value)| (key, canonical(value)))
                .collect();
            Value::Object(
                sorted
                    .into_iter()
                    .map(|(key, value)| (key.clone(), value))
                    .collect(),
            )
        }
        Value::Array(values) => Value::Array(values.iter().map(canonical).collect()),
        Value::Number(number) => Value::String(canonical_number(number)),
        Value::String(text) => Value::String(format!("s{text}")),
        other => other.clone(),
    }
}

/// The largest integer every float below it represents exactly (2^53).
const EXACT: f64 = 9_007_199_254_740_992.0;

fn canonical_number(number: &serde_json::Number) -> String {
    if let Some(integer) = number.as_i64() {
        return format!("n{integer}");
    }
    if let Some(integer) = number.as_u64() {
        return format!("n{integer}");
    }
    let float = number.as_f64().unwrap_or(f64::NAN);
    if float.fract() == 0.0 && float.abs() < EXACT {
        // Exact: an integral float below 2^53 converts without loss.
        let integer = float as i64;
        return format!("n{integer}");
    }
    format!("f{float:e}")
}

/// One stored revision as the verifier reads it, in the item's order.
#[derive(Debug, Clone)]
pub struct Link {
    pub id: Uuid,
    /// Its own hash, as stored (`None`: written before the chain existed).
    pub hash: Option<String>,
    /// The hash of the item's revision before it, as stored.
    pub previous_hash: Option<String>,
    /// Its hash computed again from its columns (`None` for a revision with no hash).
    pub computed: Option<String>,
}

/// Hashes an item's history may start from, beside none: the newest revision's hash of each
/// destruction of its revisions the audit log records (an item's deletion, the card revision
/// trim), by item.
pub type Anchors = BTreeMap<Uuid, BTreeSet<String>>;

/// Where an item's chain breaks, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Break {
    pub item: Uuid,
    /// The revision at which it breaks.
    pub revision: Uuid,
    pub problem: Problem,
}

/// Why a chain breaks at a revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// Its columns do not give its stored hash: it was changed after it was written.
    Changed,
    /// It does not follow the revision before it: one between them was taken out, the order
    /// was changed, or it was slipped in.
    NotLinked,
    /// It has no hash, after a revision that has one: forms never go back.
    Unhashed,
    /// The item's current revision is not among its revisions.
    CurrentMissing,
    /// It has no hash and the baseline taken when the chain began does not account for it: a
    /// history downgraded to "written before the chain existed" (forty-second review AI7).
    Downgraded,
    /// A revision a record of the audit log names — a publication, an unpublication, the chain
    /// heads recorded — is missing, or has another hash (forty-second review AI1: a history
    /// rewritten with recomputed hashes, or its tail cut).
    Unanchored,
    /// The item is gone and no deletion of it is recorded.
    DeletedUnrecorded,
}

impl Problem {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Changed => "changed after it was written",
            Self::NotLinked => {
                "does not follow the revision before it (one was removed, reordered or inserted)"
            }
            Self::Unhashed => "has no hash, after a revision that has one",
            Self::CurrentMissing => "the item's current revision is missing",
            Self::Downgraded => {
                "has no hash, and the baseline taken when the chain began does not account for it"
            }
            Self::Unanchored => {
                "a revision the audit log records (a publication or the chain heads) is missing or has another hash"
            }
            Self::DeletedUnrecorded => "the item is gone and no deletion of it is recorded",
        }
    }
}

/// The breaks of item `item`'s chain: `links` are its revisions in the order of their places in
/// the chain (those written before places existed first, by id), `anchors` the hashes its history may start from beside none, and
/// `current` the revisions its row names (current and pending), each of which must be there.
pub fn verify_item(
    item: Uuid,
    links: &[Link],
    anchors: Option<&BTreeSet<String>>,
    current: &[Uuid],
) -> Vec<Break> {
    let mut breaks = Vec::new();
    let mut hashed_before = false;
    // What the next hashed revision must name as its previous one: `None` at the start of a
    // history, or after a revision with no hash.
    let mut previous: Option<&str> = None;
    for (at, link) in links.iter().enumerate() {
        let broken = |problem| Break {
            item,
            revision: link.id,
            problem,
        };
        let Some(hash) = link.hash.as_deref() else {
            if hashed_before {
                breaks.push(broken(Problem::Unhashed));
            }
            previous = None;
            continue;
        };
        hashed_before = true;
        if link.computed.as_deref() != Some(hash) {
            breaks.push(broken(Problem::Changed));
        }
        let linked = match (link.previous_hash.as_deref(), previous) {
            (named, expected) if named == expected => true,
            // The first revision left may follow a destruction the audit log recorded.
            (Some(named), None) if at == 0 => anchors.is_some_and(|set| set.contains(named)),
            _ => false,
        };
        if !linked {
            breaks.push(broken(Problem::NotLinked));
        }
        previous = Some(hash);
    }
    for id in current {
        if !links.iter().any(|link| link.id == *id) {
            breaks.push(Break {
                item,
                revision: *id,
                problem: Problem::CurrentMissing,
            });
        }
    }
    breaks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attribution() -> Attribution {
        Attribution {
            kind: "account".to_owned(),
            token: Some(Uuid::nil()),
            front: Some("api".to_owned()),
            source: "api".to_owned(),
            tool: Some("content.update".to_owned()),
            agent: None,
            approval: None,
        }
    }

    /// An agent is part of what a revision's hash covers: one added, taken out or exchanged
    /// changes it. A revision no agent made hashes under the form it always had, so none stored
    /// before agents were known reads as changed.
    #[test]
    fn the_hash_covers_the_agent_and_is_the_old_one_without() {
        let fields = serde_json::Map::new();
        let nobody = attribution();
        let hash = |agent: Option<Uuid>| {
            let who = Attribution {
                agent,
                ..attribution()
            };
            revision_hash(&hashed(&fields, &who, None))
        };
        assert_eq!(
            hash(None),
            "f9ea770e97b846d3d31079fb01ad68d18dce49344e567695fd418ed2fd48b285",
            "the hash stored before agents were known"
        );
        assert_eq!(hash(None), revision_hash(&hashed(&fields, &nobody, None)));
        assert_ne!(hash(None), hash(Some(Uuid::nil())));
        assert_ne!(hash(Some(Uuid::max())), hash(Some(Uuid::nil())));
    }

    /// The same for the approval request, with and without an agent beside it.
    #[test]
    fn the_hash_covers_the_approval_and_is_the_old_one_without() {
        let fields = serde_json::Map::new();
        let hash = |agent: Option<Uuid>, approval: Option<Uuid>| {
            let who = Attribution {
                agent,
                approval,
                ..attribution()
            };
            revision_hash(&hashed(&fields, &who, None))
        };
        assert_eq!(
            hash(None, None),
            "f9ea770e97b846d3d31079fb01ad68d18dce49344e567695fd418ed2fd48b285"
        );
        let all = [
            hash(None, None),
            hash(Some(Uuid::nil()), None),
            hash(None, Some(Uuid::nil())),
            hash(None, Some(Uuid::max())),
            hash(Some(Uuid::nil()), Some(Uuid::nil())),
        ];
        assert_eq!(BTreeSet::from(all).len(), 5);
    }

    fn hashed<'a>(
        fields: &'a serde_json::Map<String, Value>,
        attribution: &'a Attribution,
        previous: Option<&'a str>,
    ) -> Hashed<'a> {
        Hashed {
            id: Uuid::nil(),
            entity_id: Uuid::max(),
            title: "Hello",
            status: true,
            fields,
            author_id: None,
            log: "",
            created_at: Timestamp::parse_text("2026-12-26T10:00:00.000000Z").expect("time"),
            stage: None,
            parent_id: None,
            attribution,
            recorded_at: Timestamp::parse_text("2026-12-26T10:00:01.000000Z").expect("time"),
            previous_hash: previous,
            seq: Some(1),
        }
    }

    /// Keys in any order and numbers written another way hash alike; anything else differs.
    #[test]
    fn the_hash_is_canonical_and_covers_every_column() {
        let who = attribution();
        let one = serde_json::from_str(r#"{"b": 1.0, "a": [1e3, 2.5, "x"]}"#).expect("json");
        let two = serde_json::from_str(r#"{"a": [1000, 2.5, "x"], "b": 1}"#).expect("json");
        assert_eq!(
            revision_hash(&hashed(&one, &who, None)),
            revision_hash(&hashed(&two, &who, None))
        );
        let base = revision_hash(&hashed(&one, &who, None));
        assert_ne!(base, revision_hash(&hashed(&one, &who, Some("x"))));
        let other = Attribution {
            tool: None,
            ..attribution()
        };
        assert_ne!(base, revision_hash(&hashed(&one, &other, None)));
        let mut changed = one.clone();
        changed.insert("c".to_owned(), json!(true));
        assert_ne!(base, revision_hash(&hashed(&changed, &who, None)));
        assert_eq!(base.len(), 64);
        // Forty-second review AI8: a number and the string its form used to be never meet.
        for (number, text) in [
            (json!({ "count": 5 }), json!({ "count": "n5" })),
            (json!({ "count": 1.5 }), json!({ "count": "f1.5e0" })),
            (json!(["x", 5]), json!(["x", "n5"])),
        ] {
            let number = serde_json::Map::from_iter([("v".to_owned(), number)]);
            let text = serde_json::Map::from_iter([("v".to_owned(), text)]);
            assert_ne!(
                revision_hash(&hashed(&number, &who, None)),
                revision_hash(&hashed(&text, &who, None)),
                "{number:?} and {text:?}"
            );
        }
        // Forty-second review AI4: the place in the chain is covered.
        let mut moved = hashed(&one, &who, None);
        moved.seq = Some(2);
        assert_ne!(base, revision_hash(&moved));
    }

    fn chain(count: usize) -> Vec<Link> {
        let mut links = Vec::new();
        let mut previous: Option<String> = None;
        for at in 0..count {
            let hash = format!("h{at}");
            links.push(Link {
                id: Uuid::from_u128(u128::try_from(at).expect("small") + 1),
                hash: Some(hash.clone()),
                previous_hash: previous.clone(),
                computed: Some(hash.clone()),
            });
            previous = Some(hash);
        }
        links
    }

    fn problems(links: &[Link], anchors: Option<&BTreeSet<String>>) -> Vec<Problem> {
        verify_item(Uuid::nil(), links, anchors, &[])
            .into_iter()
            .map(|found| found.problem)
            .collect()
    }

    /// Each way of tampering breaks the chain at the right revision, and an intact chain — a
    /// history that starts with unhashed revisions included — does not.
    #[test]
    fn every_tampering_is_a_break() {
        assert!(problems(&chain(4), None).is_empty());
        let mut legacy = chain(3);
        legacy.insert(
            0,
            Link {
                id: Uuid::from_u128(100),
                hash: None,
                previous_hash: None,
                computed: None,
            },
        );
        assert!(
            problems(&legacy, None).is_empty(),
            "unhashed first is legal"
        );
        // Altered.
        let mut altered = chain(4);
        altered[2].computed = Some("other".to_owned());
        assert_eq!(problems(&altered, None), [Problem::Changed]);
        // Stripped from the middle.
        let mut stripped = chain(4);
        stripped.remove(1);
        assert_eq!(problems(&stripped, None), [Problem::NotLinked]);
        // Reordered.
        let mut reordered = chain(4);
        reordered.swap(1, 2);
        assert_eq!(
            problems(&reordered, None),
            [Problem::NotLinked, Problem::NotLinked, Problem::NotLinked]
        );
        // Inserted.
        let mut inserted = chain(3);
        inserted.insert(
            1,
            Link {
                id: Uuid::from_u128(50),
                hash: Some("forged".to_owned()),
                previous_hash: Some("h0".to_owned()),
                computed: Some("forged".to_owned()),
            },
        );
        assert_eq!(problems(&inserted, None), [Problem::NotLinked]);
        // A hashless revision after a hashed one.
        let mut back = chain(3);
        back.push(Link {
            id: Uuid::from_u128(60),
            hash: None,
            previous_hash: None,
            computed: None,
        });
        assert_eq!(problems(&back, None), [Problem::Unhashed]);
        // The start removed: a break, unless a recorded destruction names it.
        let mut trimmed = chain(4);
        trimmed.drain(0..2);
        assert_eq!(problems(&trimmed, None), [Problem::NotLinked]);
        let anchors = BTreeSet::from(["h1".to_owned()]);
        assert!(problems(&trimmed, Some(&anchors)).is_empty());
        // The current revision missing.
        let found = verify_item(Uuid::nil(), &chain(2), None, &[Uuid::from_u128(99)]);
        assert_eq!(found[0].problem, Problem::CurrentMissing);
    }
}
