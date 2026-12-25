//! Languages: the site's configured languages, how a request's language is resolved, and
//! the translations of items (module `language`, a reserved name).
//!
//! * **Configuration** ([`LanguageSettings`], the document [`SETTINGS_DOCUMENT`]): the
//!   languages (a BCP 47 code: [`code`], a name, a writing direction, enabled or not, a URL
//!   prefix and an optional host name), the site language (the default), how requests choose
//!   a language and the fallback order per language. Owned by [`LANGUAGES_ADMINISTER`]:
//!   changed only through the authority gate (audited [`SETTINGS_UPDATE`]), exported and
//!   imported with the other configuration and checked the same way on both paths
//!   ([`SettingsSchema`], [`check_import`]). A language that content is written in cannot be
//!   removed while that content exists.
//! * **Resolution** ([`resolve`]): the URL prefix first, then (when enabled) the host name and
//!   the `Accept-Language` header, then the site language; the admin also honours the
//!   account's own choice. The result is the request extension [`RequestLanguage`].
//! * **Translations** ([`translation`]): a translation of an item is an entity of its own
//!   (`translation_of` names the original) holding the per-language fields; the shared
//!   fields stay on the original. See `docs/ARCHITECTURE.md`, "Languages and translations".

pub mod code;
pub mod configuration;
pub mod exchange;
pub mod interface;
pub mod resolve;
pub mod translation;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use crate::boxed::Boxed;
use async_trait::async_trait;
use corlith_cache::CacheBin;
use corlith_core::{Error, Permission, PermissionRegistry, Result, ValidationErrors, msg};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_entity::{ConfigSchema, ConfigStore};
use corlith_paths::store::LANGUAGE_CLAIMS;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::context::AppContext;
use crate::governance::{Actor, Target as AuditTarget};
use crate::module::{Module, Registrar};

pub use resolve::{LanguageSource, RequestLanguage};

/// The module's name (reserved).
pub const LANGUAGE_MODULE: &str = "language";
/// The configuration document of the languages.
pub const SETTINGS_DOCUMENT: &str = "language.settings";
/// Who configures the languages.
pub const LANGUAGES_ADMINISTER: &str = "languages.administer";
/// Who may choose the admin's language for their own account (granted to `authenticated`).
pub const LANGUAGES_CHOOSE: &str = "languages.choose";
/// The audit action of a change of the languages.
pub const SETTINGS_UPDATE: crate::governance::AuditAction =
    crate::governance::actions::LANGUAGE_SETTINGS_UPDATE;
/// The first segment of the per-language translate permissions (`language.<key>.translate`).
pub const PERMISSION_PREFIX: &str = "language";
/// The provider of the per-language translate permissions (re-declared from the settings).
pub const TRANSLATE_PROVIDER: &str = "language_translate";
/// Most languages a site may configure.
pub const MAX_LANGUAGES: usize = 32;
/// Longest language name, in characters.
pub const MAX_NAME_CHARS: usize = 64;
/// Longest URL prefix, in characters.
pub const MAX_PREFIX_CHARS: usize = 32;
/// Most fallback languages per language.
pub const MAX_FALLBACKS: usize = 8;

/// The writing direction of a language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ltr => "ltr",
            Self::Rtl => "rtl",
        }
    }
}

/// One configured language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Language {
    /// Canonical BCP 47 code ([`code::parse`]).
    pub code: String,
    /// Its name in its own language (`Français`), plain text.
    pub name: String,
    #[serde(default)]
    pub direction: Direction,
    /// Disabled languages are configured (content may be prepared in them) but no visitor
    /// request resolves to them and no translation in them is shown.
    #[serde(default = "enabled")]
    pub enabled: bool,
    /// The first path segment of its pages (`fr` for `/fr/…`). Absent: the code, except for
    /// the site language, whose pages have none. `""` means no prefix (one language at most).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// A host name serving this language (with `resolution.domain`), lower case, no port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

fn enabled() -> bool {
    true
}

/// Which request facts choose the language, after the URL prefix (always first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resolution {
    /// The first path segment names the language (`/fr/…`).
    #[serde(default = "enabled")]
    pub url_prefix: bool,
    /// The host name names the language (exact matches of the configured `domain`s only).
    #[serde(default)]
    pub domain: bool,
    /// The browser's `Accept-Language` header picks among the enabled languages.
    #[serde(default)]
    pub accept_language: bool,
}

