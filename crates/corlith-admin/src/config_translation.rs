//! `Admin/ConfigTranslation/Index` and `Admin/ConfigTranslation/Edit`: the human-readable text of
//! configuration (labels, titles, help texts, text pieces) translated into a language, side by
//! side with the original, by holders of that language's restricted
//! `language.<key>.translate_configuration` (`corlith_kernel::language::configuration`: one
//! overlay document per language and original, saved through the authority gate).
//!
//! Only the members the original's schema marks are listed, and only their text is shown: a
//! translator sees and changes nothing else of the configuration.

use std::collections::BTreeMap;

use axum::extract::{Query, State};
use axum::response::Response;
use corlith_core::{Error, msg};
use corlith_entity::{OVERLAY_PREFIX, TextKind, TranslatableText};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::language::configuration;
use corlith_kernel::language::{Language, LanguageSettings};
use corlith_kernel::{AppContext, LargeInput, Principal};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::permissions::ADMIN_ACCESS;
use crate::support::{Params, done, text};

/// The translation pages.
pub const INDEX: &str = "/admin/config-translation";

/// The languages `principal` may translate configuration into: every configured language but
/// the site language (configuration is written in it) whose permission they hold.
fn translatable_languages<'a>(
    settings: &'a LanguageSettings,
    principal: &Principal,
) -> Vec<&'a Language> {
    settings
        .languages
        .iter()
        .filter(|language| language.code != settings.default)
        .filter(|language| principal.can(&configuration::permission(&language.code)))
        .collect()
}

fn language_prop(language: &Language) -> Value {
    json!({ "code": language.code, "name": language.name, "dir": language.direction.as_str() })
}

/// The family of document `name` (its first segment), as the pages group documents.
fn family(name: &str) -> &str {
    name.split('.').next().unwrap_or_default()
}

/// A title for document `name`: the original's label or name where it has one.
fn title(name: &str, members: &[TranslatableText], data: &Value) -> String {
    ["label", "name"]
        .iter()
        .find_map(|key| {
            members
                .iter()
                .find(|member| member.key == *key)
                .and_then(|member| member.original(data))
        })
        .map_or_else(|| name.to_owned(), str::to_owned)
}

/// The language chosen by `params` among `languages` (the first when none or another is
/// asked for). Refused when there is none: the principal translates no configuration.
fn chosen<'a>(languages: &[&'a Language], params: &Params) -> Result<&'a Language, HttpError> {
    let asked = text(params, "language");
    languages
        .iter()
        .find(|language| language.code == asked)
        .or_else(|| languages.first())
        .copied()
        .ok_or_else(|| {
            let why = corlith_core::Text::from(msg!("admin-config-translation-no-language"));
            Error::access_denied(why.current()).into()
        })
}

/// One translatable text as the edit page shows it.
#[derive(Debug, Serialize)]
struct Row {
    key: String,
    kind: TextKind,
    max_chars: usize,
    original: String,
    format: Option<String>,
    translation: String,
}

/// `GET /admin/config-translation[?language=<code>][&document=<name>]`: the documents with
/// translatable text, or the side-by-side form of one.
pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    Query(params): Query<Params>,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let settings = ctx.languages.settings().await?;
    let languages = translatable_languages(&settings, &principal);
    let language = chosen(&languages, &params)?;
    let source = settings.default_language();
    let document = text(&params, "document");
    let languages_prop: Vec<Value> = languages.iter().map(|l| language_prop(l)).collect();
    if document.is_empty() {
        let mut documents = Vec::new();
        for (name, data) in ctx.config.list("").await? {
            if name.starts_with(OVERLAY_PREFIX) {
                continue;
            }
            let members = ctx.config.translatable(&name, &data);
            if members.is_empty() {
                continue;
            }
            let overlay = ctx
                .config_translations
                .overlay(&language.code, &name)
                .await?;
            let translated = members
                .iter()
                .filter(|member| overlay.texts.contains_key(&member.key))
                .count();
            documents.push(json!({
                "name": name,
                "family": family(&name),
                "title": title(&name, &members, &data),
                "texts": members.len(),
                "translated": translated,
            }));
        }
        return inertia
            .render(
                "Admin/ConfigTranslation/Index",
                Props::new()
                    .value("target", language_prop(language))
                    .value("languages", languages_prop)
                    .value("source", language_prop(source))
                    .value("documents", documents),
            )
            .await;
    }
    if document.starts_with(OVERLAY_PREFIX) {
        return Err(Error::not_found("configuration document").into());
    }
    let data = ctx
        .config
        .get(&document)
        .await
        .ok()
        .flatten()
        .ok_or_else(|| Error::not_found("configuration document"))?;
    let members = ctx.config.translatable(&document, &data);
    if members.is_empty() {
        return Err(Error::not_found("configuration document").into());
    }
    let overlay = ctx
        .config_translations
        .overlay(&language.code, &document)
        .await?;
    let rows: Vec<Row> = members
        .iter()
        .map(|member| Row {
            key: member.key.clone(),
            kind: member.kind,
            max_chars: member.max_chars,
            original: member.original(&data).unwrap_or_default().to_owned(),
            format: member.format(&data).map(str::to_owned),
            translation: overlay.texts.get(&member.key).cloned().unwrap_or_default(),
        })
        .collect();
    inertia
        .render(
            "Admin/ConfigTranslation/Edit",
            Props::new()
                .value("document", &document)
                .value("family", family(&document))
                .value("title", title(&document, &members, &data))
                .value("target", language_prop(language))
                .value("languages", languages_prop)
                .value("source", language_prop(source))
                .value("rows", rows),
        )
        .await
}

/// `{ language, document, texts: { key: text } }`: every translated text of one document.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    language: String,
    document: String,
    #[serde(default)]
    texts: BTreeMap<String, String>,
}

/// `PUT /admin/config-translation`: store the translation of one document into one language.
pub async fn save(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let change: Change = input.parse()?;
    configuration::save(
        &ctx,
        &principal.actor(),
        &change.language,
        &change.document,
        change.texts,
    )
    .await?;
    let back = format!(
        "{INDEX}?language={}&document={}",
        urlencode(&change.language),
        urlencode(&change.document)
    );
    done(
        &inertia,
        &session,
        msg!("admin-config-translation-saved"),
        &back,
    )
    .await
}

/// `text` safe in a query string (letters, digits, `-`, `_` and `.` kept).
fn urlencode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_titles_and_query_values() {
        assert_eq!(family("subtype.content.article"), "subtype");
        assert_eq!(family("system.site"), "system");
        let data = json!({ "label": "Article", "name": "article" });
        let mut members = corlith_entity::Members::new(&data);
        members.line(
            "label",
            corlith_entity::config_translation::pointer(&["label"]),
            10,
        );
        assert_eq!(title("x", &members.finish(), &data), "Article");
        assert_eq!(title("x", &[], &data), "x");
        assert_eq!(urlencode("menu.main"), "menu.main");
        assert_eq!(urlencode("a&b=c"), "a%26b%3Dc");
    }
}
