//! Strict JSON request bodies.
//!
//! The caller has already refused a body over the API's size limit and one that is not
//! `application/json`. Here the nesting depth is measured on the raw bytes **before** any
//! parsing (so a deeply nested body costs one linear scan, never a deep recursion), then the
//! body is read into the operation's type, whose members are all named: an unknown member
//! (`owner_id`, `status`, `revision_id`, …) is refused, never ignored.

use serde::de::DeserializeOwned;

use corlith_core::msg;

use crate::error::{ApiError, Code};

/// Deepest nesting of arrays and objects a body may have (the top-level object counts).
pub const MAX_DEPTH: usize = 32;

/// How deeply `bytes` nest arrays and objects (strings and escapes are skipped). A body
/// that is not JSON may get any answer; the parser refuses it afterwards.
pub fn depth(bytes: &[u8]) -> usize {
    let mut depth = 0_usize;
    let mut deepest = 0_usize;
    let mut in_string = false;
    let mut escaped = false;
    for &byte in bytes {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

/// Read `bytes` as `T` (see the module documentation).
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, ApiError> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(ApiError::with_message(
            Code::InvalidBody,
            msg!("api-body-needed"),
        ));
    }
    if depth(bytes) > MAX_DEPTH {
        return Err(ApiError::with_message(
            Code::InvalidBody,
            msg!("api-body-too-deep", max = MAX_DEPTH),
        ));
    }
    serde_json::from_slice(bytes).map_err(|error| {
        // serde's messages name the member and the expected type, never other data.
        ApiError::with_message(
            Code::InvalidBody,
            msg!("api-body-invalid", detail = error.to_string()),
        )
    })
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(deny_unknown_fields)]
    struct Item {
        title: String,
        #[serde(default)]
        fields: serde_json::Map<String, serde_json::Value>,
    }

    #[test]
    fn depth_skips_strings_and_escapes() {
        assert_eq!(depth(b"{}"), 1);
        assert_eq!(depth(br#"{"a": [[1], {"b": []}]}"#), 4);
        assert_eq!(depth(br#"{"a": "[[[[{{{{"}"#), 1);
        assert_eq!(depth(br#"{"a": "\"[[[["}"#), 1);
        assert_eq!(depth(br#"{"a": "\\", "b": [[]]}"#), 3);
        assert_eq!(depth(b"]]]]"), 0);
    }

    #[test]
    fn unknown_members_and_deep_bodies_are_refused() {
        let ok: Item = decode(br#"{"title": "x"}"#).expect("valid");
        assert_eq!(ok.title, "x");
        for bad in [
            &br#"{"title": "x", "owner_id": "00000000-0000-0000-0000-000000000000"}"#[..],
            br#"{"title": "x", "status": true}"#,
            br#"{"title": 5}"#,
            b"not json",
            b"",
            b"   ",
        ] {
            let error = decode::<Item>(bad).expect_err("refused");
            assert_eq!(
                error.code,
                Code::InvalidBody,
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
        let deep = format!(
            r#"{{"title": "x", "fields": {{"a": {}1{}}}}}"#,
            "[".repeat(MAX_DEPTH),
            "]".repeat(MAX_DEPTH)
        );
        let error = decode::<Item>(deep.as_bytes()).expect_err("too deep");
        assert!(error.message.contains("nested"), "{error}");
        // Exactly at the limit is fine.
        let fine = format!(
            r#"{{"title": "x", "fields": {{"a": {}1{}}}}}"#,
            "[".repeat(MAX_DEPTH - 2),
            "]".repeat(MAX_DEPTH - 2)
        );
        assert!(decode::<Item>(fine.as_bytes()).is_ok());
        // Hostile depth costs a scan, not a recursion.
        let bomb = "[".repeat(1_000_000);
        assert_eq!(
            decode::<Item>(bomb.as_bytes()).expect_err("bomb").code,
            Code::InvalidBody
        );
    }

    #[test]
    fn unknown_member_message_names_the_member() {
        let error = decode::<Item>(br#"{"title": "x", "revision_id": "r"}"#).expect_err("unknown");
        assert!(error.message.contains("revision_id"), "{error}");
    }
}