impl Default for Resolution {
    fn default() -> Self {
        Self {
            url_prefix: true,
            domain: false,
            accept_language: false,
        }
    }
}

/// The languages of the site (`language.settings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LanguageSettings {
    /// The site language: unprefixed pages, new items, the last fallback.
    pub default: String,
    pub languages: Vec<Language>,
    #[serde(default)]
    pub resolution: Resolution,
    /// Per language, the languages tried (in order) before the original when an item has no
    /// translation a visitor may see in it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fallback: BTreeMap<String, Vec<String>>,
}

impl Default for LanguageSettings {
    fn default() -> Self {
        Self {
            default: "en".to_owned(),
            languages: vec![Language {
                code: "en".to_owned(),
                name: "English".to_owned(),
                direction: Direction::Ltr,
                enabled: true,
                prefix: None,
                domain: None,
            }],
            resolution: Resolution::default(),
            fallback: BTreeMap::new(),
        }
    }
}

/// Whether `text` is plain text fit for a name: no control, bidirectional-override or other
/// invisible formatting characters.
fn plain(text: &str) -> bool {
    !text.chars().any(|c| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    })
}

/// Whether `text` is a host name (lower-case labels of letters, digits and inner hyphens).
fn host_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 253
        && text.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

impl LanguageSettings {
    /// Whether configuration is shown translated in `code`: one of the site's languages, not
    /// the site language (configuration is written in it). Overlays of any other language are
    /// never applied (seventeenth review H11).
    pub fn translated(&self, code: &str) -> bool {
        self.language(code).is_some() && code != self.default
    }

    /// The language with code `code`.
    pub fn language(&self, code: &str) -> Option<&Language> {
        self.languages.iter().find(|language| language.code == code)
    }

    /// The site language (the first language should the stored default be missing, which
    /// the checks never allow).
    pub fn default_language(&self) -> &Language {
        self.language(&self.default)
            .or_else(|| self.languages.first())
            .unwrap_or_else(|| default_english())
    }

    /// The enabled languages, in configured order.
    pub fn enabled(&self) -> impl Iterator<Item = &Language> {
        self.languages.iter().filter(|language| language.enabled)
    }

