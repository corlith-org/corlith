//! `design check`: what the designed pages are made of, and which have problems.

use corlith_core::{Error, Result};
use corlith_kernel::design::survey::{self, Wrong};

use crate::{Environment, Io};

fn said(wrong: Wrong) -> &'static str {
    match wrong {
        Wrong::Unreadable => "cannot be read",
        Wrong::Newer => "was designed with a newer version",
        Wrong::NotCompiled => "has a design that cannot be shown",
        Wrong::FileMissing => "shows a file that is gone",
        Wrong::PieceMissing => "has a part of a plugin that does not run",
        Wrong::ItemMissing => "shows or links an item that is gone",
    }
}

pub async fn check(env: &Environment, io: &mut Io<'_>) -> Result<()> {
    let setup = env.setup().await?;
    let survey = survey::survey_all(setup.context()).await?;
    io.line(format!("{} designed field(s).", survey.pages))?;
    for (kind, used) in &survey.kinds {
        io.line(format!(
            "  {kind}: {} on {} page(s)",
            used.parts, used.pages
        ))?;
    }
    for problem in &survey.problems {
        let place = &problem.place;
        let wrong: Vec<&str> = problem.wrong.iter().map(|wrong| said(*wrong)).collect();
        io.line(format!(
            "{} {} \u{201c}{}\u{201d} ({}, {}): {}",
            place.entity_type,
            place.id,
            place.title,
            place.language,
            place.field,
            wrong.join("; ")
        ))?;
    }
    if survey.broken == 0 {
        return io.line("No problems.");
    }
    Err(Error::conflict(format!(
        "{} page(s) have problems",
        survey.broken
    )))
}
