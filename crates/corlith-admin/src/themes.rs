//! `Admin/Themes/Index` (installed themes, the site's theme, previews) and
//! `Admin/Themes/Settings` (a theme's colours, fonts, options and logo).
//!
//! Theme packages are installed, reviewed, enabled, switched between versions and removed
//! through the plugin endpoints (`/admin/plugins…`, which return here for a theme): one
//! lifecycle for every package. What only themes have is here: choosing the site's theme,
//! previewing one in the current session, and the settings.

use axum::extract::{Path, State};
use axum::response::Response;
use corlith_core::{Error, Identifier, msg};
use corlith_http::session::{self as flash, Flash, Session};
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::themes::{self, THEMES_ADMINISTER, changes};
use corlith_kernel::{AppContext, Input, Principal};
use corlith_theme::settings::{MIN_TEXT_CONTRAST, TEXT_PAIRS, ThemeSettings, contrast};
use corlith_theme::spec::{COLOUR_TOKENS, FONT_TOKENS, OptionKind};
use corlith_theme::{PageKind, ThemeSpec};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::permissions::PLUGIN_ADMINISTER;
use crate::plugins::{PluginInfo, max_upload_bytes, storage};
use crate::support::{admin, done, parse_name};

/// The themes page.
pub const INDEX: &str = "/admin/themes";
/// Most images offered as a logo or an icon.
const LOGO_CHOICES: u64 = 100;

/// The public raster images of the library, newest first: what a logo or the site's icon is
/// chosen from.
pub(crate) async fn public_images(ctx: &AppContext) -> corlith_core::Result<Vec<Value>> {
    let page = ctx.media.files().list(None, 0, LOGO_CHOICES).await?;
    Ok(page
        .files
        .iter()
        .filter(|file| {
            file.visibility == corlith_media::Visibility::Public
                && corlith_media::RasterFormat::from_mime(&file.mime).is_some()
        })
        .map(|file| {
            json!({
                "id": file.id,
                "filename": file.filename,
                "url": format!("/files/{}", file.id),
                "width": file.width,
                "height": file.height,
            })
        })
        .collect())
}

/// One installed theme as the themes page shows it.
#[derive(Debug, Serialize)]
struct ThemeRow {
    /// The package as the plugins page describes one (status, trust, versions, review,
    /// candidate): the same consent and lifecycle.
    package: PluginInfo,
    /// The site uses it.
    used: bool,
    /// This session previews it.
    previewing: bool,
    /// It is running and compiles: it can be chosen and previewed.
    usable: bool,
    /// Why it cannot be used (its compile problems); empty when usable or not running.
    problems: Vec<String>,
    zones: Vec<&'static str>,
    arrangements: serde_json::Map<String, Value>,
    stylesheets: Vec<String>,
    fonts: Vec<String>,
    options: Vec<String>,
}

fn messages(error: &Error) -> Vec<String> {
    match error {
        Error::Validation(errors) => errors
            .iter()
            .flat_map(|(_, messages)| messages.iter().cloned())
            .flat_map(|message| message.lines().map(str::to_owned).collect::<Vec<_>>())
            .collect(),
        error => vec![error.public_message()],
    }
}

fn arrangements(spec: &ThemeSpec) -> serde_json::Map<String, Value> {
    PageKind::ALL
        .into_iter()
        .map(|kind| (kind.name().to_owned(), json!(spec.arrangement(kind).name())))
        .collect()
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    session: Session,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, THEMES_ADMINISTER)?;
    let site = ctx.themes.site_theme().await?;
    let previewing = themes::previewing(&session).await;
    let mut rows = Vec::new();
    for overview in ctx.plugins.overview().await? {
        let manifest = &overview.plugin.manifest;
        if !manifest.is_theme() {
            continue;
        }
        let id = overview.plugin.id.clone();
        let (usable, problems) = match ctx.themes.compiled(&id).await {
            Ok(_) => (true, Vec::new()),
            // Enabled but not running (its files changed, its signer was revoked, …): why.
            Err(Error::NotFound(_))
                if overview.plugin.status == corlith_plugin::PluginStatus::Enabled =>
            {
                (
                    false,
                    vec![overview.plugin.held.clone().unwrap_or_else(|| {
                        corlith_core::Text::from(msg!("admin-themes-not-running")).current()
                    })],
                )
            }
            Err(Error::NotFound(_)) => (false, Vec::new()),
            Err(error) => (false, messages(&error)),
        };
        let spec = manifest.theme.clone().unwrap_or_default();
        let storage = storage(&ctx, &id).await?;
        let removal = ctx.plugins.removal(&id).await?;
        let recoverable = ctx.plugins.recoverable(&id).await?;
        rows.push(ThemeRow {
            package: PluginInfo::new(&overview, storage, &ctx.config, removal, &recoverable),
            used: site.active.as_ref() == Some(&id),
            previewing: previewing.as_deref() == Some(id.as_str()),
            usable,
            problems,
            zones: spec.zones.iter().map(|zone| zone.name()).collect(),
            arrangements: arrangements(&spec),
            stylesheets: spec.stylesheets.clone(),
            fonts: spec.fonts.iter().map(|font| font.family.clone()).collect(),
            options: spec
                .options
                .values()
                .map(|option| option.title.clone())
                .collect(),
        });
    }
    inertia
        .render(
            "Admin/Themes/Index",
            Props::new()
                .value("themes", rows)
                .value("site_theme", site.active)
                .value("previewing", previewing)
                .value("can_manage_packages", principal.can(PLUGIN_ADMINISTER))
                .value("allow_unsigned", ctx.settings.plugins.allow_unsigned)
                .value("max_upload_bytes", max_upload_bytes(&ctx)),
        )
        .await
}

