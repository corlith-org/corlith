//! Keeping payloads and mail addresses out of what is stored and shown about a failure.
//!
//! Payloads may hold personal data or credentials (a reset link in an email). The error a
//! handler returns is free text, so before it is stored as `last_error` and in `job_attempts` (and
//! put into hooks and logs) it passes through, in order:
//!
//! 1. the job type's own [`Job::redact_error`](crate::Job::redact_error);
//! 2. removal of every string in the payload (of at least [`MIN_SECRET_CHARS`] characters)
//!    that appears in the text, so a handler that formats a payload field into its error
//!    does not leak it; of a sensitive job also in other letter case, as a mail server may repeat
//!    an address (of any other job that would blot out ordinary words);
//! 3. removal of every mail address, whoever's job it is, in the usual spellings
//!    ([`addresses`]): a server's answer may name one the payload does not have, or not so;
//! 4. control characters replaced by spaces and the text cut to [`MAX_ERROR_CHARS`]. Last, so that
//!    no address is cut before its `@` and passes for a word.
//!
//! An address put into words ("mailbox ann.lee of example.com") stays: nothing tells it from
//! "status of example.com". A type whose errors may say such a thing takes it out in step 1.

use std::collections::BTreeSet;
use std::ops::Range;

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

/// How much of an error is looked at, in bytes: whoever wrote it chose its length (eighty-second
/// review BW11).
const MOST_READ: usize = 32 * 1024;
/// The end of that is read only to know what the text before it belongs to: as long as the longest
/// payload string.
const READ_AHEAD: usize = MAX_SECRET_CHARS * 4;

/// Redact payload strings (of a `sensitive` job in whatever letter case) and mail addresses from
/// `message`, strip control characters and bound its length.
pub(crate) fn bound_error(message: &str, payload: Option<&Value>, sensitive: bool) -> String {
    let read = &message[..message.floor_char_boundary(MOST_READ)];
    let mut found = addresses(read);
    if let Some(payload) = payload {
        let mut secrets = Vec::new();
        collect_strings(payload, &mut secrets);
        // Changing the case of ASCII letters moves no byte: a place in one is the same in the other.
        let lower = sensitive.then(|| read.to_ascii_lowercase());
        let text = lower.as_deref().unwrap_or(read);
        if sensitive {
            secrets
                .iter_mut()
                .for_each(|secret| secret.make_ascii_lowercase());
        }
        // Each once: a payload may say one thing 512 times.
        for secret in secrets.into_iter().collect::<BTreeSet<String>>() {
            found.extend(
                text.match_indices(secret.as_str())
                    .map(|(at, part)| at..at + part.len()),
            );
        }
    }
    let mut kept = read;
    if read.len() < message.len() {
        // What the cut goes through may be an address whose `@` was not read.
        let whole = read.trim_end_matches(within).len();
        found.push(whole..read.len());
        kept = &read[..read.floor_char_boundary(MOST_READ - READ_AHEAD)];
        found.retain(|place| place.start < kept.len());
    }
    clean(&without(kept, found), MAX_ERROR_CHARS)
}

/// `text` without mail addresses, in the usual spellings ([`addresses`]).
pub(crate) fn without_addresses(text: &str) -> String {
    bound_error(text, None, false)
}

/// `text` with one [`REDACTED`] for each of `places`, and for those that overlap.
fn without(text: &str, mut places: Vec<Range<usize>>) -> String {
    places.sort_unstable_by_key(|place| (place.start, place.end));
    let mut kept = String::with_capacity(text.len());
    let mut from = 0;
    for place in places {
        if place.start >= from {
            kept.push_str(&text[from..place.start]);
            kept.push_str(REDACTED);
        }
        from = from.max(place.end);
    }
    // The last place may go on past the end of `text`.
    kept.push_str(text.get(from..).unwrap_or_default());
    kept
}

/// A character as it is meant, and where the text spells it.
#[derive(Debug, Clone)]
struct Letter {
    meant: char,
    at: Range<usize>,
}

/// How often a text is decoded: an address in a link in an entity in a string of JSON. What is
/// encoded still deeper is taken for an `@`, so the work has a bound and nothing hides below it.
const MOST_DECODED: usize = 5;

