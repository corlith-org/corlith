//! Keeping payloads out of what is stored and shown about a failure.
//!
//! Payloads may hold personal data or credentials (a reset link in an email). The error a
//! handler returns is free text, so before it is stored as `last_error` (and put into
//! hooks and logs) it passes through, in order:
//!
//! 1. the job type's own [`Job::redact_error`](crate::Job::redact_error);
//! 2. removal of every string in the payload (of at least [`MIN_SECRET_CHARS`] characters)
//!    that appears in the text, so a handler that formats a payload field into its error
//!    does not leak it; of a sensitive job also in other letter case, as a mail server may repeat
//!    an address (of any other job that would blot out ordinary words);
//! 3. control characters replaced by spaces and the text cut to [`MAX_ERROR_CHARS`].

use serde_json::Value;

/// Longest stored error text, in characters.
pub const MAX_ERROR_CHARS: usize = 1000;
/// Shorter payload strings are not redacted (they would match too much ordinary text).
pub(crate) const MIN_SECRET_CHARS: usize = 4;
/// At most this many payload strings are searched for, and only strings up to this
/// length, so redaction stays cheap for large payloads.
const MAX_SECRETS: usize = 512;
const MAX_SECRET_CHARS: usize = 2048;

pub(crate) const REDACTED: &str = "[redacted]";

/// Redact payload strings from `message` (of a `sensitive` job in whatever letter case), strip
/// control characters and bound its length.
pub(crate) fn bound_error(message: &str, payload: Option<&Value>, sensitive: bool) -> String {
    let mut text = message.to_owned();
    if let Some(payload) = payload {
        let mut secrets = Vec::new();
        collect_strings(payload, &mut secrets);
        // Longest first, so a secret that contains another is removed whole.
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        for secret in secrets {
            text = if sensitive {
                without(&text, &secret)
            } else {
                text.replace(secret.as_str(), REDACTED)
            };
        }
    }
    clean(&text, MAX_ERROR_CHARS)
}

/// `text` with [`REDACTED`] for every `secret` in it, in whatever ASCII letter case it is written
/// (eighty-first review BV6).
fn without(text: &str, secret: &str) -> String {
    // Changing the case of ASCII letters moves no byte: a place in one is the same in the other.
    let (lower, secret) = (text.to_ascii_lowercase(), secret.to_ascii_lowercase());
    let mut kept = String::with_capacity(text.len());
    let mut from = 0;
    for (at, found) in lower.match_indices(secret.as_str()) {
        kept.push_str(&text[from..at]);
        kept.push_str(REDACTED);
        from = at + found.len();
    }
    kept.push_str(&text[from..]);
    kept
}

/// Control characters (including CR and LF) become spaces; at most `max` characters.
pub(crate) fn clean(text: &str, max: usize) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect()
}

fn collect_strings(value: &Value, out: &mut Vec<String>) {
    if out.len() >= MAX_SECRETS {
        return;
    }
    match value {
        Value::String(text) => {
            let chars = text.chars().count();
            if (MIN_SECRET_CHARS..=MAX_SECRET_CHARS).contains(&chars) {
                out.push(text.clone());
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect_strings(item, out)),
        Value::Object(map) => map.values().for_each(|item| collect_strings(item, out)),
        // A number (a one-time code, an account number) is as secret as a string.
        Value::Number(number) => {
            let text = number.to_string();
            if text.chars().count() >= MIN_SECRET_CHARS {
                out.push(text);
            }
        }
        Value::Null | Value::Bool(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    #[test]
    fn removes_payload_strings_and_bounds_the_text() {
        let payload = json!({
            "to": "alice@example.com",
            "link": "https://example.com/reset?token=abc.def",
            "nested": [{"secret": "hunter22"}, "ok"],
            "n": 5,
        });
        let error = bound_error(
            "smtp said: 550 alice@example.com unknown\r\nwhile sending https://example.com/reset?token=abc.def (hunter22)",
            Some(&payload),
            false,
        );
        assert_eq!(
            error,
            "smtp said: 550 [redacted] unknown  while sending [redacted] ([redacted])"
        );
        assert_eq!(
            bound_error(
                "pin 123456 and 12",
                Some(&json!({"pin": 123_456, "n": 12})),
                false
            ),
            "pin [redacted] and 12"
        );
        assert_eq!(
            bound_error(
                "550 é ALICE@EXAMPLE.COM, alice@Example.com: Unknown",
                Some(&payload),
                true
            ),
            "550 é [redacted], [redacted]: Unknown"
        );
        // An ordinary word that is like a value but for its case stays readable.
        let named = json!({ "action": "Panic" });
        assert_eq!(
            bound_error("it panicked", Some(&named), false),
            "it panicked"
        );
        // Short strings ("ok") are left alone.
        assert_eq!(bound_error("ok", Some(&payload), true), "ok");
        let long = "é".repeat(MAX_ERROR_CHARS + 10);
        assert_eq!(
            bound_error(&long, None, false).chars().count(),
            MAX_ERROR_CHARS
        );
    }

    proptest! {
        #[test]
        fn never_contains_a_payload_secret_or_a_control_character(
            secret in "[a-zA-Z0-9@.]{4,40}",
            before in "\\PC{0,40}",
            after in "[\\x00-\\x1f\\PC]{0,40}",
        ) {
            // The marker itself is not a leak.
            prop_assume!(!REDACTED.contains(&secret.to_ascii_lowercase()));
            let payload = json!({ "field": secret.clone() });
            let shouted = secret.to_ascii_uppercase();
            let error = bound_error(&format!("{before}{secret}{shouted}{after}"), Some(&payload), true);
            let plain = bound_error(&format!("{before}{secret}{after}"), Some(&payload), false);
            prop_assert!(!plain.contains(&secret));
            prop_assert!(!error.to_ascii_lowercase().contains(&secret.to_ascii_lowercase()));
            prop_assert!(!error.chars().any(char::is_control));
            prop_assert!(error.chars().count() <= MAX_ERROR_CHARS);
        }
    }
}