    /// The URL prefix of `language` (`""`: none).
    pub fn prefix_of<'a>(&self, language: &'a Language) -> &'a str {
        match &language.prefix {
            Some(prefix) => prefix,
            None if language.code == self.default => "",
            None => &language.code,
        }
    }

    /// The path `path` (canonical, starting with `/`) in `code`'s URL space: its prefix
    /// added (`/fr/about`, `/fr` for the front page). Unknown codes get no prefix.
    pub fn localized_path(&self, code: &str, path: &str) -> String {
        let prefix = self
            .language(code)
            .map(|language| self.prefix_of(language))
            .unwrap_or_default();
        match (prefix.is_empty(), path) {
            (true, _) => path.to_owned(),
            (false, "/") => format!("/{prefix}"),
            (false, _) => format!("/{prefix}{path}"),
        }
    }

    /// `path` without the URL prefix of whichever language it has one of (`/fr/about` →
    /// `/about`, `/fr` → `/`): the reverse of [`Self::localized_path`].
    pub fn without_prefix<'a>(&self, path: &'a str) -> &'a str {
        self.enabled()
            .map(|language| self.prefix_of(language))
            .filter(|prefix| !prefix.is_empty())
            .find_map(|prefix| {
                let rest = path.strip_prefix('/')?.strip_prefix(prefix)?;
                match rest {
                    "" => Some("/"),
                    _ => rest.starts_with('/').then_some(rest),
                }
            })
            .unwrap_or(path)
    }

    /// The languages tried for `code`, in order: `code`, its configured fallbacks (enabled
    /// ones only). The item's original comes after these.
    pub fn chain(&self, code: &str) -> Vec<String> {
        let mut chain = vec![code.to_owned()];
        for next in self.fallback.get(code).into_iter().flatten() {
            if !chain.contains(next) && self.language(next).is_some_and(|l| l.enabled) {
                chain.push(next.clone());
            }
        }
        chain
    }

    /// Every problem with the settings (keys: `default`, `languages.<n>.<field>`,
    /// `fallback.<code>`). Reserved path prefixes are checked by [`LanguageService::save`].
    pub fn problems(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if self.languages.is_empty() {
            errors.add("languages", msg!("kernel-language-at-least-one"));
        }
        if self.languages.len() > MAX_LANGUAGES {
            errors.add(
                "languages",
                msg!("kernel-language-too-many", max = MAX_LANGUAGES),
            );
        }
        let mut codes = BTreeSet::new();
        let mut prefixes = BTreeSet::new();
        let mut domains = BTreeSet::new();
        let mut unprefixed = 0;
        for (index, language) in self.languages.iter().enumerate() {
            let key = |field: &str| format!("languages.{index}.{field}");
            match code::parse(&language.code) {
                Ok(canonical) if canonical == language.code => {
                    if !codes.insert(language.code.clone()) {
                        errors.add(key("code"), msg!("kernel-language-code-twice"));
                    }
                }
                Ok(_) => {
                    errors.add(key("code"), msg!("kernel-language-code-lower-case"));
                }
                Err(problem) => {
                    errors.add(key("code"), problem);
                }
            }
            let length = language.name.trim().chars().count();
            if length == 0 || length > MAX_NAME_CHARS || !plain(&language.name) {
                errors.add(
                    key("name"),
                    msg!("kernel-language-name-length", max = MAX_NAME_CHARS),
                );
            }
            let prefix = self.prefix_of(language);
            if prefix.is_empty() {
                unprefixed += 1;
            } else if prefix.len() > MAX_PREFIX_CHARS
                || !prefix
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || prefix.starts_with('-')
            {
                errors.add(
                    key("prefix"),
                    msg!("kernel-language-prefix-form", max = MAX_PREFIX_CHARS),
                );
            } else if !prefixes.insert(prefix.to_owned()) {
                errors.add(key("prefix"), msg!("kernel-language-prefix-used"));
            }
            if let Some(domain) = &language.domain {
                if !host_name(domain) {
                    errors.add(key("domain"), msg!("kernel-language-domain-form"));
                } else if !domains.insert(domain.clone()) {
                    errors.add(key("domain"), msg!("kernel-language-domain-used"));
                }
            }
        }
        if unprefixed > 1 {
            errors.add("languages", msg!("kernel-language-one-unprefixed"));
        }
        match self.language(&self.default) {
            None => {
                errors.add("default", msg!("kernel-language-default-unknown"));
            }
            Some(language) if !language.enabled => {
                errors.add("default", msg!("kernel-language-default-disabled"));
            }
            Some(_) => {}
        }
        for (from, list) in &self.fallback {
            let key = format!("fallback.{from}");
            if self.language(from).is_none() {
                errors.add(key.clone(), msg!("kernel-language-fallback-unknown"));
            }
            if list.len() > MAX_FALLBACKS {
                errors.add(
                    key.clone(),
                    msg!("kernel-language-fallback-too-many", max = MAX_FALLBACKS),
                );
            }
            let mut seen = BTreeSet::new();
            for to in list {
                if to == from || self.language(to).is_none() || !seen.insert(to) {
                    errors.add(key.clone(), msg!("kernel-language-fallback-list"));
                    break;
                }
            }
        }
        errors
    }

    /// The permissions translating into each configured language: its content (with a
    /// content type's translate permission) and, restricted, its configuration text
    /// ([`configuration::permission`]).
    pub fn translate_permissions(&self) -> Vec<Permission> {
        self.languages
            .iter()
            .flat_map(|language| {
                [
                    Permission::new(
                        TRANSLATE_PROVIDER,
                        crate::access::translate_permission(&language.code),
                        msg!("kernel-language-translate", language = language.name.trim()),
                    )
                    .description(msg!(
                        "kernel-language-translate-description",
                        language = language.name.trim(),
                        code = language.code.clone()
                    )),
                    Permission::new(
                        TRANSLATE_PROVIDER,
                        configuration::permission(&language.code),
                        msg!(
                            "config-translation-permission",
                            language = language.name.trim()
                        ),
                    )
                    .description(msg!(
                        "config-translation-permission-description",
                        language = language.name.trim(),
                        code = language.code.clone()
                    ))
                    .restricted(),
                ]
            })
            .collect()
    }

    /// The per-language permissions of `code` (its translate permission and its configuration
    /// translation permission): retired with the language.
    pub fn language_permissions(code: &str) -> [String; 2] {
        [
            crate::access::translate_permission(code),
            configuration::permission(code),
        ]
    }
}

fn default_english() -> &'static Language {
    static ENGLISH: std::sync::OnceLock<Language> = std::sync::OnceLock::new();
    ENGLISH.get_or_init(|| LanguageSettings::default().languages.remove(0))
}

