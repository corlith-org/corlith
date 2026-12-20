//! `theme check|list|use|settings`.
//!
//! A theme is a package: `corlith plugin pack|verify|install|review|enable|approve|reject|
//! versions|activate|rollback|disable|uninstall` manage theme packages exactly as plugin
//! packages (the same signatures, publisher pins, review and staging). These commands add
//! what only themes have.

use std::fs;
use std::path::Path;

use corlith_core::{Error, Identifier, Result};
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use corlith_kernel::themes::{self, changes};
use corlith_plugin::{Package, PackageKind};
use corlith_theme::settings::ThemeSettings;

use crate::{Environment, Io, ThemeCommand};
use corlith_kernel::tools::OperatorKey;

pub async fn run(
    command: ThemeCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    match command {
        ThemeCommand::Check { path } => check(&path, io),
        ThemeCommand::List => list(env.setup().await?.context(), io).await,
        ThemeCommand::Use { id, built_in } => {
            let setup = env.setup().await?;
            let id = match (id, built_in) {
                (Some(id), false) => Some(theme_id(&id)?),
                (None, true) => None,
                _ => {
                    return Err(Error::invalid(
                        "theme",
                        "name a theme, or pass --built-in for the built-in look",
                    ));
                }
            };
            use_theme(setup.context(), id.as_ref(), io, operator).await
        }
        ThemeCommand::Settings { id, file } => {
            let setup = env.setup().await?;
            settings(
                setup.context(),
                &theme_id(&id)?,
                file.as_deref(),
                io,
                operator,
            )
            .await
        }
    }
}

fn theme_id(id: &str) -> Result<Identifier> {
    Identifier::new(id).map_err(|_| Error::invalid("theme", format!("`{id}` is not a theme id")))
}

/// `theme check <dir|package>`: everything an install checks of a theme, without a site.
pub fn check(path: &Path, io: &mut Io<'_>) -> Result<()> {
    let package = if path.is_dir() {
        Package::from_dir(path)?
    } else {
        Package::from_archive(
            &fs::read(path)
                .map_err(|error| Error::invalid("path", format!("{}: {error}", path.display())))?,
        )?
    };
    if package.manifest.kind != PackageKind::Theme {
        return Err(Error::invalid(
            "package",
            "this is a plugin package; theme packages declare `kind = \"theme\"`",
        ));
    }
    themes::check_package(&package)?;
    io.line(format!(
        "{} {}: the theme passes every check ({} files)",
        package.manifest.id,
        package.manifest.version,
        package.assets().len()
    ))
}

/// `theme list`: installed themes, which one the site uses and why one cannot be used.
pub async fn list(ctx: &AppContext, io: &mut Io<'_>) -> Result<()> {
    let site = ctx.themes.site_theme().await?;
    let mut any = false;
    for plugin in ctx.plugins.list().await? {
        if !plugin.manifest.is_theme() {
            continue;
        }
        any = true;
        let used = site.active.as_ref() == Some(&plugin.id);
        let state = match ctx.themes.compiled(&plugin.id).await {
            Ok(_) => "ready".to_owned(),
            Err(Error::NotFound(_)) => "not enabled".to_owned(),
            Err(error) => format!("cannot be used: {error}"),
        };
        io.line(format!(
            "{}{} {} ({:?}, {state})",
            if used { "* " } else { "  " },
            plugin.id,
            plugin.version,
            plugin.status
        ))?;
    }
    if !any {
        io.line("No theme is installed.")?;
    }
    io.line(match &site.active {
        Some(id) => format!("The site uses `{id}`."),
        None => "The site uses the built-in look.".to_owned(),
    })
}

/// `theme use <id>` / `theme use --built-in`: the site's theme (audited `theme.activate`).
pub async fn use_theme(
    ctx: &AppContext,
    id: Option<&Identifier>,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    changes::use_theme(ctx, &Actor::operator(operator), id).await?;
    io.line(match id {
        Some(id) => format!("The site now uses `{id}`."),
        None => "The site now uses the built-in look.".to_owned(),
    })
}

/// `theme settings <id> [--file settings.json]`: show the settings, or replace them with the
/// file's (checked like the admin's form; audited `theme.settings.update`).
pub async fn settings(
    ctx: &AppContext,
    id: &Identifier,
    file: Option<&Path>,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let settings = match file {
        Some(file) => {
            let text = fs::read_to_string(file)
                .map_err(|error| Error::invalid("file", format!("{}: {error}", file.display())))?;
            let settings: ThemeSettings = serde_json::from_str(&text)
                .map_err(|error| Error::invalid("file", format!("not theme settings: {error}")))?;
            changes::save_settings(ctx, &Actor::operator(operator), id, settings).await?
        }
        None => ctx.themes.settings(id).await?,
    };
    io.line(serde_json::to_string_pretty(&settings).map_err(Error::internal)?)
}