/// Where `text` has mail addresses, each with whatever is written to it without a space.
///
/// The usual spellings: as it is, with a quoted name before the `@`, with an `@` of full width, in
/// percent-encoding, character references of HTML and escapes of JSON (each also encoded more than
/// once), `=40` of quoted-printable and `(at)`, both only before what looks like a domain.
fn addresses(text: &str) -> Vec<Range<usize>> {
    let mut letters: Vec<Letter> = text
        .char_indices()
        .map(|(at, meant)| Letter {
            meant,
            at: at..at + meant.len_utf8(),
        })
        .collect();
    for round in 0..=MOST_DECODED {
        match decoded(&letters, round == MOST_DECODED) {
            Some(next) => letters = next,
            None => break,
        }
    }
    let mut found = Vec::new();
    let (mut at, mut done) = (0, 0);
    while at < letters.len() {
        let end = at + run(&letters[at..], within);
        if letters[at..end].iter().any(|letter| letter.meant == '@') {
            let start = beginning(&letters, at, done);
            found.push(letters[start].at.start..letters[end - 1].at.end);
            done = end;
        }
        at = end.max(at + 1);
    }
    found
}

/// Whether `c` may stand in an address, or in what is written to it without a space.
fn within(c: char) -> bool {
    !c.is_whitespace() && !"<>()[]{},;:\"'`|".contains(c)
}

/// How many of `letters`, from the first on, are `of` a kind.
fn run(letters: &[Letter], of: impl Fn(char) -> bool) -> usize {
    letters
        .iter()
        .position(|letter| !of(letter.meant))
        .unwrap_or(letters.len())
}

/// Where the address begins whose last part begins at `at`, not before `done`: a name may be
/// quoted (`"ann lee"@example.com`) and have an apostrophe (`o'neill@example.com`).
fn beginning(letters: &[Letter], at: usize, done: usize) -> usize {
    let meant = |at: usize| letters[at].meant;
    let mut start = at;
    if meant(at) == '@' && at > done && meant(at - 1) == '"' {
        let escaped = |quote: usize| quote > done && meant(quote - 1) == '\\';
        let last = at - 1;
        let first = (done..last)
            .rev()
            .find(|&place| meant(place) == '"' && escaped(place) == escaped(last));
        // `{"to":"@home"}`: that quote opens.
        if let Some(first) = first
            && letters[first..last]
                .iter()
                .any(|letter| letter.meant.is_alphanumeric())
        {
            return first;
        }
    }
    while start >= done + 2 && meant(start - 1) == '\'' && meant(start - 2).is_alphanumeric() {
        start -= 1;
        while start > done && within(meant(start - 1)) {
            start -= 1;
        }
    }
    start
}

/// `letters` with what they encode, once; `None` when they encode nothing. With `deepest`, an `@`
/// for each thing encoded.
fn decoded(letters: &[Letter], deepest: bool) -> Option<Vec<Letter>> {
    let mut out: Vec<Letter> = Vec::with_capacity(letters.len());
    let mut changed = false;
    let mut at = 0;
    while at < letters.len() {
        let Some((meant, length)) = encoded(&letters[at..]) else {
            out.push(letters[at].clone());
            at += 1;
            continue;
        };
        changed = true;
        let mut start = letters[at].at.start;
        if letters[at].meant == '(' || letters[at].meant == '[' {
            // `ann (at) example.com`: the spaces belong to it.
            while let Some(space) = out.pop_if(|before| before.meant == ' ') {
                start = space.at.start;
            }
        }
        out.push(Letter {
            meant: if deepest { '@' } else { meant },
            at: start..letters[at + length - 1].at.end,
        });
        at += length;
    }
    changed.then_some(out)
}

