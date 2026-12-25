//! Forms of plugins that ask for secrets, which no page of the site draws: in the
//! administration, on public pages or in a piece.

use corlith_core::{Error, Identifier};
use serde_json::{Map, Value, json};

use super::documents::Shown;

/// Words that mark a form field as asking for a secret. A plugin page is third-party
/// content on the site's own origin: it must never be able to phish for credentials.
pub const SENSITIVE_WORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "passcode",
    "pass",
    "pwd",
    "secret",
    "token",
    "otp",
    "totp",
    "mfa",
    "2fa",
    "pin",
    "cvv",
    "cvc",
    "ssn",
    "credential",
    "credentials",
    "apikey",
    "csrf",
    "xsrf",
    "cookie",
    "iban",
    // The same in other languages a label may use.
    "passwort",
    "kennwort",
    "contraseña",
    "senha",
    "wachtwoord",
    "parola",
    "hasło",
    "пароль",
    "密码",
    "パスワード",
    "motdepasse",
];

/// The same of several words, which stand one after another in a name or text.
pub const SENSITIVE_PHRASES: &[&[&str]] = &[
    &["api", "key"],
    &["private", "key"],
    &["card", "number"],
    &["credit", "card"],
    &["security", "code"],
    &["mot", "de", "passe"],
];

/// A session is many things (of a conference, of a course). One is a secret where one of these
/// stands at most [`NEAR`] words away, before or after.
const SESSION_BESIDE: &[&[&str]] = &[
    &["cookie"],
    &["id"],
    &["key"],
    &["token"],
    &["code"],
    &["login"],
    &["log", "in"],
    &["signin"],
    &["sign", "in"],
];
const NEAR: usize = 3;

/// A field name or label as the check (and the page) sees it: compatibility-normalized
/// and case-folded (`corlith_auth::fold_identifier`), with invisible formatting
/// characters (zero-width spaces and joiners, soft hyphens, bidirectional marks) removed,
/// so `pa\u{200B}ssword` or a fullwidth `ï¼°ï¼¡ï¼³ï¼³ï¼·ï¼¯ï¼²ï¼¤` reads as `password`
/// (second review L1).
pub fn normalize_label(text: &str) -> String {
    let visible: String = text.chars().filter(|c| !is_ignorable(*c)).collect();
    corlith_auth::fold_identifier(&visible)
}

/// What Unicode has pages show nothing for (`Default_Ignorable_Code_Point`).
fn is_ignorable(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFF8}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// Whether a field `name` or `label` asks for a secret: any word of either, also in the
/// plural or with a number behind it, is one of
/// [`SENSITIVE_WORDS`], some in a row one of [`SENSITIVE_PHRASES`], or a session is one of a sign-in
/// ([`SESSION_BESIDE`]).
pub fn is_sensitive_field(name: &str, label: &str) -> bool {
    [name, label]
        .iter()
        .any(|text| !sensitive_words(text).is_empty())
}

/// The [`SENSITIVE_WORDS`] in `text`, the first words of its [`SENSITIVE_PHRASES`], and `session`.
fn sensitive_words(text: &str) -> Vec<&'static str> {
    let text = normalize_label(text);
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    // "pass word": all of a short text also with the spaces removed.
    let squeezed: String = words.concat();
    let is = |used: &str, word: &str| {
        let one = used.trim_end_matches(|c: char| c.is_ascii_digit());
        used == word || one == word || one.strip_suffix('s') == Some(word)
    };
    let single = SENSITIVE_WORDS
        .iter()
        .filter(|word| is(&squeezed, word) || words.iter().any(|used| is(used, word)))
        .copied();
    // Where `phrase` begins, each time it is there.
    let begins = |phrase: &'static [&'static str]| {
        let windows = words.windows(phrase.len()).enumerate();
        windows.filter_map(move |(at, used)| {
            let same = used.iter().zip(phrase).all(|(used, word)| is(used, word));
            same.then_some(at)
        })
    };
    let phrases = SENSITIVE_PHRASES
        .iter()
        .filter(|phrase| begins(phrase).next().is_some());
    // As far as from the nearest word of what stands beside it.
    let session = begins(&["session"]).any(|at| {
        SESSION_BESIDE.iter().any(|beside| {
            begins(beside).any(|from| from <= at + NEAR && at < from + beside.len() + NEAR)
        })
    });
    single
        .chain(phrases.filter_map(|phrase| phrase.first().copied()))
        .chain(session.then_some("session"))
        .collect()
}

/// Words that a label may well use for something else than what a visitor would type: how a
/// site's cookies are to be handled, or that one pays by credit card. A field that only offers choices is not asked by them.
const CHOSEN_FREELY: &[&str] = &["cookie", "session", "credit"];

