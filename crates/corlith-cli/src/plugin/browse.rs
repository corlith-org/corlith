//! `plugin search|install <id>|outdated|update`: the plugins this site can browse, on the command
//! line. They read the list the site has; `--look` fetches it anew, and is needed the first time.

use std::sync::Arc;

use corlith_core::{Error, Identifier, Result};
use corlith_kernel::AppContext;
use corlith_kernel::browse::{self, Here, Misfit, Problem, Refused, Shelf, Sort, State};
use corlith_kernel::governance::{Actor, browse as decide};
use corlith_kernel::tools::OperatorKey;
use corlith_plugin::catalogue::Catalogue;

use super::say_installed;
use crate::Io;

/// The list this site has, fetched anew if `look`.
async fn listed(
    ctx: &AppContext,
    look: bool,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<Arc<Catalogue>> {
    let mut shelf = browse::shelf(ctx).await?;
    if look {
        if !shelf.opened {
            if shelf.remote {
                io.line(format!(
                    "Your server fetches the list of plugins from {}. The list is the same for \
                     everyone and nothing about your site is sent, but {} sees your server's \
                     address, and when you install a plugin, which one it is.",
                    shelf.from, shelf.from
                ))?;
            }
            decide::open(ctx, &Actor::operator(operator)).await?;
        }
        browse::look(ctx).await?;
        shelf = browse::shelf(ctx).await?;
    }
    if !shelf.enabled {
        return Err(Error::invalid(
            "plugins.catalogue.enabled",
            "browsing for plugins is switched off in this site's settings",
        ));
    }
    if let Some(problem) = &shelf.problem {
        io.line(format!("WARNING: {}", describe(problem, &shelf)))?;
    }
    if shelf.no_keys {
        return Err(Error::invalid("catalogue", browse::NO_KEYS));
    }
    if shelf.old {
        io.line(
            "WARNING: this list has not been renewed for a long time. Newer versions may be held \
             back from your site.",
        )?;
    }
    let opened = shelf.opened;
    shelf.catalogue.ok_or_else(|| {
        Error::invalid(
            "catalogue",
            if opened {
                "this site has no list of plugins; fetch it with corlith plugin search --look"
            } else {
                "nobody has looked for plugins yet; corlith plugin search --look fetches the list"
            },
        )
    })
}

fn describe(problem: &Problem, shelf: &Shelf) -> String {
    let why = match problem {
        Problem::Unreachable => format!("the list could not be fetched from {}", shelf.from),
        Problem::Refused { why } => format!(
            "the list from {} was refused: {}",
            shelf.from,
            match why {
                Refused::NoKeys => "this site has no key to check it with",
                Refused::NotSigned => "it is not signed by a key this site trusts",
                Refused::Older => "it is older than the one this site has",
                Refused::Changed => "it differs from the one this site has under the same number",
                Refused::Unreadable => "this version of Corlith cannot read it",
            }
        ),
    };
    if shelf.catalogue.is_some() {
        format!("{why}. This is the last good one")
    } else {
        why
    }
}

fn describe_state(state: &State) -> String {
    match state {
        State::Available { version, .. } => version.to_string(),
        State::Installed { installed, .. } => format!("{installed}, installed"),
        State::Update {
            installed,
            version,
            security,
            ..
        } => format!(
            "{installed} installed, {version} is new{}",
            if *security { " (security)" } else { "" }
        ),
        State::Waiting {
            installed, version, ..
        } => format!("{installed} installed, {version} waits here"),
        State::Misfit { misfit } => match misfit {
            Misfit::Interface { needs } => format!("needs a Corlith with plugin interface {needs}"),
            Misfit::Corlith { needs } => format!("needs Corlith {needs}"),
        },
        State::Withdrawn { reason } => format!("withdrawn; the list says: \"{reason}\""),
        State::Untrusted {
            publisher,
            name: Some(name),
        } => format!("by {name}, not by Corlith; this site does not trust their key ({publisher})"),
        State::Untrusted {
            publisher,
            name: None,
        } => {
            format!("this site does not trust its publisher ({publisher})")
        }
    }
}

pub async fn search(
    ctx: &AppContext,
    words: &[String],
    look: bool,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let catalogue = listed(ctx, look, io, operator).await?;
    let here = Here::now(ctx).await?;
    let found = browse::find(&catalogue, &words.join(" "), None, Sort::Best);
    if found.is_empty() {
        return io.line("No plugin found.");
    }
    for entry in found {
        let state = describe_state(&here.state(&catalogue, entry));
        io.line(format!("{} ({state})", entry.id))?;
        io.line(format!("  {}: {}", entry.name, entry.summary))?;
    }
    Ok(())
}

pub async fn install(
    ctx: &AppContext,
    id: &Identifier,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let catalogue = listed(ctx, false, io, operator).await?;
    let entry = catalogue.find(id).ok_or_else(|| {
        Error::not_found(format!(
            "plugin `{id}` in this site's list (for a file, write ./{id})"
        ))
    })?;
    let here = Here::now(ctx).await?;
    let state = here.state(&catalogue, entry);
    let version = match &state {
        State::Available { version, .. } => version,
        State::Update { .. } => {
            let hint =
                format!("{id} is installed; corlith plugin update {id} brings the new version");
            return Err(Error::conflict(hint));
        }
        other => return Err(Error::conflict(format!("{id}: {}", describe_state(other)))),
    };
    if let Some(release) = entry.release(version) {
        for (needed, range) in &release.needs {
            if here.installed(needed).is_none() {
                io.line(format!("It needs {needed} {range}, which is not installed"))?;
            }
        }
        for other in release.uses.keys() {
            if here.installed(other).is_none() {
                io.line(format!(
                    "It works together with {other}, which is not installed"
                ))?;
            }
        }
    }
    let installed = decide::install(ctx, &Actor::operator(operator), id, version).await?;
    say_installed(ctx, &installed, io).await
}

pub async fn outdated(
    ctx: &AppContext,
    look: bool,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    listed(ctx, look, io, operator).await?;
    let news = browse::news(ctx).await?;
    if news.is_empty() {
        return io.line("Every installed plugin in the list is up to date.");
    }
    for one in &news.withdrawn {
        io.line(format!(
            "{} {} WAS WITHDRAWN. The list says: \"{}\"",
            one.id, one.version, one.withdrawn.reason
        ))?;
    }
    for (some, waits) in [(&news.updates, false), (&news.waiting, true)] {
        for one in some {
            io.line(format!(
                "{} {} -> {}{}{}",
                one.id,
                one.installed,
                one.version,
                if one.security { " (security)" } else { "" },
                if waits {
                    ", fetched and waiting (plugin review --candidate)"
                } else {
                    ""
                }
            ))?;
        }
    }
    Ok(())
}

pub async fn update(
    ctx: &AppContext,
    id: &Identifier,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let catalogue = listed(ctx, false, io, operator).await?;
    let entry = catalogue
        .find(id)
        .ok_or_else(|| Error::not_found(format!("plugin `{id}` in this site's list")))?;
    match Here::now(ctx).await?.state(&catalogue, entry) {
        State::Update { version, .. } => {
            let installed = decide::install(ctx, &Actor::operator(operator), id, &version).await?;
            say_installed(ctx, &installed, io).await
        }
        State::Available { .. } => Err(Error::not_found(format!("installed plugin `{id}`"))),
        other => io.line(format!(
            "{id}: {}. Nothing to fetch",
            describe_state(&other)
        )),
    }
}
