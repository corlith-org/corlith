//! Configuration translation on a running site: the human-readable text of configuration
//! (content type and field labels, menu link titles, listing titles and visitor labels,
//! placement headings and text pieces, stage and move labels, the site name, the section
//! labels and help texts of presentations and entry forms) shown in the request's language.
//!
//! * **Overlays** are configuration documents (`config_translation.<language key>.<original>`,
//!   `{ "texts": { key: text } }`; the mechanism is `corlith_entity::config_translation`):
//!   only the keys the original's schema marks, text only, never structure or behaviour.
//! * **Who** may write one: holders of the restricted per-language
//!   [`permission`] (`language.<key>.translate_configuration`), declared and retired with the
//!   language like its translate permission. [`save`] runs through the authority gate (audited
//!   [`TRANSLATION_UPDATE`]); an import needs the same permission per language
//!   (`crate::config_transfer`) and runs [`check_import`] against the originals as they will be
//!   stored. A formatted member's translation needs its format's permission too.
//! * **Reading**: [`ConfigTranslations::localized`] (and `ConfigStore::get_in` for uncached
//!   reads) applies the overlay of the language the task shows ([`shown_language`]) through the
//!   one `corlith_entity::config_translation::apply`. Readers that edit configuration or decide
//!   behaviour read the original; nothing that saves configuration reads a localized value.

use std::collections::BTreeMap;

use crate::boxed::Boxed;
use corlith_cache::{CacheBin, Computed, Tag};
use corlith_core::{Error, Result, ValidationErrors, msg};
use corlith_entity::config_translation::{OVERLAY_PREFIX, Original, Overlay, overlay_target};
use corlith_entity::{ConfigStore, TextKind, overlay_document, validate_config_name};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::context::AppContext;
use crate::governance::actions::{CONFIG_TRANSLATION_UNCLASSIFIED, translation_update};
use crate::governance::{Actor, Authority, Target as AuditTarget};

/// The last segment of the per-language permission (`language.<key>.translate_configuration`).
pub const PERMISSION_SUFFIX: &str = "translate_configuration";
/// Every [`permission`] starts with this…
pub const PERMISSION_START: &str = "language.";
/// …and ends with this.
pub const PERMISSION_END: &str = ".translate_configuration";
/// The audit action of a change of an overlay of a document whose records every auditor reads;
/// the overlay of a menu or of the placements is recorded under the action of their readers
/// ([`crate::governance::actions::translation_update`]).
pub const TRANSLATION_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::CONFIG_TRANSLATION_UPDATE;

/// Who may translate configuration into `code`: `language.<key>.translate_configuration`.
pub fn permission(code: &str) -> String {
    format!(
        "{}.{}.{PERMISSION_SUFFIX}",
        super::PERMISSION_PREFIX,
        super::code::key(code)
    )
}

/// The language key (`pt_br`) a [`permission`] names, if `permission` is one.
pub fn permission_key(permission: &str) -> Option<&str> {
    permission
        .strip_prefix(super::PERMISSION_PREFIX)?
        .strip_prefix('.')?
        .strip_suffix(PERMISSION_SUFFIX)?
        .strip_suffix('.')
        .filter(|key| !key.is_empty() && !key.contains('.'))
}

/// The permission an overlay document needs (`None` for a name that is not an overlay's).
pub fn document_permission(name: &str) -> Option<String> {
    let (key, _) = overlay_target(name)?;
    Some(format!(
        "{}.{key}.{PERMISSION_SUFFIX}",
        super::PERMISSION_PREFIX
    ))
}

/// The language configuration is shown in by the task (the request's language; none outside
/// a request, where configuration is read as stored).
pub fn shown_language() -> Option<String> {
    super::translation::current().map(|language| language.code)
}

/// The overlays of the site, read through the kernel's cache.
#[derive(Debug, Clone)]
pub struct ConfigTranslations {
    config: ConfigStore,
    bin: CacheBin,
}

impl ConfigTranslations {
    pub(crate) fn new(config: ConfigStore, bin: CacheBin) -> Self {
        Self { config, bin }
    }

    async fn load(&self, document: &str) -> Result<Overlay> {
        Ok(match self.config.get(document).await? {
            Some(value) => serde_json::from_value(value).unwrap_or_else(|error| {
                tracing::warn!(%error, document, "a stored overlay is malformed; ignored");
                Overlay::default()
            }),
            None => Overlay::default(),
        })
    }

