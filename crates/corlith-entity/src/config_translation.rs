//! Configuration translation: the human-readable text of a configuration document in another
//! language, without a second copy of the document.
//!
//! * **Schemas mark what is translatable.** [`ConfigSchema::translatable`] lists, for one
//!   document, its translatable text members ([`TranslatableText`]): a stable key independent of
//!   array order (`fields.body.label`, keyed by machine names, never indexes), where the text
//!   is in the document (a JSON pointer), its bound and its kind (one line, several lines, or a
//!   formatted text whose `value` alone is translated). Only text the original has is marked.
//! * **An overlay is a configuration document** of its own,
//!   `config_translation.<language key>.<original name>` ([`overlay_document`]), shaped
//!   `{ "texts": { key: text } }` ([`Overlay`]), exported and imported with the rest of the
//!   configuration. [`overlay_problems`] is the one check of an overlay against its original
//!   (only marked keys, bounded, no control, bidirectional-override or invisible formatting
//!   characters); [`shape_problems`] what can be checked of an overlay alone.
//! * **It is applied at read time by one function**, [`apply`]: overlay text is written only at
//!   the locations the original's schema marks, only over string members (or the `value` of a
//!   formatted member, its format kept), and nothing is ever added or removed. Text that fails
//!   its check (stored directly, bypassing the checks) is ignored. Every localized read
//!   ([`ConfigStore::get_in`], [`ConfigStore::list_in`], [`ConfigStore::localize`]) goes through
//!   it.

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Result, ValidationErrors, msg};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::sqlx::types::Json;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{ConfigStore, SubtypeRename, validate_config_name};

/// The name prefix of overlay documents.
pub const OVERLAY_PREFIX: &str = "config_translation.";
/// Most texts one overlay may hold.
pub const MAX_OVERLAY_TEXTS: usize = 2_000;
/// Longest key of an overlay text, in bytes.
pub const MAX_OVERLAY_KEY_BYTES: usize = 256;
/// Longest text an overlay may hold whatever the member's own bound, in characters.
pub const MAX_OVERLAY_TEXT_CHARS: usize = 20_000;

/// What kind of text a translatable member is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextKind {
    /// One line of plain text.
    Line,
    /// Plain text that may hold line breaks.
    Lines,
    /// A formatted text (`{ "value": …, "format": … }`): its `value` is translated and goes
    /// through the original's format; the format is never changed.
    Formatted,
}

/// One translatable text member of a configuration document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslatableText {
    /// Stable key (`fields.body.label`): machine names, never array indexes.
    pub key: String,
    /// Where the text is in the document (a JSON pointer, RFC 6901).
    pub pointer: String,
    /// Most characters a translation may have.
    pub max_chars: usize,
    pub kind: TextKind,
}

impl TranslatableText {
    /// The original's text of this member in `data` (a formatted member's `value`).
    pub fn original<'a>(&self, data: &'a Value) -> Option<&'a str> {
        let target = data.pointer(&self.pointer)?;
        match self.kind {
            TextKind::Line | TextKind::Lines => target.as_str(),
            TextKind::Formatted => target.get("value")?.as_str(),
        }
    }

    /// A formatted member's format in `data`.
    pub fn format<'a>(&self, data: &'a Value) -> Option<&'a str> {
        match self.kind {
            TextKind::Formatted => data.pointer(&self.pointer)?.get("format")?.as_str(),
            TextKind::Line | TextKind::Lines => None,
        }
    }
}

/// A JSON pointer of `segments` (each escaped as RFC 6901 requires).
pub fn pointer<S: AsRef<str>>(segments: &[S]) -> String {
    segments
        .iter()
        .map(|segment| {
            format!(
                "/{}",
                segment.as_ref().replace('~', "~0").replace('/', "~1")
            )
        })
        .collect()
}

/// Collects the translatable members of one document: a member is added only where the
/// document holds text of its kind that is not empty (only text the original has is
/// translatable).
#[derive(Debug)]
pub struct Members<'a> {
    data: &'a Value,
    found: Vec<TranslatableText>,
}

