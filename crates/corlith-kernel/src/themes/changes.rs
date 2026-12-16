//! Changes to the site's theme and to theme settings: under the authority gate's lock, with
//! the permission checked there, in one transaction with the audit record (the release moves
//! the decision epoch and invalidates `kernel:authority`, so no cached page, layout or theme
//! document outlives the change on any instance).

use corlith_core::{Error, MachineName, Result, msg};
use corlith_theme::settings::ThemeSettings;
use serde_json::json;

use super::{
    ACTIVATE, SETTINGS_UPDATE, SITE_DOCUMENT, SiteTheme, THEMES_ADMINISTER, settings_document,
};
use crate::context::AppContext;
use crate::governance::{Actor, Target};

/// Why `theme` cannot be used, keyed `theme`: it is not a running theme, or it does not
/// compile.
pub(crate) async fn usable(
    ctx: &AppContext,
    theme: &MachineName,
) -> Result<std::sync::Arc<corlith_theme::CompiledTheme>> {
    match ctx.themes.compiled(theme).await {
        Ok(compiled) => Ok(compiled),
        Err(Error::NotFound(_)) => Err(Error::invalid(
            "theme",
            msg!("kernel-themes-not-installed", theme = theme.as_str()),
        )),
        Err(Error::Validation(errors)) => Err(Error::invalid(
            "theme",
            msg!(
                "kernel-themes-cannot-be-used",
                theme = theme.as_str(),
                problems = errors
                    .iter()
                    .flat_map(|(_, messages)| messages.iter().map(corlith_core::Text::current))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        )),
        Err(error) => Err(error),
    }
}

/// Make `theme` the site's theme (`None`: the built-in look), as `actor` holding
/// `themes.administer`. Only a running theme that compiles can be chosen (errors keyed
/// `theme`). Audited `theme.activate` with the theme before and after and the version.
pub async fn use_theme(
    ctx: &AppContext,
    actor: &Actor,
    theme: Option<&MachineName>,
) -> Result<SiteTheme> {
    let version = match theme {
        Some(theme) => Some(usable(ctx, theme).await?.version.clone()),
        None => None,
    };
    let after = SiteTheme {
        active: theme.cloned(),
    };
    let lock = ctx.governance.lock().await?;
    lock.require(actor, THEMES_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before: SiteTheme = config
        .get_as::<SiteTheme>(SITE_DOCUMENT)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    config.set_as(SITE_DOCUMENT, &after).await?;
    drop(config);
    lock.record(
        actor,
        ACTIVATE,
        Target::config(SITE_DOCUMENT),
        json!({ "before": before.active, "after": after.active, "version": version }),
    )
    .await?;
    lock.release().await?;
    Ok(after)
}

/// Save the site's settings of `theme` (a running theme), as `actor` holding
/// `themes.administer`. Errors keyed `tokens.<name>`, `tokens` (contrast below WCAG AA),
/// `options.<name>`, `logo` (not a public image of the media library), `theme`. Audited
/// `theme.settings.update` with the settings before and after.
pub async fn save_settings(
    ctx: &AppContext,
    actor: &Actor,
    theme: &MachineName,
    settings: ThemeSettings,
) -> Result<ThemeSettings> {
    let compiled = usable(ctx, theme).await?;
    let mut errors = settings.validate(&compiled.spec);
    if errors.get("logo").is_empty()
        && let Some(logo) = settings.logo.as_deref()
    {
        let public_image = match uuid::Uuid::parse_str(logo) {
            Ok(id) => match ctx.media.files().get(id).await {
                Ok(file) => {
                    file.visibility == corlith_media::Visibility::Public
                        && corlith_media::RasterFormat::from_mime(&file.mime).is_some()
                }
                Err(Error::NotFound(_)) => false,
                Err(error) => return Err(error),
            },
            Err(_) => false,
        };
        if !public_image {
            errors.add("logo", msg!("kernel-themes-logo"));
        }
    }
    errors.into_result()?;
    let document = settings_document(theme);
    let lock = ctx.governance.lock().await?;
    lock.require(actor, THEMES_ADMINISTER).await?;
    let config = ctx.config.on(lock.db());
    let before = config.get(&document).await?;
    config
        .set(
            &document,
            &serde_json::to_value(&settings).map_err(Error::internal)?,
        )
        .await?;
    drop(config);
    lock.record(
        actor,
        SETTINGS_UPDATE,
        Target::config(&document),
        json!({ "theme": theme, "before": before, "after": settings }),
    )
    .await?;
    lock.release().await?;
    Ok(settings)
}