    /// The overlay of `original` in `code` (empty when there is none), cached until it changes
    /// (tagged with its document and the authority tag: every overlay change and every import
    /// passes the gate, which moves that tag in its transaction). Empty for the site language
    /// and for a language the site does not have: configuration is written in the one, and the
    /// other's translators were retired with it (seventeenth review H11).
    ///
    /// Boxed ([`corlith_core::boxed`]), in one function: a check follows its callers by its name.
    pub fn overlay<'a>(&'a self, code: &'a str, original: &'a str) -> Boxed<'a, Result<Overlay>> {
        Box::pin(async move {
            if !super::LanguageService::cached(&self.config, &self.bin)
                .await?
                .translated(code)
            {
                return Ok(Overlay::default());
            }
            let document = overlay_document(code, original);
            let cached = self
                .bin
                .get_or_compute_json(&format!("config_translation:{document}"), || async {
                    Ok(Computed::value(
                        self.load(&document).await?,
                        vec![Tag::config(&document)?, crate::pages::authority_tag()?],
                    ))
                })
                .await;
            match cached {
                Ok(Some(overlay)) => Ok(overlay),
                Ok(None) => self.load(&document).await,
                Err(error) => {
                    tracing::warn!(%error, "the cache failed; reading an overlay directly");
                    self.load(&document).await
                }
            }
        })
    }

    /// `data` (document `name`) in language `code` (`None`: as it is).
    pub async fn localize_value(&self, code: Option<&str>, name: &str, mut data: Value) -> Value {
        let Some(code) = code else {
            return data;
        };
        match self.overlay(code, name).await {
            Ok(overlay) => self.config.localize(name, &mut data, &overlay),
            Err(error) => {
                tracing::warn!(%error, document = name, "an overlay could not be read; the original is shown");
            }
        }
        data
    }

    /// `value` (document `name`, as `T`) in language `code` (`None`: as it is). The original is
    /// returned unchanged when there is no overlay, and whenever the translated document would
    /// not read as `T`.
    pub async fn localized<T>(&self, code: Option<&str>, name: &str, value: T) -> T
    where
        T: Serialize + DeserializeOwned,
    {
        let Some(code) = code else {
            return value;
        };
        let overlay = match self.overlay(code, name).await {
            Ok(overlay) if !overlay.texts.is_empty() => overlay,
            Ok(_) => return value,
            Err(error) => {
                tracing::warn!(%error, document = name, "an overlay could not be read; the original is shown");
                return value;
            }
        };
        let Ok(mut data) = serde_json::to_value(&value) else {
            return value;
        };
        self.config.localize(name, &mut data, &overlay);
        serde_json::from_value(data).unwrap_or(value)
    }

    /// [`localized`](Self::localized) in the language the task shows ([`shown_language`]).
    pub async fn shown<T>(&self, name: &str, value: T) -> T
    where
        T: Serialize + DeserializeOwned,
    {
        self.localized(shown_language().as_deref(), name, value)
            .await
    }
}

/// Every problem of language `code` for an overlay: one of the site's languages, and not the
/// site language (configuration is written in it).
fn language_problem(settings: &super::LanguageSettings, code: &str) -> Option<corlith_core::Text> {
    match settings.language(code) {
        None => Some(msg!("interface-unknown-language").into()),
        Some(language) if language.code == settings.default => {
            Some(msg!("config-translation-site-language").into())
        }
        Some(_) => None,
    }
}

/// The text formats a translation of `members` uses (formatted members it translates), whose
/// permissions the translator needs.
fn formats_used(
    members: &[corlith_entity::TranslatableText],
    original: &Value,
    overlay: &Overlay,
) -> Vec<String> {
    let mut formats: Vec<String> = members
        .iter()
        .filter(|member| {
            member.kind == TextKind::Formatted && overlay.texts.contains_key(&member.key)
        })
        .filter_map(|member| member.format(original).map(str::to_owned))
        .collect();
    formats.sort();
    formats.dedup();
    formats
}

/// Problems of `authority` using the formats a translation needs (keyed `texts`).
fn format_problems(authority: &Authority, formats: &[String]) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    for format in formats {
        if !authority.holds(&format!("{}{format}.use", crate::text::FORMAT_PREFIX)) {
            errors.add(
                "texts",
                msg!(
                    "config-translation-format-not-allowed",
                    format = format.clone()
                ),
            );
        }
    }
    errors
}