/// Words that a description under a visible label may use of something else: which header an API key
/// goes in, say. (`api` stands for "API key".)
const DESCRIBED_FREELY: &[&str] = &["pass", "api"];
/// The same in the administration, where a plugin's settings may be about cookies. Visitors have
/// no reason to read of any in a form.
const DESCRIBED_TO_ADMINISTRATORS: &[&str] = &["cookie", "session", "token", "pass", "api"];

/// Whether the field `map` asks for a secret, by what it is and what is said of it in sight: its
/// `name`, `label`, `placeholder` and `description`. One that hides what is typed does whatever it
/// is called; a hidden one and a box to tick take nothing a visitor knows; a choice may speak of
/// [`CHOSEN_FREELY`], but not of a PIN, which could be picked digit by digit. What stands above or
/// between the fields of a form is free text, which no list of words can judge. Mirrored in
/// `frontend/src/lib/sensitive.ts`.
fn asks_for_secret(map: &Map<String, Value>, shown: Shown) -> bool {
    let Some(input) = map.get("input").and_then(Value::as_object) else {
        return false;
    };
    let free = match input.get("kind").and_then(Value::as_str).unwrap_or("") {
        "password" => return true,
        "hidden" | "checkbox" => return false,
        "select" | "radio" | "checkboxes" => CHOSEN_FREELY,
        _ => &[],
    };
    let hidden = map
        .get("layout")
        .and_then(|layout| layout.get("label_hidden"));
    // Without a label in sight the description is what says what goes in.
    let described = if hidden == Some(&Value::Bool(true)) {
        &[]
    } else if shown == Shown::InAdministration {
        DESCRIBED_TO_ADMINISTRATORS
    } else {
        DESCRIBED_FREELY
    };
    ["name", "label", "placeholder", "description"]
        .iter()
        .any(|key| {
            let text = map.get(*key).and_then(Value::as_str).unwrap_or("");
            sensitive_words(text).into_iter().any(|word| {
                !free.contains(&word) && !(*key == "description" && described.contains(&word))
            })
        })
}

/// The names of the fields in `value` that ask for a secret, wherever they are: in a form, or in
/// the groups of a `repeat` input.
fn asking(value: &Value, shown: Shown) -> Vec<String> {
    let (mut found, mut waiting) = (Vec::new(), vec![value]);
    while let Some(value) = waiting.pop() {
        match value {
            Value::Object(map) => {
                if asks_for_secret(map, shown) {
                    let name = map.get("name").and_then(Value::as_str);
                    found.push(name.unwrap_or_default().to_owned());
                }
                waiting.extend(map.values());
            }
            Value::Array(items) => waiting.extend(items),
            _ => {}
        }
    }
    found
}

/// The key of a form that is not shown, in place of all it had.
pub const WITHHELD: &str = "withheld";

/// Take every form that asks for a secret out of a UI document, whatever else the page shows: the
/// frontend says in its place that it was not shown. What asks for one outside a form, where no
/// document has fields, is an error.
pub fn withhold_forms(id: &Identifier, document: &mut Value, shown: Shown) -> Result<(), Error> {
    let mut waiting = vec![&mut *document];
    while let Some(value) = waiting.pop() {
        if value.get("type").and_then(Value::as_str) == Some("form") {
            let fields = asking(value, shown);
            if !fields.is_empty() {
                tracing::warn!(plugin = %id, ?fields, "a form of a plugin asks for secrets; not shown");
                *value = json!({ "type": "form", WITHHELD: true });
            }
            continue;
        }
        match value {
            Value::Object(map) => waiting.extend(map.values_mut()),
            Value::Array(items) => waiting.extend(items),
            _ => {}
        }
    }
    let left = asking(document, shown);
    if left.is_empty() {
        return Ok(());
    }
    Err(Error::plugin(format!(
        "plugin `{id}` asks for secrets outside a form ({})",
        left.join(", ")
    )))
}

/// Refuse a document that asks visitors for what only the administration may: to pick an account,
/// or to sign the site in at a service.
pub(super) fn check_for_visitors(id: &Identifier, document: &Value) -> Result<(), Error> {
    let mut waiting = vec![document];
    while let Some(value) = waiting.pop() {
        match value {
            Value::Object(map) => {
                let kind = map.get("input").and_then(|input| input.get("kind"));
                if let Some(kind @ ("account" | "connection")) = kind.and_then(Value::as_str) {
                    return Err(Error::plugin(format!(
                        "plugin `{id}` asks visitors for `{kind}`, which only a page of the \
                         administration may"
                    )));
                }
                waiting.extend(map.values());
            }
            Value::Array(items) => waiting.extend(items),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
    Ok(())
}