impl<'a> Members<'a> {
    pub fn new(data: &'a Value) -> Self {
        Self {
            data,
            found: Vec::new(),
        }
    }

    fn add(&mut self, key: String, pointer: String, max_chars: usize, kind: TextKind) {
        let member = TranslatableText {
            key,
            pointer,
            max_chars,
            kind,
        };
        let holds_text = member
            .original(self.data)
            .is_some_and(|text| !text.trim().is_empty());
        let formatted = kind != TextKind::Formatted || member.format(self.data).is_some();
        if holds_text && formatted {
            self.found.push(member);
        }
    }

    /// One line of plain text at `pointer`.
    pub fn line(&mut self, key: impl Into<String>, pointer: String, max_chars: usize) {
        self.add(key.into(), pointer, max_chars, TextKind::Line);
    }

    /// Plain text with line breaks at `pointer`.
    pub fn lines(&mut self, key: impl Into<String>, pointer: String, max_chars: usize) {
        self.add(key.into(), pointer, max_chars, TextKind::Lines);
    }

    /// A formatted text (`{ value, format }`) at `pointer`.
    pub fn formatted(&mut self, key: impl Into<String>, pointer: String, max_chars: usize) {
        self.add(key.into(), pointer, max_chars, TextKind::Formatted);
    }