/// Store the translation of configuration document `original` into `code` as `actor` (who needs
/// [`permission`] for `code`), under the authority gate's lock, audited
/// [`TRANSLATION_UPDATE`] with the overlay before and after. `texts` is every translated text
/// by key; empty texts are left out, and no text removes the overlay. Refused: a language that
/// is not the site's or is the site language, an original that does not exist or has nothing
/// translatable, any key the original does not mark, text that is too long or holds a control,
/// bidirectional-override or invisible formatting character, a formatted member's text in
/// a format the actor may not use, and for a text format the label of another one.
pub async fn save(
    ctx: &AppContext,
    actor: &Actor,
    code: &str,
    original: &str,
    texts: BTreeMap<String, String>,
) -> Result<()> {
    if validate_config_name(original).is_err() || original.starts_with(OVERLAY_PREFIX) {
        return Err(Error::not_found("configuration document"));
    }
    let texts: BTreeMap<String, String> = texts
        .into_iter()
        .map(|(key, text)| (key, text.trim().to_owned()))
        .filter(|(_, text)| !text.is_empty())
        .collect();
    let document = overlay_document(code, original);
    let lock = ctx.governance.lock().await?;
    let config = ctx.config.on(lock.db());
    // The languages as they stand under the lock: one made the site language, or removed,
    // meanwhile takes no overlay (seventeenth review H11).
    let settings = super::LanguageService::load(&config).await?;
    if let Some(problem) = language_problem(&settings, code) {
        return Err(Error::invalid("language", problem));
    }
    let authority = lock.require(actor, &permission(code)).await?;
    let Some(stored) = config.get(original).await? else {
        return Err(Error::not_found("configuration document"));
    };
    let members = config.translatable(original, &stored);
    // Each text is recorded with the original it translates: it applies only while that
    // original stands (seventeenth review H7, H12).
    let overlay = Overlay::recorded(texts, &members, &stored);
    if members.is_empty() {
        return Err(Error::invalid(
            "document",
            msg!("config-translation-nothing-to-translate"),
        ));
    }
    let value = serde_json::to_value(&overlay).map_err(Error::internal)?;
    let mut errors = config.overlay_problems(&document, &value, Some(&stored));
    for (key, messages) in
        format_problems(&authority, &formats_used(&members, &stored, &overlay)).iter()
    {
        for message in messages {
            errors.add(key, message.clone());
        }
    }
    if let Some(problem) = crate::text::label_problem(&config, code, original, &overlay).await? {
        errors.add("texts.label", problem);
    }
    errors.into_result()?;
    let before = config.get(&document).await?;
    let after = if overlay.texts.is_empty() {
        config.delete(&document).await?;
        Value::Null
    } else {
        config.set(&document, &value).await?;
        value
    };
    drop(config);
    lock.record(
        actor,
        translation_update(original),
        AuditTarget::config(&document),
        json!({ "before": before, "after": after }),
    )
    .await?;
    lock.release().await?;
    if let Err(error) = ctx
        .cache
        .invalidate_tags(&[Tag::config(&document)?, Tag::config(original)?])
        .await
    {
        tracing::warn!(%error, "could not invalidate what was cached of a translation");
    }
    Ok(())
}

