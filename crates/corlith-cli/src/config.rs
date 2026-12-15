//! `config export|import`: the same namespace rules, planner and checks as the admin's
//! configuration archive (`corlith_kernel::config_transfer`), as the command-line
//! operator (full authority; imports are audited through the authority gate).

use std::path::Path;

use corlith_core::Result;
use corlith_entity::ImportSummary;
use corlith_kernel::AppContext;
use corlith_kernel::config_transfer::{self, Documents};
use corlith_kernel::governance::{self, Actor, Source};

use crate::{ConfigCommand, Environment, Io};

pub async fn run(command: ConfigCommand, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    let setup = env.setup().await?;
    match command {
        ConfigCommand::Export { dir } => export(setup.context(), &dir, io).await,
        ConfigCommand::Import { dir, dry_run } => import(setup.context(), &dir, dry_run, io).await,
    }
}

/// Export the portable configuration (site-local documents never leave the site).
pub async fn export(ctx: &AppContext, dir: &Path, io: &mut Io<'_>) -> Result<()> {
    let count = config_transfer::export_to_dir(ctx, &Actor::operator(), dir).await?;
    io.line(format!(
        "Exported {count} configuration documents to {}",
        dir.display()
    ))
}

/// Import `dir` (or, with `dry_run`, only show what would change). Site-local documents
/// are kept as they are, whatever the directory holds.
pub async fn import(ctx: &AppContext, dir: &Path, dry_run: bool, io: &mut Io<'_>) -> Result<()> {
    let documents = Documents::from_dir(dir)?;
    let actor = Actor::operator().via(Source::Import);
    let summary = governance::import_config(ctx, &actor, documents, dry_run).await?;
    if summary.is_empty() {
        return io.line("No changes: the configuration already matches.");
    }
    print_summary(&summary, if dry_run { "would be " } else { "" }, io)?;
    if dry_run {
        io.line("Dry run: nothing was changed.")?;
    }
    Ok(())
}

fn print_summary(summary: &ImportSummary, prefix: &str, io: &mut Io<'_>) -> Result<()> {
    for (names, verb) in [
        (&summary.created, "created"),
        (&summary.updated, "updated"),
        (&summary.deleted, "deleted"),
    ] {
        for name in names {
            io.line(format!("{name}: {prefix}{verb}"))?;
        }
    }
    Ok(())
}
