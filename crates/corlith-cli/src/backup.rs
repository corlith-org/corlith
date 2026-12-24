//! `backup create|verify|show|sanitise` and `restore`. Thin: `corlith-backup` does the work, and
//! what was done with the site is audited as the command-line operator.

use std::path::Path;

use corlith_backup::{Archive, Key, Manifest, Options, Site};
use corlith_core::{Error, Result};
use corlith_db::Db;
use corlith_db::schema::Migration;
use corlith_kernel::backup::{self as kernel, Act};
use corlith_kernel::governance::Actor;
use corlith_kernel::search;
use corlith_kernel::tools::OperatorKey;
use serde_json::{Value, json};

use crate::{BackupCommand, BackupKey, Environment, Io, RestoreCommand};

/// The key in `file`, or the one of the settings.
fn key(env: &Environment, file: Option<&Path>) -> Result<Option<Key>> {
    let text = match file {
        Some(file) => std::fs::read_to_string(file)
            .map_err(|error| Error::storage(format!("{}: {error}", file.display())))?,
        None => match &env.settings.backup.key {
            Some(key) => key.expose().to_owned(),
            None => return Ok(None),
        },
    };
    Key::from_hex(&text).map(Some)
}

fn open(env: &Environment, file: &Path, options: &BackupKey) -> Result<Archive> {
    let key = key(env, options.key_file.as_deref())?;
    Archive::open(file, key.as_ref(), options.unencrypted)
}

/// The site's database, as the owner of its schema when `owner` asks for that.
async fn database(env: &Environment, owner: bool) -> Result<Db> {
    if let Some(db) = &env.db {
        return Ok(db.clone());
    }
    let mut settings = env.settings.database.clone();
    if owner && let Some(url) = settings.owner_url.take() {
        settings.url = url;
    }
    Db::connect(&settings).await
}

pub async fn run(
    command: BackupCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    match command {
        BackupCommand::Create { file, key_file } => {
            env.settings.validate()?;
            let key = key(env, key_file.as_deref())?;
            let migrations = env.builder().migrations()?;
            let db = database(env, false).await?;
            let site = Site {
                settings: &env.settings,
                db: &db,
                migrations: &migrations,
            };
            let made = corlith_backup::create(&site, &file, key.as_ref()).await?;
            io.line(format!("Wrote {}", file.display()))?;
            describe(io, &made.manifest, &made.digest, key.is_some())?;
            if key.is_none() {
                io.line(
                    "It is NOT encrypted: whoever has the file has the whole site, password \
                     hashes and private files too. Set backup.key to encrypt backups.",
                )?;
            }
            if made.pending > 0 {
                return io.line(format!(
                    "Not recorded in the audit log: {} migration(s) of this release are pending, \
                     and a backup does not apply them.",
                    made.pending
                ));
            }
            let detail = json!({
                "digest": made.digest,
                "encrypted": key.is_some(),
                "rows": rows(&made.manifest),
                "files": made.manifest.files.count,
                "missing_files": made.manifest.missing_files,
            });
            record(env, operator, Act::Create, detail).await
        }
        BackupCommand::Verify { file, key } => {
            let mut archive = open(env, &file, &key)?;
            corlith_backup::verify(&mut archive)?;
            io.line(format!(
                "{} is whole: nothing is damaged or missing.",
                file.display()
            ))?;
            describe(
                io,
                archive.manifest(),
                archive.digest(),
                archive.encrypted(),
            )
        }
        BackupCommand::Show { file, key, json } => {
            let archive = open(env, &file, &key)?;
            if json {
                let text = serde_json::to_string_pretty(archive.manifest());
                return io.line(text.map_err(Error::internal)?);
            }
            describe(
                io,
                archive.manifest(),
                archive.digest(),
                archive.encrypted(),
            )?;
            io.line("Only the manifest was read. corlith backup verify reads all of it.")
        }
        BackupCommand::Sanitise {
            file,
            out,
            key: options,
            out_key_file,
        } => {
            let mut archive = open(env, &file, &options)?;
            let out_key = out_key_file
                .as_deref()
                .map(|file| key(env, Some(file)))
                .transpose()?
                .flatten();
            let migrations = env.builder().migrations()?;
            let copy =
                corlith_backup::sanitise(&mut archive, &migrations, &out, out_key.as_ref()).await?;
            io.line(format!("Wrote {}", out.display()))?;
            describe(io, &copy.manifest, &copy.digest, out_key.is_some())?;
            for table in &copy.unclassified {
                io.line(format!(
                    "{table} is empty in the copy: this release does not know what it holds."
                ))?;
            }
            io.line(
                "Accounts have new names, addresses and passwords nobody knows: after restoring \
                 the copy, make yourself one with corlith user create. What people wrote into \
                 public content is still there: read docs/guide/self-hosting.md before you pass \
                 the copy on.",
            )?;
            let detail = json!({
                "from": archive.digest(),
                "digest": copy.digest,
                "encrypted": out_key.is_some(),
            });
            record_if_there(env, io, operator, &migrations, detail).await
        }
    }
}

