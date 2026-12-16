//! `Admin/Interface/Index`: the interface's messages, searchable, and the site's overrides of
//! them per language (the restricted `interface.override`, through the authority gate).

use std::collections::BTreeMap;

use axum::extract::{Query, State};
use axum::response::Response;
use corlith_core::{Error, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_i18n::{ENGLISH, Scope, reveal_invisible, source_of};
use corlith_kernel::language::interface::{self, INTERFACE_OVERRIDE};
use corlith_kernel::{AppContext, Input, Principal};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::permissions::ADMIN_ACCESS;
use crate::support::{Params, done, offset, text};

/// The interface page.
pub const INDEX: &str = "/admin/interface";
/// Messages per page.
const PAGE: usize = 50;

/// One message as the page shows it.
#[derive(Debug, Serialize)]
struct Row {
    id: String,
    scope: &'static str,
    english: String,
    translation: Option<String>,
    #[serde(rename = "override")]
    overridden: Option<String>,
    override_revealed: Option<String>,
}

/// Every message (not terms): id → (scope, English source, `language`'s source), from the
/// framework's catalogues and the packages'.
fn messages(ctx: &AppContext, language: &str) -> BTreeMap<String, (Scope, String, Option<String>)> {
    let framework = corlith_i18n::framework();
    let packages = ctx.interface.packages();
    let mut known = BTreeMap::new();
    let english = framework.catalogues(ENGLISH).iter().chain(
        packages
            .iter()
            .filter(|(code, _)| code == ENGLISH)
            .map(|(_, checked)| checked),
    );
    for checked in english {
        for id in checked.ids().into_iter().filter(|id| !id.starts_with('-')) {
            let source = source_of(&checked.resource, &id).unwrap_or_default();
            known.insert(id, (checked.scope, source, None));
        }
    }
    let own = framework.catalogues(language).iter().chain(
        packages
            .iter()
            .filter(|(code, _)| code == language)
            .map(|(_, checked)| checked),
    );
    for checked in own {
        for id in checked.ids() {
            if let Some(entry) = known.get_mut(&id) {
                entry.2 = source_of(&checked.resource, &id);
            }
        }
    }
    known
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    Query(params): Query<Params>,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    principal.require(INTERFACE_OVERRIDE)?;
    let settings = ctx.languages.settings().await?;
    let chosen = text(&params, "language");
    let language = settings
        .language(&chosen)
        .unwrap_or_else(|| settings.default_language())
        .clone();
    let q = text(&params, "q").to_lowercase();
    let overridden_only = !text(&params, "overridden").is_empty();
    let overrides = ctx.interface.overrides(&language.code).await?;
    let rows: Vec<Row> = messages(&ctx, &language.code)
        .into_iter()
        .map(|(id, (scope, english, translation))| {
            let overridden = overrides.messages.get(&id).cloned();
            Row {
                scope: scope.as_str(),
                english: reveal_invisible(&english),
                translation: if language.code == ENGLISH {
                    Some(reveal_invisible(&english))
                } else {
                    translation.as_deref().map(reveal_invisible)
                },
                override_revealed: overridden.as_deref().map(reveal_invisible),
                overridden,
                id,
            }
        })
        .filter(|row| !overridden_only || row.overridden.is_some())
        .filter(|row| {
            q.is_empty()
                || [
                    Some(&row.id),
                    Some(&row.english),
                    row.translation.as_ref(),
                    row.overridden.as_ref(),
                ]
                .into_iter()
                .flatten()
                .any(|text| text.to_lowercase().contains(&q))
        })
        .collect();
    let total = rows.len();
    let start = usize::try_from(offset(&params))
        .unwrap_or(usize::MAX)
        .min(total);
    let page: Vec<Row> = rows.into_iter().skip(start).take(PAGE).collect();
    let languages: Vec<_> = settings
        .languages
        .iter()
        .map(|language| {
            json!({ "code": language.code, "name": language.name, "dir": language.direction.as_str() })
        })
        .collect();
    inertia
        .render(
            "Admin/Interface/Index",
            Props::new()
                .value("interface_language", &language.code)
                .value("languages", languages)
                .value("q", text(&params, "q"))
                .value("overridden_only", overridden_only)
                .value("rows", page)
                .value("total", total)
                .value("limit", PAGE)
                .value("offset", start),
        )
        .await
}

/// `{ language, id, text }`: an override (empty text removes it).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    language: String,
    id: String,
    #[serde(default)]
    text: String,
}

pub async fn save(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let change: Change = input.parse()?;
    if change.id.len() > 200 {
        return Err(Error::invalid("id", msg!("catalogue-override-unknown", id = "")).into());
    }
    let mut overrides = ctx.interface.overrides(&change.language).await?;
    if change.text.trim().is_empty() {
        overrides.messages.remove(&change.id);
    } else {
        overrides
            .messages
            .insert(change.id.clone(), change.text.trim().to_owned());
    }
    interface::save_overrides(&ctx, &principal.actor(), &change.language, overrides).await?;
    let back = format!(
        "{INDEX}?language={}&q={}",
        urlencode(&change.language),
        urlencode(&change.id)
    );
    done(
        &inertia,
        &session,
        msg!("admin-interface-saved", id = change.id),
        &back,
    )
    .await
}

/// `text` safe in a query string (letters, digits and `-` kept; everything else escaped).
fn urlencode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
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
    fn query_values_are_escaped() {
        assert_eq!(urlencode("pt-br"), "pt-br");
        assert_eq!(urlencode("a&b=c"), "a%26b%3Dc");
    }
}