/// The configured languages, read through the kernel's cache, and the per-language
/// permissions kept in step with them.
#[derive(Debug, Clone)]
pub struct LanguageService {
    config: ConfigStore,
    bin: CacheBin,
    permissions: Arc<PermissionRegistry>,
    declared: Arc<Mutex<Vec<String>>>,
}

impl LanguageService {
    pub(crate) fn new(
        config: ConfigStore,
        bin: CacheBin,
        permissions: Arc<PermissionRegistry>,
    ) -> Self {
        Self {
            config,
            bin,
            permissions,
            declared: Arc::default(),
        }
    }

    /// The settings as stored (the defaults — English only — when none were saved; a stored
    /// document that does not parse is logged and replaced by the defaults).
    pub(crate) async fn load(config: &ConfigStore) -> Result<LanguageSettings> {
        Ok(match config.get(SETTINGS_DOCUMENT).await? {
            Some(value) => serde_json::from_value(value).unwrap_or_else(|error| {
                tracing::error!(%error, "the stored languages are malformed; using the defaults");
                LanguageSettings::default()
            }),
            None => LanguageSettings::default(),
        })
    }

    /// The settings, cached until the document changes (tagged with it and the authority
    /// tag, which every gate change moves in its transaction).
    pub async fn settings(&self) -> Result<LanguageSettings> {
        let settings = Self::cached(&self.config, &self.bin).await?;
        self.declare(&settings);
        Ok(settings)
    }

    /// The settings through `bin` (see [`settings`](Self::settings)), for readers that hold the
    /// store and the bin but not the service.
    ///
    /// Boxed ([`corlith_core::boxed`]).
    pub(crate) fn cached<'a>(
        config: &'a ConfigStore,
        bin: &'a CacheBin,
    ) -> Boxed<'a, Result<LanguageSettings>> {
        Box::pin(Self::cached_now(config, bin))
    }

    async fn cached_now(config: &ConfigStore, bin: &CacheBin) -> Result<LanguageSettings> {
        let tags = || -> Result<Vec<corlith_cache::Tag>> {
            Ok(vec![
                corlith_cache::Tag::config(SETTINGS_DOCUMENT)?,
                crate::pages::authority_tag()?,
            ])
        };
        let cached = bin
            .get_or_compute_json("language.settings", || async {
                Ok(corlith_cache::Computed::value(
                    Self::load(config).await?,
                    tags()?,
                ))
            })
            .await;
        Ok(match cached {
            Ok(Some(settings)) => settings,
            Ok(None) => Self::load(config).await?,
            Err(error) => {
                tracing::warn!(%error, "the cache failed; reading the languages directly");
                Self::load(config).await?
            }
        })
    }

    /// Declare the per-language translate permissions of `settings`, if they changed since
    /// this process last declared them (another instance may have changed the languages).
    fn declare(&self, settings: &LanguageSettings) {
        let codes: Vec<String> = settings
            .languages
            .iter()
            .map(|language| format!("{}:{}", language.code, language.name))
            .collect();
        let mut declared = self
            .declared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *declared == codes {
            return;
        }
        self.permissions.remove_provider(TRANSLATE_PROVIDER);
        for permission in settings.translate_permissions() {
            if let Err(error) = self.permissions.register(permission) {
                tracing::warn!(%error, "could not declare a translate permission");
            }
        }
        *declared = codes;
    }

    /// Declare from the settings stored on `db` (the gate calls this under its lock, so a
    /// grant check reads the shared configuration whichever instance changed it).
    pub(crate) async fn declare_from(&self, db: Db) -> Result<()> {
        let settings = Self::load(&self.config.on(db)).await?;
        self.declare(&settings);
        Ok(())
    }
}

/// `other`'s problems added to `errors`.
fn merge(errors: &mut ValidationErrors, other: ValidationErrors) {
    for (field, messages) in other.iter() {
        for message in messages {
            errors.add(field, message.clone());
        }
    }
}

/// Whether any stored entity (original or translation) is written in `code`.
async fn content_in(db: &Db, code: &str) -> Result<bool> {
    let select = Query::select()
        .expr(Expr::val(1))
        .from("entities")
        .and_where(Expr::col("language").eq(code))
        .limit(1)
        .to_owned();
    Ok(db.fetch_optional::<(i32,)>(&select).await?.is_some())
}

