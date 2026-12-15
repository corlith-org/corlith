//! Keeping payloads out of what is stored and shown about a failure.
//!
//! Payloads may hold personal data or credentials (a reset link in an email). The error a
//! handler returns is free text, so before it is stored as `last_error` (and put into
//! hooks and logs) it passes through, in order:
//!
//! 1. the job type's own [`Job::redact_error`](crate::Job::redact_error);
//! 2. removal of every string in the payload (of at least [`MIN_SECRET_CHARS`] characters)
//!    that appears in the text, so a handler that formats a payload field into its error
//!    does not leak it;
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

/// Redact payload strings from `message`, strip control characters and bound its length.
pub(crate) fn bound_error(message: &str, payload: Option<&Value>) -> String {
    let mut text = message.to_owned();
    if let Some(payload) = payload {
        let mut secrets = Vec::new();
        collect_strings(payload, &mut secrets);
        // Longest first, so a secret that contains another is removed whole.
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        for secret in secrets {
            if text.contains(secret.as_str()) {
                text = text.replace(secret.as_str(), REDACTED);
            }
        }
    }
    clean(&text, MAX_ERROR_CHARS)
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
        );
        assert_eq!(
            error,
            "smtp said: 550 [redacted] unknown  while sending [redacted] ([redacted])"
        );
        assert_eq!(
            bound_error("pin 123456 and 12", Some(&json!({"pin": 123_456, "n": 12}))),
            "pin [redacted] and 12"
        );
        // Short strings ("ok") are left alone.
        assert_eq!(bound_error("ok", Some(&payload)), "ok");
        let long = "é".repeat(MAX_ERROR_CHARS + 10);
        assert_eq!(bound_error(&long, None).chars().count(), MAX_ERROR_CHARS);
    }

    proptest! {
        #[test]
        fn never_contains_a_payload_secret_or_a_control_character(
            secret in "[a-zA-Z0-9@.]{4,40}",
            before in "\\PC{0,40}",
            after in "[\\x00-\\x1f\\PC]{0,40}",
        ) {
            // The marker itself is not a leak.
            prop_assume!(!REDACTED.contains(secret.as_str()));
            let payload = json!({ "field": secret.clone() });
            let error = bound_error(&format!("{before}{secret}{after}"), Some(&payload));
            prop_assert!(!error.contains(&secret));
            prop_assert!(!error.chars().any(char::is_control));
            prop_assert!(error.chars().count() <= MAX_ERROR_CHARS);
        }
    }
}