    /// The items of the array `array` (a pointer) that have a string `name_key`, with their
    /// index and name, in document order.
    pub fn named(&self, array: &str, name_key: &str) -> Vec<(usize, String)> {
        self.data
            .pointer(array)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| {
                        Some((index, item.get(name_key)?.as_str()?.to_owned()))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn finish(self) -> Vec<TranslatableText> {
        self.found
    }
}

/// The overlay of one document in one language: key → its text in that language.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    #[serde(default)]
    pub texts: BTreeMap<String, String>,
    /// Key → the original each text translated, as it was when the translation was saved. A text
    /// whose original has changed since (another text, another format, or a successor that took
    /// the same key) is not applied: a translation applies only to the text it translated
    /// (seventeenth review H7, H12). A text with no recorded original (an overlay written before
    /// originals were recorded) applies as before.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub of: BTreeMap<String, Original>,
}

/// The original a translation was made from: its text, and a formatted member's format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Original {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

impl Original {
    /// Member `member`'s original in `data`, if it holds one.
    pub fn of(member: &TranslatableText, data: &Value) -> Option<Self> {
        Some(Self {
            text: member.original(data)?.to_owned(),
            format: member.format(data).map(str::to_owned),
        })
    }
}

impl Overlay {
    /// `texts` recorded as translations of `members`' originals in `data` (keys no member has
    /// get no record).
    pub fn recorded(
        texts: BTreeMap<String, String>,
        members: &[TranslatableText],
        data: &Value,
    ) -> Self {
        let of = members
            .iter()
            .filter(|member| texts.contains_key(&member.key))
            .filter_map(|member| Some((member.key.clone(), Original::of(member, data)?)))
            .collect();
        Self { texts, of }
    }
}

/// The key of language `code` in document names and permissions (`pt-br` → `pt_br`).
pub fn language_key(code: &str) -> String {
    code.replace('-', "_")
}

/// The overlay document of `original` in language `code`.
pub fn overlay_document(code: &str, original: &str) -> String {
    format!("{OVERLAY_PREFIX}{}.{original}", language_key(code))
}

/// `(language key, original name)` of overlay document `name`.
pub fn overlay_target(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix(OVERLAY_PREFIX)?;
    let (key, original) = rest.split_once('.')?;
    (!key.is_empty() && !original.is_empty() && !original.starts_with(OVERLAY_PREFIX))
        .then_some((key, original))
}

/// Whether `c` may not be in a text of `kind`: controls (line breaks only in several lines
/// or formatted text), bidirectional embeddings, overrides and isolates, and invisible
/// formatting characters — the interface catalogues' own rule
/// (`corlith_i18n::catalogue::forbidden_char`).
fn forbidden(c: char, kind: TextKind) -> bool {
    corlith_i18n::catalogue::forbidden_char(c) || (kind == TextKind::Line && c == '\n')
}

/// Why `text` cannot translate a member of `kind` bounded by `max_chars`, if it cannot.
pub fn text_problem(text: &str, kind: TextKind, max_chars: usize) -> Option<corlith_core::Text> {
    if text.trim().is_empty() {
        return Some(msg!("config-translation-empty").into());
    }
    if text.chars().count() > max_chars.min(MAX_OVERLAY_TEXT_CHARS) {
        return Some(msg!("config-translation-too-long", limit = max_chars).into());
    }
    if let Some(bad) = text.chars().find(|c| forbidden(*c, kind)) {
        return Some(
            msg!(
                "config-translation-hidden-character",
                code = format!("U+{:04X}", u32::from(bad))
            )
            .into(),
        );
    }
    None
}

/// What can be checked of overlay document `name` alone: its name, its exact shape, and its
/// texts' bounds and characters (keys `""`, `texts`, `texts.<key>`). Whether its keys are
/// the original's is [`overlay_problems`]'s.
pub fn shape_problems(name: &str, data: &Value) -> ValidationErrors {
    let overlay = match parse_named(name, data) {
        Ok(overlay) => overlay,
        Err(errors) => return errors,
    };
    let mut errors = ValidationErrors::new();
    if overlay.texts.len() > MAX_OVERLAY_TEXTS {
        errors.add(
            "texts",
            msg!("config-translation-too-many", limit = MAX_OVERLAY_TEXTS),
        );
    }
    for (key, original) in &overlay.of {
        if !overlay.texts.contains_key(key)
            || original.text.chars().count() > MAX_OVERLAY_TEXT_CHARS
            || original
                .format
                .as_ref()
                .is_some_and(|format| format.len() > MAX_OVERLAY_KEY_BYTES)
        {
            errors.add(
                "of",
                msg!("config-translation-unknown-key", key = key.clone()),
            );
        }
    }
    for (key, text) in &overlay.texts {
        if key.is_empty() || key.len() > MAX_OVERLAY_KEY_BYTES {
            errors.add(
                "texts",
                msg!("config-translation-unknown-key", key = key.clone()),
            );
            continue;
        }
        // Several lines is the widest plain kind: the member's own kind is checked against
        // the original.
        if let Some(problem) = text_problem(text, TextKind::Lines, MAX_OVERLAY_TEXT_CHARS) {
            errors.add(format!("texts.{key}"), problem);
        }
    }
    errors
}

/// Overlay document `name` holding `data`, parsed: refused (key `""`) when the name is not an
/// overlay's or the data is not exactly `{ texts }`.
fn parse_named(name: &str, data: &Value) -> Result<Overlay, ValidationErrors> {
    let mut errors = ValidationErrors::new();
    let named = overlay_target(name).filter(|(key, original)| {
        corlith_core::MachineName::new(*key).is_ok() && validate_config_name(original).is_ok()
    });
    if named.is_none() {
        errors.add("", msg!("config-unknown-document"));
        return Err(errors);
    }
    serde_json::from_value::<Overlay>(data.clone()).map_err(|error| {
        errors.add(
            "",
            msg!("config-translation-malformed", problem = error.to_string()),
        );
        errors
    })
}

/// Problems of `overlay` as a translation of a document whose translatable members are
/// `members` (keys `texts`, `texts.<key>`): every key must be a member's, each text fit for
/// its member (kind and bound).
pub fn overlay_problems(members: &[TranslatableText], overlay: &Overlay) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    if overlay.texts.len() > MAX_OVERLAY_TEXTS {
        errors.add(
            "texts",
            msg!("config-translation-too-many", limit = MAX_OVERLAY_TEXTS),
        );
    }
    let by_key: BTreeMap<&str, &TranslatableText> = members
        .iter()
        .map(|member| (member.key.as_str(), member))
        .collect();
    for (key, text) in &overlay.texts {
        match by_key.get(key.as_str()) {
            None => {
                errors.add(
                    format!("texts.{key}"),
                    msg!("config-translation-unknown-key", key = key.clone()),
                );
            }
            Some(member) => {
                if let Some(problem) = text_problem(text, member.kind, member.max_chars) {
                    errors.add(format!("texts.{key}"), problem);
                }
            }
        }
    }
    errors
}

