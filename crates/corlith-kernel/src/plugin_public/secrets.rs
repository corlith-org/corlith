//! Forms of plugins that ask for secrets, which no page of the site draws: in the
//! administration, on public pages or in a piece.

use corlith_core::{Error, Identifier};
use serde_json::Value;

/// Words that mark a form field as asking for a secret. A plugin page is third-party
/// content on the site's own origin: it must never be able to phish for credentials.
pub const SENSITIVE_WORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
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
    "api_key",
    "private_key",
    "csrf",
    "xsrf",
    "session",
    "cookie",
    "card_number",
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

/// A field name or label as the check (and the page) sees it: compatibility-normalized
/// and case-folded (`corlith_auth::fold_identifier`), with invisible formatting
/// characters (zero-width spaces and joiners, soft hyphens, bidirectional marks) removed,
/// so `pa\u{200B}ssword` or a fullwidth `ï¼°ï¼¡ï¼³ï¼³ï¼·ï¼¯ï¼²ï¼¤` reads as `password`
/// (second review L1).
pub fn normalize_label(text: &str) -> String {
    let visible: String = text
        .chars()
        .filter(|c| {
            !matches!(
                *c,
                '\u{00AD}'
                    | '\u{034F}'
                    | '\u{061C}'
                    | '\u{180E}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{2064}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{FEFF}'
            )
        })
        .collect();
    corlith_auth::fold_identifier(&visible)
}

/// Whether a field `name` or `label` asks for a secret (see [`SENSITIVE_WORDS`]):
/// any `_`-separated part of the name, or any word of the label, compared case-insensitively,
/// plus `api_key`/`private_key`/`card_number` as whole names.
pub fn is_sensitive_field(name: &str, label: &str) -> bool {
    let name = normalize_label(name);
    let label = normalize_label(label);
    // "mot de passe", "pass word": also compared with the spaces removed.
    let squeezed: String = label.split_whitespace().collect();
    if SENSITIVE_WORDS.contains(&squeezed.as_str()) {
        return true;
    }
    let words = name
        .split('_')
        .map(str::to_owned)
        .chain(std::iter::once(name.clone()))
        .chain(
            label
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .map(str::to_owned),
        );
    let label_joined = label.split_whitespace().collect::<Vec<_>>().join("_");
    words
        .chain(std::iter::once(label_joined))
        .any(|word| SENSITIVE_WORDS.contains(&word.as_str()))
}

/// Refuse a UI document whose forms ask for anything secret (by field name or label).
pub fn check_document(id: &Identifier, document: &Value) -> Result<(), Error> {
    fn walk(node: &Value, found: &mut Vec<String>) {
        match node {
            Value::Object(map) => {
                // A field, wherever it is: of a form, or of the groups of a `repeat` input.
                if let Some(input) = map.get("input").filter(|input| input.is_object()) {
                    let text = |key: &str| map.get(key).and_then(Value::as_str).unwrap_or("");
                    let kind = input.get("kind").and_then(Value::as_str).unwrap_or("");
                    // Hidden fields are not typed by the visitor: they collect nothing.
                    if kind == "password"
                        || (kind != "hidden" && is_sensitive_field(text("name"), text("label")))
                    {
                        found.push(text("name").to_owned());
                    }
                }
                map.values().for_each(|value| walk(value, found));
            }
            Value::Array(items) => items.iter().for_each(|item| walk(item, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk(document, &mut found);
    if found.is_empty() {
        return Ok(());
    }
    tracing::warn!(plugin = %id, fields = ?found, "plugin page asks for secrets; refused");
    Err(Error::plugin(format!(
        "plugin `{id}` returned a form asking for secrets ({}); plugin pages may not ask for \
         passwords, tokens or payment details",
        found.join(", ")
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
