//! Opaque page cursors.
//!
//! A list answers with `next_cursor` when more items follow; the client passes it back as
//! `cursor` with the **same** other parameters (`limit` may change). The cursor holds the
//! position and a fingerprint of the query it belongs to: one used with another query is
//! refused ([`Code::InvalidCursor`]), so a client cannot page through one listing with the
//! filters of another. It carries nothing secret and grants nothing: every page is
//! restricted to what the caller may view, whatever the cursor says, and the position is
//! bounded ([`crate::query::MAX_OFFSET`]).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{ApiError, Code};
use crate::query::MAX_OFFSET;

const VERSION: &str = "c1.";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    /// Position.
    o: u64,
    /// Query fingerprint.
    f: String,
}

/// The fingerprint of a query: its parameters other than `cursor` and `limit`, in a fixed
/// order.
pub fn fingerprint(pairs: &[(String, String)]) -> String {
    let mut kept: Vec<(&str, &str)> = pairs
        .iter()
        .filter(|(key, _)| key != "cursor" && key != "limit")
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    kept.sort_unstable();
    let mut hasher = Sha256::new();
    for (key, value) in kept {
        hasher.update(key.as_bytes());
        hasher.update(b"\0");
        hasher.update(value.as_bytes());
        hasher.update(b"\0");
    }
    hex::encode(&hasher.finalize()[..12])
}

/// The cursor of position `offset` in the query with `fingerprint`.
pub fn encode(offset: u64, fingerprint: &str) -> String {
    let body = serde_json::to_vec(&Body {
        o: offset,
        f: fingerprint.to_owned(),
    })
    .unwrap_or_default();
    format!("{VERSION}{}", URL_SAFE_NO_PAD.encode(body))
}

/// The position `cursor` stands for in the query with `fingerprint`.
pub fn decode(cursor: &str, fingerprint: &str) -> Result<u64, ApiError> {
    let invalid = || ApiError::new(Code::InvalidCursor);
    let encoded = cursor.strip_prefix(VERSION).ok_or_else(invalid)?;
    if encoded.len() > 256 {
        return Err(invalid());
    }
    let bytes = URL_SAFE_NO_PAD.decode(encoded).map_err(|_| invalid())?;
    let body: Body = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if body.f != fingerprint || body.o > MAX_OFFSET {
        return Err(invalid());
    }
    Ok(body.o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn cursors_round_trip_only_with_their_query() {
        let query = pairs(&[("order", "title:asc"), ("where.rating.gte", "3")]);
        let same_reordered = pairs(&[
            ("limit", "5"),
            ("where.rating.gte", "3"),
            ("order", "title:asc"),
            ("cursor", "whatever"),
        ]);
        let other = pairs(&[("order", "title:asc"), ("where.rating.gte", "4")]);
        let fp = fingerprint(&query);
        assert_eq!(fp, fingerprint(&same_reordered));
        assert_ne!(fp, fingerprint(&other));
        let cursor = encode(40, &fp);
        assert!(cursor.starts_with("c1."));
        assert_eq!(decode(&cursor, &fp).expect("valid"), 40);
        assert_eq!(
            decode(&cursor, &fingerprint(&other))
                .expect_err("other query")
                .code,
            Code::InvalidCursor
        );
    }

    #[test]
    fn forged_and_malformed_cursors_are_refused() {
        let fp = fingerprint(&[]);
        let beyond = encode(MAX_OFFSET + 1, &fp);
        for bad in [
            String::new(),
            "c1.".to_owned(),
            "c1.!!!".to_owned(),
            "c2.e30".to_owned(),
            format!("c1.{}", URL_SAFE_NO_PAD.encode(br#"{"o":1,"f":"x","z":1}"#)),
            format!("c1.{}", "A".repeat(300)),
            beyond,
        ] {
            assert_eq!(
                decode(&bad, &fp).expect_err("refused").code,
                Code::InvalidCursor,
                "{bad}"
            );
        }
    }
}