/// `members` without the keys that occur more than once (two members under one key would make
/// the key ambiguous: neither is translatable).
pub(crate) fn unambiguous(members: Vec<TranslatableText>) -> Vec<TranslatableText> {
    let mut seen = BTreeSet::new();
    let mut twice = BTreeSet::new();
    for member in &members {
        if !seen.insert(member.key.clone()) {
            twice.insert(member.key.clone());
        }
    }
    members
        .into_iter()
        .filter(|member| !twice.contains(&member.key))
        .collect()
}

/// **The one application of an overlay**: write `overlay`'s text into `data` at the locations
/// `members` mark — over a string member, or over the `value` of a formatted member (its format
/// kept) — nothing else. Nothing is added or removed; a key no member has, a member whose
/// location holds no text of its kind, and a text that fails its member's check are ignored.
/// Returns how many texts were applied.
pub fn apply(members: &[TranslatableText], data: &mut Value, overlay: &Overlay) -> usize {
    let mut applied = 0;
    for member in members {
        let Some(text) = overlay.texts.get(&member.key) else {
            continue;
        };
        if let Some(recorded) = overlay.of.get(&member.key)
            && Original::of(member, data).as_ref() != Some(recorded)
        {
            tracing::debug!(key = %member.key, "an overlay text translates another original; the original is shown");
            continue;
        }
        if text_problem(text, member.kind, member.max_chars).is_some() {
            tracing::debug!(key = %member.key, "an overlay text fails its check; the original is shown");
            continue;
        }
        let Some(target) = data.pointer_mut(&member.pointer) else {
            continue;
        };
        let slot = match member.kind {
            TextKind::Line | TextKind::Lines => Some(target),
            TextKind::Formatted => match target {
                Value::Object(map) if map.get("format").is_some_and(Value::is_string) => {
                    map.get_mut("value")
                }
                _ => None,
            },
        };
        if let Some(slot @ Value::String(_)) = slot {
            *slot = Value::String(text.clone());
            applied += 1;
        }
    }
    applied
}

/// The schema of overlay documents (`config_translation.*`), registered on every store: what
/// can be checked of an overlay alone ([`shape_problems`]). Its keys are checked against the
/// original as it will be stored by [`ConfigStore::overlay_problems`] (on save and on import).
#[derive(Debug, Clone, Copy, Default)]
pub struct OverlaySchema;

impl crate::ConfigSchema for OverlaySchema {
    fn prefix(&self) -> &str {
        OVERLAY_PREFIX
    }

    /// Overlays move with the documents they translate, which the store knows only after
    /// every schema has answered (`ConfigStore::carry_overlays`).
    fn rename_subtype(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &SubtypeRename,
    ) -> Option<(String, Value)> {
        None
    }

    /// An overlay is itself a translation: nothing in it is translated again.
    fn translatable(&self, _name: &str, _data: &Value) -> Vec<TranslatableText> {
        Vec::new()
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        shape_problems(name, data)
    }
}

/// `SELECT name, data FROM config WHERE name IN (?, ?)`.
fn select_pair(original: &str, overlay: &str) -> corlith_db::sea_query::SelectStatement {
    Query::select()
        .columns(["name", "data"])
        .from("config")
        .and_where(Expr::col("name").is_in([original, overlay]))
        .to_owned()
}