/// Record the copy in the audit log of this machine's site, if it has one that can be opened as
/// it is.
async fn record_if_there(
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
    migrations: &[Migration],
    detail: Value,
) -> Result<()> {
    let applied = async {
        let db = database(env, false).await?;
        let site = Site {
            settings: &env.settings,
            db: &db,
            migrations,
        };
        site.applied().await
    }
    .await;
    match applied {
        Ok(Some(applied)) if applied.len() == migrations.len() => {
            record(env, operator, Act::Sanitise, detail).await
        }
        Ok(None) => io.line("Not recorded in an audit log: there is no site here."),
        Ok(Some(_)) => {
            io.line("Not recorded in the audit log: the site here has pending migrations.")
        }
        Err(error) => io.line(format!("Not recorded in an audit log: {error}")),
    }
}

async fn record(env: &Environment, operator: &OperatorKey, act: Act, detail: Value) -> Result<()> {
    let unrecorded = |error: Error| {
        Error::internal(format!(
            "the file was written, but the audit log has no record of it: {error}"
        ))
    };
    let setup = env.setup().await.map_err(unrecorded)?;
    kernel::record(setup.context(), &Actor::operator(operator), act, detail)
        .await
        .map_err(unrecorded)
}

pub async fn restore(
    command: RestoreCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    env.settings.validate()?;
    let mut archive = open(env, &command.file, &command.key)?;
    let migrations = env.builder().migrations()?;
    let db = database(env, true).await?;
    let site = Site {
        settings: &env.settings,
        db: &db,
        migrations: &migrations,
    };
    let options = Options {
        replace: command.replace,
        keep_api_tokens: command.keep_api_tokens,
        keep_jobs: command.keep_jobs,
        files_to: command.files_to,
    };
    let done = corlith_backup::restore(&site, &mut archive, &options).await?;
    io.line(format!(
        "Restored {} rows in {} tables, {} files and {} plugin files.",
        done.rows, done.tables, done.files, done.plugin_files
    ))?;
    for problem in &done.unfinished {
        io.line(format!("NOT finished: {problem}"))?;
    }
    if done.needs_ledger_key {
        io.line(
            "The backup has plugins, and this server has no key for their ledger: put the old \
             site's key in plugins.ledger_key, or its .ledger-key into the plugin directory. \
             Until then the plugins are held.",
        )?;
    }
    if done.replaced {
        io.line("Files only the replaced site had are still in its storage.")?;
    }

    // The site opens as it does at every start: migrations since the backup are applied now.
    let after = async {
        let setup = env.setup().await?;
        let ctx = setup.context();
        let detail = json!({
            "digest": archive.digest(),
            "encrypted": archive.encrypted(),
            "created": archive.manifest().created,
            "sanitised": archive.manifest().sanitised,
            "replaced": done.replaced,
            "api_tokens_kept": options.keep_api_tokens,
            "jobs_kept": options.keep_jobs,
            "unfinished": done.unfinished.len(),
        });
        let actor = Actor::operator(operator);
        kernel::record(ctx, &actor, Act::Restore, detail).await?;
        search::rebuild_as(ctx, &actor).await
    };
    let indexed = after.await.map_err(|error| {
        Error::conflict(format!(
            "the backup is restored, but opening the site, recording the restore in the audit \
             log or rebuilding the search index failed: {error}. Correct that, then run corlith \
             search rebuild"
        ))
    })?;
    io.line(format!(
        "Everybody has to sign in again. {} {} Indexed {indexed} item row(s) for the search.",
        if options.keep_api_tokens {
            "API tokens still work."
        } else {
            "API tokens are revoked."
        },
        if options.keep_jobs {
            "Waiting jobs will run."
        } else {
            "Waiting jobs are cancelled."
        },
    ))?;
    if done.unfinished.is_empty() {
        Ok(())
    } else {
        Err(Error::conflict(
            "the restore is not finished: see above what is left to do",
        ))
    }
}

fn rows(manifest: &Manifest) -> u64 {
    manifest.tables.iter().map(|table| table.rows).sum()
}

fn describe(io: &mut Io<'_>, manifest: &Manifest, digest: &str, encrypted: bool) -> Result<()> {
    io.line(format!(
        "Corlith {}, {}, taken {}{}{}",
        manifest.corlith,
        manifest.database,
        manifest.created.format("%Y-%m-%d %H:%M:%S UTC"),
        if encrypted {
            ", encrypted"
        } else {
            ", not encrypted"
        },
        if manifest.sanitised {
            ", without personal data"
        } else {
            ""
        },
    ))?;
    io.line(format!(
        "{} rows in {} tables, {} migrations; {} files ({} bytes); {} plugin files ({} bytes)",
        rows(manifest),
        manifest.tables.len(),
        manifest.migrations.len(),
        manifest.files.count,
        manifest.files.bytes,
        manifest.plugins.count,
        manifest.plugins.bytes,
    ))?;
    io.line(format!("Digest: {digest}"))?;
    if !manifest.left_out.is_empty() {
        io.line(format!(
            "Left out, made anew by the site: {}",
            manifest.left_out.join(", ")
        ))?;
    }
    if !manifest.unknown_tables.is_empty() {
        io.line(format!(
            "NOT in it, these tables are not Corlith's: {}",
            manifest.unknown_tables.join(", ")
        ))?;
    }
    if manifest.missing_files > 0 {
        io.line(format!(
            "{} files the database names were not in their storage: {}{}",
            manifest.missing_files,
            manifest.missing.join(", "),
            if manifest.missing_files > manifest.missing.len() as u64 {
                " and more"
            } else {
                ""
            }
        ))?;
    }
    Ok(())
}