/// What the first of `letters` encode, and how many of them do.
fn encoded(letters: &[Letter]) -> Option<(char, usize)> {
    let is = |at: usize, text: &str| {
        text.chars().enumerate().all(|(offset, c)| {
            letters
                .get(at + offset)
                .is_some_and(|letter| letter.meant.eq_ignore_ascii_case(&c))
        })
    };
    match letters.first()?.meant {
        '\u{ff20}' | '\u{fe6b}' => Some(('@', 1)),
        '%' => {
            // At most the four bytes of one character.
            let mut bytes = Vec::with_capacity(4);
            for at in [0, 3, 6, 9] {
                if !is(at, "%") {
                    break;
                }
                bytes.push(u8::try_from(number(letters, at + 1, 2..=2, 16)?.0).ok()?);
                if let Ok(text) = std::str::from_utf8(&bytes) {
                    return Some((text.chars().next()?, at + 3));
                }
            }
            None
        }
        '&' if is(1, "#") => {
            let (from, radix) = if is(2, "x") { (3, 16) } else { (2, 10) };
            let (value, digits) = number(letters, from, 1..=10, radix)?;
            let end = from + digits;
            Some((char::from_u32(value)?, end + usize::from(is(end, ";"))))
        }
        '&' => [
            ("amp;", '&'),
            ("commat;", '@'),
            ("lt;", '<'),
            ("gt;", '>'),
            ("quot;", '"'),
        ]
        .into_iter()
        .find(|(name, _)| is(1, name))
        .map(|(name, meant)| (meant, 1 + name.len())),
        '\\' if is(1, "\\") => Some(('\\', 2)),
        '\\' if is(1, "u{") => {
            let (value, digits) = number(letters, 3, 1..=6, 16)?;
            is(3 + digits, "}").then_some((char::from_u32(value)?, 4 + digits))
        }
        '\\' => {
            let digits = if is(1, "u") {
                4
            } else if is(1, "x") {
                2
            } else {
                return None;
            };
            let (value, _) = number(letters, 2, digits..=digits, 16)?;
            Some((char::from_u32(value)?, 2 + digits))
        }
        '=' if is(1, "40") && names_a_domain(&letters[3..]) => Some(('@', 3)),
        '(' | '[' => {
            let spaces = |from: usize| from + run(&letters[from..], |c| c == ' ');
            if is(1, "at)") || is(1, "at]") {
                let end = spaces(4);
                names_a_domain(&letters[end..]).then_some(('@', end))
            } else if is(1, "dot)") || is(1, "dot]") {
                Some(('.', spaces(5)))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The number written from `from` on in as many digits as there are, if they are so `many`; and
/// how many they are.
fn number(
    letters: &[Letter],
    from: usize,
    many: std::ops::RangeInclusive<usize>,
    radix: u32,
) -> Option<(u32, usize)> {
    let digits = letters
        .get(from..)?
        .iter()
        .take(*many.end())
        .map_while(|letter| letter.meant.to_digit(radix));
    let (value, count) = digits.fold((0_u32, 0), |(value, count), digit| {
        (value.saturating_mul(radix).saturating_add(digit), count + 1)
    });
    many.contains(&count).then_some((value, count))
}

/// Whether `letters` begin with what looks like a domain: labels with dots between them, the last
/// one of letters.
fn names_a_domain(letters: &[Letter]) -> bool {
    let end = run(letters, |c| c.is_alphanumeric() || c == '-' || c == '.');
    let name: String = letters[..end].iter().map(|letter| letter.meant).collect();
    name.trim_end_matches('.')
        .rsplit_once('.')
        .is_some_and(|(before, last)| {
            before.starts_with(char::is_alphanumeric)
                && last.chars().count() >= 2
                && (last.starts_with("xn--") || last.chars().all(char::is_alphabetic))
        })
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

    #[test]
    fn addresses_are_taken_out_whatever_their_spelling() {
        for (text, left) in [
            (
                "550 <Ann.Lee@Example.COM>: no such user",
                "550 <[redacted]>: no such user",
            ),
            (
                "to ann@xn--exmple-cua.org, bob+x@b.test",
                "to [redacted], [redacted]",
            ),
            (
                "GET /reset?to=ann%40example.com failed",
                "GET [redacted] failed",
            ),
            ("connection refused", "connection refused"),
            ("", ""),
        ] {
            assert_eq!(without_addresses(text), left);
            assert_eq!(without_addresses(left), left, "twice is once");
        }
    }

    /// Eighty-second review BW4.
    #[test]
    fn addresses_are_taken_out_in_the_usual_spellings() {
        for (text, left) in [
            (
                "GET /reset?to=ann%2540example.com failed",
                "GET [redacted] failed",
            ),
            ("to ann%25252540example.com.", "to [redacted]"),
            ("to ann%EF%BC%A0example.com", "to [redacted]"),
            (
                "to &lt;ann&#64;example.com&gt; now",
                "to &lt;[redacted]&gt; now",
            ),
            ("to ann&#x40;example.com", "to [redacted]"),
            ("to ann&#0064example.com", "to [redacted]"),
            ("to ann&amp;#64;example.com", "to [redacted]"),
            ("to ann&commat;example.com", "to [redacted]"),
            ("RCPT ann=40example.com refused", "RCPT [redacted] refused"),
            (
                "user \"ann lee\"@example.com unknown",
                "user [redacted] unknown",
            ),
            (
                r#"{"to":"\"ann lee\"@example.com"}"#,
                r#"{"to":"\[redacted]"}"#,
            ),
            (r#"{"to":"ann\u0040example.com"}"#, r#"{"to":"[redacted]"}"#),
            (r"to ann\\u0040example.com", "to [redacted]"),
            (
                r"to ann\x40example.com, ann\u{40}example.com",
                "to [redacted], [redacted]",
            ),
            ("to ann\u{ff20}example.com", "to [redacted]"),
            ("to ann\u{fe6b}example.com", "to [redacted]"),
            ("mail ann (at) example.com now", "mail [redacted] now"),
            ("mail ann[AT]example [dot] com now", "mail [redacted] now"),
            ("to sean.o'neill@example.com", "to [redacted]"),
            ("to='ann@example.com'", "to='[redacted]'"),
            (r#"{"a":"b","by":"@ann"}"#, r#"{"a":"b","by":"[redacted]"}"#),
        ] {
            assert_eq!(without_addresses(text), left, "{text}");
            assert_eq!(bound_error(text, None, false), left, "{text}");
            assert_eq!(without_addresses(left), left, "twice is once");
        }
    }

    #[test]
    fn ordinary_messages_stay_as_they_are() {
        for text in [
            "limit=400 retries=40 wait=40.5ms size=403.12",
            "100%25 of C:\\temp\\new\\users, 5% done & more &amp; so on",
            "called handler (at) the wrong time, see main.rs (at line 3)",
            "status of example.com: \"not found\" for 'a' and \"b\"",
            // What nothing tells from the line above; the documents say so.
            "550 mailbox ann.lee of example.com is full",
        ] {
            assert_eq!(without_addresses(text), text);
        }
    }

    #[test]
    fn addresses_are_taken_out_before_the_text_is_cut() {
        let long = format!("{} ann.lee@example.com", "x".repeat(MAX_ERROR_CHARS - 8));
        let kept = bound_error(&long, None, true);
        assert!(!kept.contains("ann"), "{kept}");
        assert_eq!(kept.chars().count(), MAX_ERROR_CHARS);
    }

    /// The address of a job that is not sensitive, in another letter case than its payload's; and
    /// a payload's string that holds an address, or a part of one, goes as a whole.
    #[test]
    fn addresses_and_payload_strings_go_together() {
        let payload = json!({ "to": "ann.lee@example.com" });
        assert_eq!(
            bound_error("550 ANN.LEE@EXAMPLE.COM unknown", Some(&payload), false),
            "550 [redacted] unknown"
        );
        let payload = json!({ "note": "pin abc for ann@example.com today", "at": "@example.org" });
        assert_eq!(
            bound_error(
                "said pin abc for ann@example.com today, bob@example.org",
                Some(&payload),
                false
            ),
            "said [redacted], [redacted]"
        );
    }

    /// Whoever writes the payload and the error chooses how long they are (eighty-second review
    /// BW11). What the end of what is read goes through is not left in half.
    #[test]
    fn a_long_error_costs_no_more_than_what_is_read_of_it() {
        let begun = std::time::Instant::now();
        let long = "a".repeat(4 << 20);
        let same = json!(vec!["aaaa"; MAX_SECRETS]);
        assert_eq!(bound_error(&long, Some(&same), true), REDACTED);
        let other: Vec<String> = (0..MAX_SECRETS).map(|n| "a".repeat(4 + n)).collect();
        assert_eq!(bound_error(&long, Some(&json!(other)), true), REDACTED);
        assert!(begun.elapsed().as_secs() < 20, "{:?}", begun.elapsed());

        // An address, and a payload's string, wherever the reading ends or the keeping does.
        let secret = "é ".repeat(MAX_SECRET_CHARS / 2);
        let payload = json!({ "note": secret });
        // One address as long as what stands before: little is left of it, so the end is seen.
        let gone = |length: usize| format!("{}@y.org ", "x".repeat(length - 7));
        for back in 0..40 {
            for end in [MOST_READ, MOST_READ - READ_AHEAD] {
                let before = gone(end - back);
                let text = format!("{before} ann.lee@example.com {}", "z ".repeat(9000));
                let left = bound_error(&text, None, false);
                assert!(
                    !left.contains("ann") && !left.contains("lee"),
                    "{end} {back}"
                );
                let text = format!("{before} {secret}{}", "z ".repeat(9000));
                assert!(!bound_error(&text, Some(&payload), false).contains('é'));
            }
        }
    }

    /// Text made to be decoded for ever, or searched through again and again, costs little, and
    /// hides nothing.
    #[test]
    fn hostile_text_has_a_bound() {
        let begun = std::time::Instant::now();
        let deep = format!("to ann%{}40example.com", "25".repeat(100_000));
        assert_eq!(without_addresses(&deep), "to [redacted]");
        for piece in [
            "%25", "&amp;", "\\", "\"@", "\\\"@ ", "a'a'", "=40", "=40a.", "(at)", "(at)   ",
            "[dot] ", "\"", "@", "&#", "%", "a\"@",
        ] {
            let text = piece.repeat(100_000);
            let left = without_addresses(&text);
            assert!(left.chars().count() <= MAX_ERROR_CHARS);
            assert!(!left.contains('@'), "{piece}");
        }
        assert!(begun.elapsed().as_secs() < 60, "{:?}", begun.elapsed());
    }

    /// The ways to write `name` at `domain` that are promised to be found.
    fn spelt(name: &str, domain: &str, how: usize) -> String {
        let signs = [
            "@",
            "%40",
            "%2540",
            "%252540",
            "&#64;",
            "&#064;",
            "&#x40;",
            "&commat;",
            "&amp;#64;",
            "=40",
            "\\u0040",
            "\\\\u0040",
            "\\x40",
            "\u{ff20}",
            "\u{fe6b}",
            "%EF%BC%A0",
            " (at) ",
            "(AT)",
            " [at] ",
            "%26%2364%3B",
        ];
        match signs.get(how % (signs.len() + 1)) {
            Some(sign) => format!("{name}{sign}{domain}"),
            None => format!("\"{name} {name}\"@{domain}"),
        }
    }

    proptest! {
        #[test]
        fn no_address_is_left_whatever_stands_beside_it(
            name in "zq[a-z0-9]{1,8}([.+_-][a-z0-9]{1,8})?",
            domain in "zq[a-z0-9]{1,8}(-[a-z0-9]{1,4})?\\.[a-z]{2,6}",
            how in 0_usize..1000,
            before in "[^zZ\\p{C}]{0,30}",
            after in "[^zZ\\p{C}]{0,30}",
            shout in any::<bool>(),
        ) {
            let mut address = spelt(&name, &domain, how);
            if shout && !address.contains('\\') {
                address = address.to_ascii_uppercase();
            }
            let text = format!("{before} {address} {after}");
            let left = without_addresses(&text);
            prop_assert!(!left.to_ascii_lowercase().contains("zq"), "{text} -> {left}");
            prop_assert_eq!(&without_addresses(&left), &left, "twice is once");
        }

        #[test]
        fn text_without_a_sign_is_not_touched(text in "[a-zA-Z0-9 .,:;'\"/_+()-]{0,80}") {
            prop_assume!(!text.to_ascii_lowercase().contains("(at)"));
            prop_assert_eq!(without_addresses(&text), text);
        }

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