/// The removal problems of going from `before` to `after`: a language content is written in
/// cannot be removed (keyed `languages`).
async fn removal_problems(
    db: &Db,
    before: &LanguageSettings,
    after: &LanguageSettings,
) -> Result<ValidationErrors> {
    let mut errors = ValidationErrors::new();
    for language in &before.languages {
        if after.language(&language.code).is_none() && content_in(db, &language.code).await? {
            errors.add(
                "languages",
                msg!(
                    "kernel-language-still-used",
                    language = language.name.trim(),
                    code = language.code.clone()
                ),
            );
        }
    }
    Ok(errors)
}

/// Problems a URL prefix of `settings` has with the site's routes (keyed like
/// [`LanguageSettings::problems`]): a prefix may not be a reserved first segment (`admin`,
/// `api`, `content`, …), so no route is ever taken for a language.
fn route_problems(
    settings: &LanguageSettings,
    reserved: &corlith_paths::Reserved,
) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    for (index, language) in settings.languages.iter().enumerate() {
        let prefix = settings.prefix_of(language);
        if !prefix.is_empty() && reserved.is_reserved(&format!("/{prefix}")) {
            errors.add(
                format!("languages.{index}.prefix"),
                msg!("kernel-language-prefix-reserved"),
            );
        }
    }
    errors
}

/// The path claims of `settings`' URL prefixes: each prefix and every path under it is the
/// language's (twentieth review L5: a request for `/fr/x` is read as `/x` in French, so no
/// alias, redirect or listing may be at `/fr/x`).
fn prefix_claims(settings: &LanguageSettings) -> Vec<(usize, String, corlith_paths::store::Claim)> {
    settings
        .languages
        .iter()
        .enumerate()
        .filter_map(|(index, language)| {
            let prefix = settings.prefix_of(language);
            (!prefix.is_empty()).then(|| {
                (
                    index,
                    format!("{LANGUAGE_CLAIMS}{}", language.code),
                    corlith_paths::store::Claim {
                        path: format!("/{prefix}"),
                        parameter: false,
                        feed: false,
                        below: true,
                    },
                )
            })
        })
        .collect()
}

/// Make the paths' language claims those of `settings`, in `db` (under the caller's lock).
/// `checked`: a prefix an alias, a redirect or a listing already holds a path at or under is
/// refused, keyed `languages.<index>.prefix` (a save or an import); otherwise each is stored as
/// it is (adopting the stored languages at startup: `corlith db check-paths` reports what they
/// shadow).
pub(crate) async fn sync_claims(db: &Db, settings: &LanguageSettings, checked: bool) -> Result<()> {
    let claims = prefix_claims(settings);
    let mut tx = db.begin_write().await?;
    if !checked {
        let owned: Vec<(String, corlith_paths::store::Claim)> = claims
            .into_iter()
            .map(|(_, owner, claim)| (owner, claim))
            .collect();
        let left_out =
            corlith_paths::store::replace_claims(&mut tx, LANGUAGE_CLAIMS, &owned, false).await?;
        tx.commit().await?;
        // Another part of the site held its prefix (a listing's page stored before languages
        // claimed theirs): the alias writers, the alias editor and the redirect editor still
        // refuse addresses under it from the settings (twenty-second review N9).
        if !left_out.is_empty() {
            tracing::warn!(
                languages = %left_out.join(", "),
                "a language's URL prefix is another part of the site's path; run `corlith db check-paths`"
            );
        }
        return Ok(());
    }
    corlith_paths::store::replace_claims(&mut tx, LANGUAGE_CLAIMS, &[], false).await?;
    let mut errors = ValidationErrors::new();
    for (index, owner, claim) in &claims {
        match corlith_paths::store::claim_paths(&mut tx, owner, Some(claim)).await {
            Ok(()) => {}
            Err(Error::Validation(problems)) => {
                for (_, messages) in problems.iter() {
                    for message in messages {
                        errors.add(format!("languages.{index}.prefix"), message.clone());
                    }
                }
            }
            Err(error) => return Err(error),
        }
    }
    errors.into_result()?;
    tx.commit().await
}

/// [`sync_claims`] for the languages stored in `config`.
pub(crate) async fn sync_stored_claims(db: &Db, config: &ConfigStore, checked: bool) -> Result<()> {
    let settings = LanguageService::load(config).await?;
    sync_claims(db, &settings, checked).await
}

/// The codes of the languages `before` configures that `after` does not.
fn removed_codes(before: &LanguageSettings, after: &LanguageSettings) -> Vec<String> {
    before
        .languages
        .iter()
        .filter(|language| after.language(&language.code).is_none())
        .map(|language| language.code.clone())
        .collect()
}