/// The import checks of overlays beyond their shape (`archive` errors, as every import
/// problem), run under the gate's lock: every overlay the archive brings is checked against
/// its original as the store will hold it (`after`, `crate::config_transfer::staged`) — a
/// language the site will have that is not the site language, an original that will exist,
/// only the keys it marks, text fit for each — and the importer must be allowed the formats of
/// formatted members it translates. Overlays already stored that the archive does not bring are
/// kept as they are (a key their original no longer has is ignored when read).
///
/// **A translation's recorded original is what the store holds when it is accepted**
/// (nineteenth review K2): every text must name the original it translates (`of`), and a text
/// whose recorded original is not the original the store will hold (another text, another
/// format) is left out of the import, so neither a missing record nor a forged one makes a
/// translation apply to an original it was not made for. `incoming` is changed accordingly.
pub(crate) fn check_import(
    ctx: &AppContext,
    authority: &Authority,
    incoming: &mut BTreeMap<String, Value>,
    after: &BTreeMap<String, Value>,
) -> Result<()> {
    let settings: super::LanguageSettings = after
        .get(super::SETTINGS_DOCUMENT)
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default();
    let mut problems = Vec::new();
    for (name, data) in incoming
        .iter_mut()
        .filter(|(name, _)| name.starts_with(OVERLAY_PREFIX))
    {
        let Some((key, original)) = overlay_target(name) else {
            problems.push(format!(
                "{name}: {}",
                corlith_core::Text::from(msg!("config-unknown-document"))
            ));
            continue;
        };
        let code = key.replace('_', "-");
        if let Some(problem) = language_problem(&settings, &code) {
            problems.push(format!("{name}: {problem}"));
            continue;
        }
        let stored = after.get(original);
        let mut errors = ctx.config.overlay_problems(name, data, stored);
        if let (Some(stored), Ok(mut overlay)) =
            (stored, serde_json::from_value::<Overlay>(data.clone()))
        {
            let members = ctx.config.translatable(original, stored);
            for (key, messages) in
                format_problems(authority, &formats_used(&members, stored, &overlay)).iter()
            {
                for message in messages {
                    errors.add(key, message.clone());
                }
            }
            for member in &members {
                if !overlay.texts.contains_key(&member.key) {
                    continue;
                }
                match overlay.of.get(&member.key) {
                    None => {
                        errors.add(
                            format!("of.{}", member.key),
                            msg!(
                                "config-translation-record-missing",
                                key = member.key.clone()
                            ),
                        );
                    }
                    Some(recorded) if Original::of(member, stored).as_ref() != Some(recorded) => {
                        overlay.texts.remove(&member.key);
                        overlay.of.remove(&member.key);
                    }
                    Some(_) => {}
                }
            }
            if errors.is_empty() {
                *data = serde_json::to_value(&overlay).map_err(Error::internal)?;
            }
        }
        if !errors.is_empty() {
            problems.push(format!("{name}: {errors}"));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(Error::invalid(
            crate::config_transfer::FIELD,
            problems.join("; "),
        ))
    }
}

/// Under which name the record of a deletion holds the translations that went with the document.
const RECORDED: &str = "translations";
/// Under which name it says for which languages (keys) one went that it does not hold.
const UNRECORDED: &str = "translations_unrecorded";

/// The overlays among `documents` that translate `original`.
pub(crate) fn of_document(
    documents: &BTreeMap<String, Value>,
    original: &str,
) -> BTreeMap<String, Value> {
    documents
        .iter()
        .filter(|(name, _)| overlay_target(name).is_some_and(|(_, of)| of == original))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// `summary` (of a record of document `original`) with its `translations`, when there are any.
///
/// The record is read by the readers of `original`'s records, and holds a translation only where
/// the translation's own records have the same readers. Where no action has them
/// ([`CONFIG_TRANSLATION_UNCLASSIFIED`]: the documents of addresses, one no table classifies), it
/// names the languages and nothing more (eighty-first review BV1).
pub(crate) fn with(
    mut summary: Value,
    original: &str,
    translations: &BTreeMap<String, Value>,
) -> Value {
    if translations.is_empty() {
        return summary;
    }
    if translation_update(original) == CONFIG_TRANSLATION_UNCLASSIFIED {
        let languages: Vec<&str> = translations
            .keys()
            .filter_map(|name| overlay_target(name))
            .map(|(key, _)| key)
            .collect();
        summary[UNRECORDED] = json!(languages);
    } else {
        let mut held = recorded(&summary);
        held.extend(translations.clone());
        summary[RECORDED] = json!(held);
    }
    summary
}

/// What the record of the deletion of document `original` says: `summary`, with the translations
/// that go with it as they are stored now, as far as [`with`] lets the record hold them.
pub(crate) async fn recorded_with(
    config: &ConfigStore,
    original: &str,
    summary: Value,
) -> Result<Value> {
    let stored = config.list(OVERLAY_PREFIX).await?;
    Ok(with(summary, original, &of_document(&stored, original)))
}

/// The translations a record made by [`recorded_with`] holds.
pub(crate) fn recorded(summary: &Value) -> BTreeMap<String, Value> {
    summary
        .get(RECORDED)
        .and_then(|held| serde_json::from_value(held.clone()).ok())
        .unwrap_or_default()
}

/// Why the translations a record made by [`recorded_with`] only names do not come back.
pub(crate) fn unrecorded(summary: &Value) -> Vec<String> {
    let languages = summary.get(UNRECORDED).and_then(Value::as_array);
    languages
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|key| {
            let why = corlith_core::Text::from(msg!("kernel-undo-translation-unrecorded"));
            stays_out(key, &why.current())
        })
        .collect()
}

/// That the translation into the language of key `key` does not come back, and `why`.
fn stays_out(key: &str, why: &str) -> String {
    corlith_core::Text::from(msg!(
        "kernel-undo-translation-left",
        language = key.replace('_', "-"),
        why = why
    ))
    .current()
}

/// Of `translations` that went with a document, those `authority` may put back over `after` (what
/// the store will hold, the document with it), and why each other one stays out: each is held on
/// its own to every rule of an import of it — its language's permission first, a language the
/// site still has, the formats it uses.
pub(crate) fn restorable(
    ctx: &AppContext,
    authority: &Authority,
    translations: &BTreeMap<String, Value>,
    after: &BTreeMap<String, Value>,
) -> Result<(BTreeMap<String, Value>, BTreeMap<String, String>)> {
    let (mut kept, mut left) = (BTreeMap::new(), BTreeMap::new());
    for (name, value) in translations {
        let mut one = BTreeMap::from([(name.clone(), value.clone())]);
        let checked = if after.contains_key(name) {
            Err(crate::governance::undo::changed_since())
        } else {
            let documents = crate::config_transfer::Documents(one.clone());
            crate::config_transfer::check_namespaces(authority, &documents)
                .and_then(|()| check_import(ctx, authority, &mut one, after))
        };
        match checked {
            Ok(()) => kept.extend(one),
            Err(error) if error.is_public() => {
                let why = match &error {
                    Error::Validation(errors) => errors.to_string(),
                    Error::AccessDenied(why) | Error::Conflict(why) => why.clone(),
                    other => other.public_message(),
                };
                let language = overlay_target(name).map_or(name.as_str(), |(key, _)| key);
                left.insert(name.clone(), stays_out(language, &why));
            }
            Err(error) => return Err(error),
        }
    }
    Ok((kept, left))
}

/// `documents` (an export) with every overlay held to its original as exported: keys the
/// original no longer marks are left out, and an overlay of a language the site no longer has
/// (or of the site language), whose original is not exported, or that keeps nothing, is left
/// out — so what an export holds imports again.
pub(crate) fn prune_export(
    config: &ConfigStore,
    settings: &super::LanguageSettings,
    documents: &mut BTreeMap<String, Value>,
) {
    let overlays: Vec<String> = documents
        .keys()
        .filter(|name| name.starts_with(OVERLAY_PREFIX))
        .cloned()
        .collect();
    for name in overlays {
        let kept = overlay_target(&name).and_then(|(key, original)| {
            if language_problem(settings, &key.replace('_', "-")).is_some() {
                return None;
            }
            let stored = documents.get(original)?;
            let members = config.translatable(original, stored);
            let mut overlay: Overlay =
                serde_json::from_value(documents.get(&name)?.clone()).ok()?;
            let marked: std::collections::BTreeSet<&str> =
                members.iter().map(|member| member.key.as_str()).collect();
            overlay.texts.retain(|key, _| marked.contains(key.as_str()));
            overlay.of.retain(|key, _| marked.contains(key.as_str()));
            (!overlay.texts.is_empty())
                .then(|| serde_json::to_value(&overlay).ok())
                .flatten()
        });
        match kept {
            Some(value) => {
                documents.insert(name, value);
            }
            None => {
                documents.remove(&name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_name_their_language() {
        assert_eq!(
            permission("pt-br"),
            "language.pt_br.translate_configuration"
        );
        assert_eq!(
            permission_key("language.pt_br.translate_configuration"),
            Some("pt_br")
        );
        assert_eq!(permission_key("language..translate_configuration"), None);
        assert_eq!(permission_key("language.fr.translate"), None);
        assert_eq!(
            document_permission("config_translation.fr.menu.main").as_deref(),
            Some("language.fr.translate_configuration")
        );
        assert_eq!(document_permission("menu.main"), None);
    }
}