/// `{ theme }`: the site's theme (`null`: the built-in look).
#[derive(Debug, Deserialize)]
pub struct UseInput {
    #[serde(default)]
    theme: Option<String>,
}

/// `PUT /admin/themes/site`.
pub async fn use_theme(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, THEMES_ADMINISTER)?;
    let input: UseInput = input.parse()?;
    let theme =
        match input.theme.as_deref().filter(|theme| !theme.is_empty()) {
            Some(theme) => Some(Identifier::new(theme).map_err(|_| {
                Error::invalid("theme", msg!("admin-themes-unknown", theme = theme))
            })?),
            None => None,
        };
    changes::use_theme(&ctx, &principal.actor(), theme.as_ref()).await?;
    done(
        &inertia,
        &session,
        match &theme {
            Some(theme) => msg!("admin-themes-used-notice", theme = theme.as_str()),
            None => msg!("admin-themes-built-in-notice"),
        },
        INDEX,
    )
    .await
}

/// `POST /admin/themes/{id}/preview`: show the theme on the public pages of this session.
pub async fn preview(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, THEMES_ADMINISTER)?;
    let id = parse_name(&id)?;
    themes::start_preview(&ctx, &principal, &session, &id).await?;
    flash::flash(
        &session,
        Flash::info(msg!("admin-themes-previewing-notice", theme = id.as_str())),
    )
    .await?;
    Ok(inertia.redirect("/"))
}

/// `DELETE /admin/themes/preview`: end this session's preview.
pub async fn end_preview(
    principal: Principal,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    principal.require(crate::permissions::ADMIN_ACCESS)?;
    themes::stop_preview(&session).await?;
    done(
        &inertia,
        &session,
        msg!("admin-themes-preview-ended"),
        INDEX,
    )
    .await
}

#[derive(Debug, Serialize)]
struct TokenView {
    name: &'static str,
    kind: &'static str,
    default: String,
    value: String,
    /// A colour's value in the dark set before the site's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    dark_default: Option<String>,
}

#[derive(Debug, Serialize)]
struct OptionView {
    name: String,
    title: String,
    description: String,
    kind: &'static str,
    choices: Vec<String>,
    default: Value,
    value: Value,
}

#[derive(Debug, Serialize)]
struct PairView {
    foreground: &'static str,
    background: &'static str,
    ratio: f64,
}

/// `GET /admin/themes/{id}/settings` (a running theme).
pub async fn settings(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, THEMES_ADMINISTER)?;
    let id = parse_name(&id)?;
    let theme = match ctx.themes.compiled(&id).await {
        Ok(theme) => theme,
        Err(Error::NotFound(_)) => return Err(Error::not_found("page").into()),
        Err(error) => return Err(error.into()),
    };
    let stored = ctx.themes.settings(&id).await?;
    let spec = &theme.spec;
    let effective = stored.effective_tokens(spec);
    let dark_defaults = spec.dark_defaults();
    let tokens: Vec<TokenView> = COLOUR_TOKENS
        .iter()
        .map(|name| (*name, "colour"))
        .chain(FONT_TOKENS.iter().map(|name| (*name, "font")))
        .map(|(name, kind)| TokenView {
            name,
            kind,
            default: spec.tokens.get(name).unwrap_or_default().to_owned(),
            value: effective.get(name).unwrap_or_default().to_owned(),
            dark_default: (kind == "colour")
                .then(|| dark_defaults.get(name).unwrap_or_default().to_owned()),
        })
        .collect();
    let options_in_force = stored.effective_options(spec);
    let options: Vec<OptionView> = spec
        .options
        .iter()
        .map(|(name, option)| OptionView {
            name: name.to_string(),
            title: option.title.clone(),
            description: option.description.clone(),
            kind: match option.kind {
                OptionKind::Choice => "choice",
                OptionKind::Boolean => "boolean",
            },
            choices: option.choices.iter().map(ToString::to_string).collect(),
            default: option.default_value(),
            value: options_in_force
                .get(name)
                .cloned()
                .unwrap_or_else(|| option.default_value()),
        })
        .collect();
    let pairs: Vec<PairView> = TEXT_PAIRS
        .iter()
        .map(|(foreground, background)| PairView {
            foreground,
            background,
            ratio: contrast(
                effective.get(foreground).unwrap_or_default(),
                effective.get(background).unwrap_or_default(),
            )
            .map_or(0.0, |ratio| (ratio * 100.0).floor() / 100.0),
        })
        .collect();
    let images = public_images(&ctx).await?;
    inertia
        .render(
            "Admin/Themes/Settings",
            Props::new()
                // Not `theme`: that is the shared prop of public pages.
                .value(
                    "package",
                    json!({ "id": theme.id, "version": theme.version }),
                )
                .value("tokens", tokens)
                // The site's own dark colours, and whether the theme brings a dark set.
                .value("dark", stored.dark.clone())
                .value("dark_declared", !spec.dark.is_empty())
                .value("fonts", spec.font_choices())
                .value("options", options)
                .value("pairs", pairs)
                .value("minimum_contrast", MIN_TEXT_CONTRAST)
                .value("logo", stored.logo.clone())
                .value("images", images),
        )
        .await
}

/// `PUT /admin/themes/{id}/settings { tokens, options, logo }`.
pub async fn save_settings(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, THEMES_ADMINISTER)?;
    let id = parse_name(&id)?;
    let settings: ThemeSettings = input.parse()?;
    changes::save_settings(&ctx, &principal.actor(), &id, settings).await?;
    done(
        &inertia,
        &session,
        msg!("admin-themes-settings-saved", theme = id.as_str()),
        &format!("{INDEX}/{id}/settings"),
    )
    .await
}