/// The configuration translation documents of the languages `codes`.
async fn translations_of(config: &ConfigStore, codes: &[String]) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for code in codes {
        let prefix = corlith_entity::overlay_document(code, "");
        names.extend(config.list(&prefix).await?.into_keys());
    }
    Ok(names)
}

/// Delete the configuration translations of the languages `codes`, in `config`'s transaction:
/// they do not come back should a language be added again (seventeenth review H11). Every
/// path that removes a language calls this: the settings page and the configuration import.
async fn drop_translations(config: &ConfigStore, codes: &[String]) -> Result<()> {
    for name in translations_of(config, codes).await? {
        config.delete(&name).await?;
    }
    Ok(())
}

/// Store the languages as `actor` (who needs [`LANGUAGES_ADMINISTER`]), under the authority
/// gate's lock, audited [`SETTINGS_UPDATE`] with the settings before and after. A language
/// content is written in cannot be removed. Removing a language that has configuration
/// translations deletes them for good, so it needs the acting session's step-up (nineteenth
/// review K6).
pub async fn save_settings(
    ctx: &AppContext,
    actor: &Actor,
    settings: LanguageSettings,
) -> Result<LanguageSettings> {
    let mut errors = settings.problems();
    merge(&mut errors, route_problems(&settings, ctx.paths.reserved()));
    errors.into_result()?;
    let value = serde_json::to_value(&settings).map_err(Error::internal)?;
    // Asked before the lock so a refusal costs nothing, and again under it.
    let removes_translations = !translations_of(
        &ctx.config,
        &removed_codes(&ctx.languages.settings().await?, &settings),
    )
    .await?
    .is_empty();
    if removes_translations {
        crate::governance::require_step_up(actor)?;
    }
    let lock = ctx.governance.lock().await?;
    lock.require(actor, LANGUAGES_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = LanguageService::load(&config).await?;
    let stored = config.get(SETTINGS_DOCUMENT).await?;
    removal_problems(&lock.db(), &before, &settings)
        .await?
        .into_result()?;
    let removed = removed_codes(&before, &settings);
    if !translations_of(&config, &removed).await?.is_empty() {
        crate::governance::require_step_up(actor)?;
    }
    // Each URL prefix is claimed: refused where an address already starts with it.
    sync_claims(&lock.db(), &settings, true).await?;
    config.set(SETTINGS_DOCUMENT, &value).await?;
    drop_translations(&config, &removed).await?;
    drop(config);
    lock.record(
        actor,
        SETTINGS_UPDATE,
        AuditTarget::config(SETTINGS_DOCUMENT),
        json!({ "before": stored, "after": value }),
    )
    .await?;
    // A removed language's translate permission is retired with its grants: a language added
    // again later under the same code starts with no translators.
    let retired: BTreeSet<String> = before
        .languages
        .iter()
        .filter(|language| settings.language(&language.code).is_none())
        .flat_map(|language| LanguageSettings::language_permissions(&language.code))
        .collect();
    if !retired.is_empty() {
        lock.revoke_retired(
            actor,
            |permission| retired.contains(permission),
            "language removed",
        )
        .await?;
    }
    lock.release().await?;
    ctx.languages.declare(&settings);
    Ok(settings)
}

/// The import checks of the languages document beyond its schema: no prefix taking a route
/// and no language removed that content is written in (`archive` errors, as every import
/// problem). Run under the gate's lock by the import. `documents` is what the store will hold
/// after the import (`config_transfer::staged`: the archive plus the stored documents the
/// importer does not administer), never the archive alone.
pub(crate) async fn check_import(
    ctx: &AppContext,
    db: &Db,
    documents: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
) -> Result<()> {
    let before = match stored.get(SETTINGS_DOCUMENT) {
        Some(value) => serde_json::from_value(value.clone()).unwrap_or_default(),
        None => LanguageSettings::default(),
    };
    // An import that leaves the document out deletes it: the defaults apply again.
    let after: LanguageSettings = match documents.get(SETTINGS_DOCUMENT) {
        Some(value) => serde_json::from_value(value.clone()).map_err(|error| {
            Error::invalid(
                "archive",
                msg!(
                    "kernel-problem-at",
                    key = SETTINGS_DOCUMENT,
                    problem = error.to_string()
                ),
            )
        })?,
        None if stored.contains_key(SETTINGS_DOCUMENT) => LanguageSettings::default(),
        None => return Ok(()),
    };
    let mut problems = route_problems(&after, ctx.paths.reserved());
    merge(&mut problems, removal_problems(db, &before, &after).await?);
    if problems.is_empty() {
        return Ok(());
    }
    Err(Error::invalid(
        "archive",
        msg!(
            "kernel-problem-at",
            key = SETTINGS_DOCUMENT,
            problem = problems.to_string()
        ),
    ))
}

/// The translate permissions an import retires (thirteenth review D19): those of the languages
/// `stored` configures that `documents` — what the store will hold after the import, never the
/// archive alone (fourteenth review E6) — no longer do. Their grants are revoked by the
/// import, as saving the settings revokes them: a language added again later starts with no
/// translators.
pub(crate) fn retired_by_import(
    documents: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
) -> BTreeSet<String> {
    removed_by_import(documents, stored)
        .iter()
        .flat_map(|code| LanguageSettings::language_permissions(code))
        .collect()
}

/// The codes of the languages `stored` configures that `documents` (what the store holds
/// after an import) no longer do.
fn removed_by_import(
    documents: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
) -> Vec<String> {
    let parse = |value: Option<&Value>| -> LanguageSettings {
        value
            .and_then(|value| serde_json::from_value(value.clone()).ok())
            .unwrap_or_default()
    };
    removed_codes(
        &parse(stored.get(SETTINGS_DOCUMENT)),
        &parse(documents.get(SETTINGS_DOCUMENT)),
    )
}

/// After an import was written (under the lock, in its transaction): the configuration
/// translations of the languages it removed go with them, as when the settings page removes
/// one (seventeenth review H11).
pub(crate) async fn after_import(
    config: &ConfigStore,
    documents: &BTreeMap<String, Value>,
    stored: &BTreeMap<String, Value>,
) -> Result<()> {
    drop_translations(config, &removed_by_import(documents, stored)).await
}

/// The schema of `language.settings`, checked on import: exactly a [`LanguageSettings`] with
/// no problem.
#[derive(Debug, Clone, Copy, Default)]
pub struct SettingsSchema;

impl ConfigSchema for SettingsSchema {
    fn prefix(&self) -> &str {
        "language."
    }

    /// The language settings name no subtype (a subtype's translate permissions move with its
    /// other permissions).
    fn rename_subtype(
        &self,
        _name: &str,
        _data: &Value,
        _rename: &corlith_entity::SubtypeRename,
    ) -> Option<(String, Value)> {
        None
    }

    /// Each language is named in its own language: the names are not translated.
    fn translatable(&self, _name: &str, _data: &Value) -> Vec<corlith_entity::TranslatableText> {
        Vec::new()
    }

    fn validate(&self, name: &str, data: &Value, _current: Option<&Value>) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if name != SETTINGS_DOCUMENT {
            errors.add("", msg!("kernel-language-unknown-document"));
            return errors;
        }
        match serde_json::from_value::<LanguageSettings>(data.clone()) {
            Ok(settings) => settings.problems(),
            Err(error) => {
                errors.add(
                    "",
                    msg!("kernel-language-not-settings", error = error.to_string()),
                );
                errors
            }
        }
    }
}