/// `data` parsed as an overlay (none, logged, when it is malformed).
fn parse_overlay(name: &str, data: Value) -> Option<Overlay> {
    match serde_json::from_value(data) {
        Ok(overlay) => Some(overlay),
        Err(error) => {
            tracing::warn!(%error, document = name, "a stored overlay is malformed; ignored");
            None
        }
    }
}

impl ConfigStore {
    /// The translatable members of `data` as document `name`, from every schema governing it
    /// (none for an overlay; keys that occur twice are dropped).
    pub fn translatable(&self, name: &str, data: &Value) -> Vec<TranslatableText> {
        if name.starts_with(OVERLAY_PREFIX) {
            return Vec::new();
        }
        let members = self
            .schemas_for(name)
            .iter()
            .flat_map(|schema| schema.translatable(name, data))
            .collect();
        unambiguous(members)
    }

    /// `data` (document `name`) with `overlay` applied ([`apply`], at the members the
    /// document's schemas mark).
    pub fn localize(&self, name: &str, data: &mut Value, overlay: &Overlay) {
        if overlay.texts.is_empty() {
            return;
        }
        let members = self.translatable(name, data);
        apply(&members, data, overlay);
    }

    /// Problems of overlay document `name` holding `data`, against `original` (the document it
    /// translates, as it is or will be stored): its shape ([`shape_problems`]), an original that
    /// exists, and every key and text against the original's members ([`overlay_problems`]).
    pub fn overlay_problems(
        &self,
        name: &str,
        data: &Value,
        original: Option<&Value>,
    ) -> ValidationErrors {
        // Its name and shape; then every key and text against the original's members (which
        // checks each text's characters and bound for its member's own kind).
        let overlay = match parse_named(name, data) {
            Ok(overlay) => overlay,
            Err(errors) => return errors,
        };
        let (Some((_, original_name)), Some(original)) = (overlay_target(name), original) else {
            let mut errors = ValidationErrors::new();
            errors.add("", msg!("config-translation-no-original"));
            return errors;
        };
        let members = self.translatable(original_name, original);
        overlay_problems(&members, &overlay)
    }

    /// Document `name` in language `code` (`None`: as stored): its overlay in that language
    /// applied ([`localize`](Self::localize)). One query reads both. For readers that
    /// **display** configuration text; readers that edit configuration or decide behaviour read
    /// [`get`](Self::get).
    pub async fn get_in(&self, name: &str, code: Option<&str>) -> Result<Option<Value>> {
        let Some(code) = code else {
            return self.get(name).await;
        };
        validate_config_name(name)?;
        let overlay_name = overlay_document(code, name);
        let rows: Vec<(String, Json<Value>)> = self
            .db()
            .fetch_all(&select_pair(name, &overlay_name))
            .await?;
        let mut original = None;
        let mut overlay = None;
        for (found, data) in rows {
            if found == name {
                original = Some(data.0);
            } else if found == overlay_name {
                overlay = parse_overlay(&found, data.0);
            }
        }
        Ok(original.map(|mut data| {
            if let Some(overlay) = &overlay {
                self.localize(name, &mut data, overlay);
            }
            data
        }))
    }

    /// [`get_in`](Self::get_in) read as `T`.
    pub async fn get_as_in<T: serde::de::DeserializeOwned>(
        &self,
        name: &str,
        code: Option<&str>,
    ) -> Result<Option<T>> {
        self.get_in(name, code)
            .await?
            .map(|data| {
                serde_json::from_value(data).map_err(|error| {
                    corlith_core::Error::config(format!("config `{name}` is malformed: {error}"))
                })
            })
            .transpose()
    }

    /// Every document whose name starts with `prefix`, in language `code` (`None`: as stored),
    /// each with its overlay applied.
    pub async fn list_in(
        &self,
        prefix: &str,
        code: Option<&str>,
    ) -> Result<BTreeMap<String, Value>> {
        let mut documents = self.list(prefix).await?;
        let Some(code) = code else {
            return Ok(documents);
        };
        let overlay_prefix = overlay_document(code, prefix);
        let key_prefix = overlay_document(code, "");
        for (name, data) in self.list(&overlay_prefix).await? {
            let Some(original) = name.strip_prefix(&key_prefix) else {
                continue;
            };
            if let (Some(document), Some(overlay)) =
                (documents.get_mut(original), parse_overlay(&name, data))
            {
                self.localize(original, document, &overlay);
            }
        }
        Ok(documents)
    }