/// The module: its permissions, the translation state table and the hooks keeping it.
#[derive(Debug, Clone, Copy, Default)]
pub struct LanguageModule;

#[async_trait]
impl Module for LanguageModule {
    fn name(&self) -> &'static str {
        LANGUAGE_MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[crate::system::SYSTEM]
    }

    fn migrations(&self) -> &'static [corlith_db::schema::Migration] {
        translation::MIGRATIONS
    }

    fn permissions(&self) -> Vec<Permission> {
        vec![
            Permission::new(
                LANGUAGE_MODULE,
                LANGUAGES_ADMINISTER,
                msg!("kernel-language-permission-administer"),
            )
            .description(msg!("kernel-language-permission-administer-description"))
            .restricted(),
            Permission::new(
                LANGUAGE_MODULE,
                interface::INTERFACE_OVERRIDE,
                msg!("kernel-language-permission-override"),
            )
            .description(msg!("kernel-language-permission-override-description"))
            .restricted(),
            Permission::new(
                LANGUAGE_MODULE,
                LANGUAGES_CHOOSE,
                msg!("kernel-language-permission-choose"),
            )
            .description(msg!("kernel-language-permission-choose-description")),
        ]
    }

    fn register(&self, registrar: &mut Registrar) {
        translation::register(registrar);
    }

    async fn install(&self, ctx: &AppContext) -> Result<()> {
        crate::governance::grant(
            ctx,
            &Actor::system(),
            corlith_auth::AUTHENTICATED_ROLE,
            LANGUAGES_CHOOSE,
            false,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn french() -> Language {
        Language {
            code: "fr".into(),
            name: "Français".into(),
            direction: Direction::Ltr,
            enabled: true,
            prefix: None,
            domain: None,
        }
    }

    fn two() -> LanguageSettings {
        let mut settings = LanguageSettings::default();
        settings.languages.push(french());
        settings
    }

    #[test]
    fn the_defaults_and_prefixes() {
        let settings = two();
        assert!(settings.problems().is_empty(), "{}", settings.problems());
        assert_eq!(settings.default_language().code, "en");
        assert_eq!(settings.prefix_of(&settings.languages[0]), "");
        assert_eq!(settings.prefix_of(&settings.languages[1]), "fr");
        assert_eq!(settings.localized_path("fr", "/"), "/fr");
        assert_eq!(settings.localized_path("fr", "/about"), "/fr/about");
        assert_eq!(settings.localized_path("en", "/about"), "/about");
        assert_eq!(settings.localized_path("xx", "/about"), "/about");
        for (path, bare) in [
            ("/fr", "/"),
            ("/fr/about", "/about"),
            ("/french", "/french"),
            ("/about", "/about"),
        ] {
            assert_eq!(settings.without_prefix(path), bare);
        }
        assert_eq!(settings.chain("fr"), ["fr"]);
    }

    #[test]
    fn problems_are_reported_by_field() {
        let mut settings = two();
        settings.languages[1].code = "FR".into();
        assert!(!settings.problems().get("languages.1.code").is_empty());
        settings.languages[1].code = "en".into();
        assert!(!settings.problems().get("languages.1.code").is_empty());
        settings = two();
        settings.languages[1].name = "Fran\u{202e}çais".into();
        assert!(!settings.problems().get("languages.1.name").is_empty());
        settings = two();
        settings.languages[1].prefix = Some("../x".into());
        assert!(!settings.problems().get("languages.1.prefix").is_empty());
        settings.languages[1].prefix = Some(String::new());
        assert!(!settings.problems().get("languages").is_empty());
        settings = two();
        settings.languages[1].domain = Some("Evil.example:80".into());
        assert!(!settings.problems().get("languages.1.domain").is_empty());
        settings = two();
        settings.default = "de".into();
        assert!(!settings.problems().get("default").is_empty());
        settings = two();
        settings.languages[0].enabled = false;
        assert!(!settings.problems().get("default").is_empty());
        settings = two();
        settings.fallback.insert("fr".into(), vec!["fr".into()]);
        assert!(!settings.problems().get("fallback.fr").is_empty());
        settings.fallback.insert("fr".into(), vec!["en".into()]);
        assert!(settings.problems().is_empty());
        settings.languages[0].enabled = true;
        assert_eq!(settings.chain("fr"), ["fr", "en"]);
        settings.languages.clear();
        assert!(!settings.problems().get("languages").is_empty());
    }

    #[test]
    fn the_schema_refuses_unknown_keys_and_other_documents() {
        let schema = SettingsSchema;
        let good = serde_json::to_value(two()).expect("json");
        assert!(schema.validate(SETTINGS_DOCUMENT, &good, None).is_empty());
        let mut bad = good.clone();
        bad["languages"][0]["script"] = json!("<b>");
        assert!(!schema.validate(SETTINGS_DOCUMENT, &bad, None).is_empty());
        assert!(!schema.validate("language.other", &good, None).is_empty());
    }

    #[test]
    fn translate_permissions_are_declared_per_language() {
        let ids: Vec<String> = two()
            .translate_permissions()
            .into_iter()
            .map(|permission| permission.id)
            .collect();
        assert_eq!(
            ids,
            [
                "language.en.translate",
                "language.en.translate_configuration",
                "language.fr.translate",
                "language.fr.translate_configuration"
            ]
        );
        assert!(
            two()
                .translate_permissions()
                .iter()
                .filter(|permission| permission.id.ends_with(".translate_configuration"))
                .all(|permission| permission.restricted)
        );
        assert_eq!(
            crate::access::translated_language("language.pt_br.translate").as_deref(),
            Some("pt-br")
        );
        assert_eq!(
            crate::access::translated_language("language..translate"),
            None
        );
        assert_eq!(
            crate::access::translated_language("content.translate"),
            None
        );
    }
}