    /// Inside a subtype rename, after every schema rewrote its documents (`rewritten`, by their
    /// old names): move each overlay to the name of the document it translates — the new name
    /// of a rewritten document, or the original's name with the subtype renamed in it (a
    /// subtype's own document, moved by the subtype store) — and give its texts the keys the
    /// rewritten document has for the same locations ([`remap_keys`]). Returns the overlays
    /// written.
    pub(crate) async fn carry_overlays(
        &self,
        rename: &SubtypeRename,
        rewritten: &BTreeMap<String, Rewritten>,
    ) -> Result<Vec<String>> {
        let mut written = Vec::new();
        let target_of = |original: &str| match rewritten.get(original) {
            Some(rewrite) => rewrite.name.clone(),
            None => rename
                .in_name(original)
                .unwrap_or_else(|| original.to_owned()),
        };
        let overlays = self.list(OVERLAY_PREFIX).await?;
        // The renamed subtype's new name was nobody's (a rename onto an existing subtype is
        // refused), so no document named with it existed: an overlay of one is an orphan its
        // original left behind (written before overlays went with their originals), and is
        // deleted rather than adopted by the document that moves there (nineteenth review K2).
        let mut orphans = BTreeSet::new();
        for name in overlays.keys() {
            if let Some((_, original)) = overlay_target(name)
                && target_of(original) == original
                && rename.names_new(original)
            {
                self.delete(name).await?;
                orphans.insert(name.clone());
            }
        }
        for (name, data) in overlays {
            if orphans.contains(&name) {
                continue;
            }
            let Some((key, original)) = overlay_target(&name) else {
                continue;
            };
            let moved = rewritten.get(original);
            let target = target_of(original);
            let mut carried = data.clone();
            if let Some(rewrite) = moved
                && let Some(overlay) = parse_overlay(&name, data.clone())
            {
                let before = self.translatable(original, &rewrite.before);
                let after = self.translatable(&rewrite.name, &rewrite.after);
                let texts = remap_keys(&before, &after, &overlay.texts);
                let of = remap_keys(&before, &after, &overlay.of);
                carried = serde_json::to_value(Overlay { texts, of })
                    .map_err(corlith_core::Error::internal)?;
            }
            let carried_name = format!("{OVERLAY_PREFIX}{key}.{target}");
            if carried_name == name && carried == data {
                continue;
            }
            self.set(&carried_name, &carried).await?;
            if carried_name != name {
                self.delete(&name).await?;
            }
            written.push(carried_name);
        }
        Ok(written)
    }
}

/// A document a subtype rename rewrote: its new name, and its value before and after.
#[derive(Debug, Clone)]
pub(crate) struct Rewritten {
    pub name: String,
    pub before: Value,
    pub after: Value,
}

/// `texts` (keyed by the members of `before`) keyed by the members of `after` at the same
/// locations: a key whose member moved to another key follows it; any other key is kept.
pub(crate) fn remap_keys<T: Clone>(
    before: &[TranslatableText],
    after: &[TranslatableText],
    texts: &BTreeMap<String, T>,
) -> BTreeMap<String, T> {
    let pointers: BTreeMap<&str, &str> = before
        .iter()
        .map(|member| (member.key.as_str(), member.pointer.as_str()))
        .collect();
    let keys: BTreeMap<&str, &str> = after
        .iter()
        .map(|member| (member.pointer.as_str(), member.key.as_str()))
        .collect();
    texts
        .iter()
        .map(|(key, text)| {
            let carried = pointers
                .get(key.as_str())
                .and_then(|pointer| keys.get(pointer))
                .map_or_else(|| key.clone(), |key| (*key).to_owned());
            (carried, text.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn members(data: &Value) -> Vec<TranslatableText> {
        let mut found = Members::new(data);
        found.line("label", pointer(&["label"]), 20);
        for (index, name) in found.named("/fields", "name") {
            found.line(
                format!("fields.{name}.label"),
                pointer(&["fields", &index.to_string(), "label"]),
                20,
            );
        }
        found.lines("text", pointer(&["text"]), 100);
        found.formatted("body", pointer(&["body"]), 100);
        found.finish()
    }

    fn document() -> Value {
        json!({
            "label": "Article",
            "path": "/news",
            "fields": [
                { "name": "body", "label": "Body", "type": "long_text" },
                { "name": "tags", "label": "", "type": "list" }
            ],
            "text": "Hello",
            "body": { "value": "<p>Hi</p>", "format": "basic" }
        })
    }

    fn overlay(texts: &[(&str, &str)]) -> Overlay {
        Overlay {
            texts: texts
                .iter()
                .map(|(key, text)| ((*key).to_owned(), (*text).to_owned()))
                .collect(),
            of: BTreeMap::new(),
        }
    }

    #[test]
    fn members_are_keyed_by_name_and_only_where_there_is_text() {
        let data = document();
        let keys: Vec<String> = members(&data).into_iter().map(|m| m.key).collect();
        assert_eq!(keys, ["label", "fields.body.label", "text", "body"]);
        assert_eq!(pointer(&["a/b", "c~d"]), "/a~1b/c~0d");
    }

    #[test]
    fn apply_writes_text_only_where_marked() {
        let mut data = document();
        let before = data.clone();
        let applied = apply(
            &members(&before),
            &mut data,
            &overlay(&[
                ("label", "Article (fr)"),
                ("fields.body.label", "Corps"),
                ("body", "<p>Salut</p>"),
                ("path", "/evil"),
                ("fields.tags.label", "Étiquettes"),
                ("fields.body.type", "json"),
            ]),
        );
        assert_eq!(applied, 3);
        assert_eq!(data["label"], "Article (fr)");
        assert_eq!(data["fields"][0]["label"], "Corps");
        assert_eq!(data["fields"][0]["type"], "long_text");
        assert_eq!(data["fields"][1]["label"], "");
        assert_eq!(data["path"], "/news");
        assert_eq!(
            data["body"],
            json!({ "value": "<p>Salut</p>", "format": "basic" })
        );
    }

    #[test]
    fn apply_ignores_text_that_fails_its_check() {
        let mut data = document();
        let marked = members(&data);
        apply(
            &marked,
            &mut data,
            &overlay(&[
                ("label", "Ar\u{202e}ticle"),
                ("fields.body.label", "Two\nlines"),
                ("text", "much too long ".repeat(20).as_str()),
            ]),
        );
        assert_eq!(data, document());
    }

    #[test]
    fn apply_never_replaces_anything_but_a_string() {
        let mut data = document();
        let marked = members(&data);
        data["label"] = json!({ "nested": true });
        data["body"] = json!({ "value": "x" });
        apply(
            &marked,
            &mut data,
            &overlay(&[("label", "A"), ("body", "B")]),
        );
        assert_eq!(data["label"], json!({ "nested": true }));
        assert_eq!(data["body"], json!({ "value": "x" }));
    }

    #[test]
    fn overlays_are_checked_against_the_members() {
        let marked = members(&document());
        assert!(overlay_problems(&marked, &overlay(&[("label", "Artikel")])).is_empty());
        for (key, text) in [
            ("path", "/x"),
            ("fields.body.type", "json"),
            ("label", "x\u{2066}y"),
            ("label", "two\nlines"),
            ("label", "x".repeat(21).as_str()),
            ("label", "   "),
        ] {
            let problems = overlay_problems(&marked, &overlay(&[(key, text)]));
            assert!(!problems.is_empty(), "{key}: {text:?}");
        }
        assert!(overlay_problems(&marked, &overlay(&[("text", "two\nlines")])).is_empty());
    }

    #[test]
    fn documents_and_shapes() {
        assert_eq!(
            overlay_document("pt-br", "menu.main"),
            "config_translation.pt_br.menu.main"
        );
        assert_eq!(
            overlay_target("config_translation.fr.menu.main"),
            Some(("fr", "menu.main"))
        );
        assert_eq!(overlay_target("config_translation.fr"), None);
        assert_eq!(
            overlay_target("config_translation.fr.config_translation.de.menu.main"),
            None
        );
        let good = json!({ "texts": { "label": "Menu" } });
        assert!(shape_problems("config_translation.fr.menu.main", &good).is_empty());
        for (name, data) in [
            ("config_translation.fr", good.clone()),
            ("config_translation.Fr.menu.main", good.clone()),
            (
                "config_translation.fr.menu.main",
                json!({ "texts": {}, "path": "/x" }),
            ),
            (
                "config_translation.fr.menu.main",
                json!({ "texts": { "label": 3 } }),
            ),
            (
                "config_translation.fr.menu.main",
                json!({ "texts": { "label": "a\u{202e}" } }),
            ),
            (
                "config_translation.fr.menu.main",
                json!({ "texts": { "": "a" } }),
            ),
        ] {
            assert!(!shape_problems(name, &data).is_empty(), "{name}: {data}");
        }
    }

    #[test]
    fn a_renamed_location_carries_its_text_to_its_new_key() {
        let before = json!({ "items": [{ "name": "old", "label": "Old" }], "label": "L" });
        let after = json!({ "items": [{ "name": "new", "label": "Old" }], "label": "L" });
        let marked = |data: &Value| {
            let mut found = Members::new(data);
            found.line("label", pointer(&["label"]), 20);
            for (index, name) in found.named("/items", "name") {
                found.line(
                    format!("items.{name}.label"),
                    pointer(&["items", &index.to_string(), "label"]),
                    20,
                );
            }
            found.finish()
        };
        let texts: BTreeMap<String, String> = [
            ("items.old.label", "Ancien"),
            ("label", "Étiquette"),
            ("stray", "x"),
        ]
        .into_iter()
        .map(|(key, text)| (key.to_owned(), text.to_owned()))
        .collect();
        let carried = remap_keys(&marked(&before), &marked(&after), &texts);
        let keys: Vec<&str> = carried.keys().map(String::as_str).collect();
        assert_eq!(keys, ["items.new.label", "label", "stray"]);
        assert_eq!(carried["items.new.label"], "Ancien");
    }

    #[test]
    fn a_subtype_is_renamed_in_document_names_as_whole_segments() {
        let rename = SubtypeRename {
            entity_type: corlith_core::MachineName::new("content").expect("name"),
            from: corlith_core::MachineName::new("news").expect("name"),
            to: corlith_core::MachineName::new("dispatch").expect("name"),
        };
        assert_eq!(
            rename.in_name("subtype.content.news").as_deref(),
            Some("subtype.content.dispatch")
        );
        assert_eq!(
            rename.in_name("display.content.news.full").as_deref(),
            Some("display.content.dispatch.full")
        );
        for unrelated in [
            "subtype.content.newsletter",
            "subtype.term.news",
            "listing.news",
            "content",
        ] {
            assert_eq!(rename.in_name(unrelated), None, "{unrelated}");
        }
    }

    #[test]
    fn ambiguous_keys_are_not_translatable() {
        let data = json!({ "a": "x", "b": "y" });
        let mut found = Members::new(&data);
        found.line("same", pointer(&["a"]), 10);
        found.line("same", pointer(&["b"]), 10);
        found.line("other", pointer(&["b"]), 10);
        let keys: Vec<String> = unambiguous(found.finish())
            .into_iter()
            .map(|m| m.key)
            .collect();
        assert_eq!(keys, ["other"]);
    }
}
