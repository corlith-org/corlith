//! `backup create|verify|show|sanitise` and `restore`. Thin: `corlith-backup` does the work, and
//! what was done with the site is audited as the command-line operator.

use std::path::Path;

use corlith_backup::{Archive, Created, Key, Ledger, Manifest, Options, Site};
use corlith_core::{Error, Result};
use corlith_db::Db;
use corlith_db::schema::Migration;
use corlith_kernel::backup::{self as kernel, Act, schedule};
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::plugins::{LEDGER_KEY_FILE, kept_ledger_key};
use corlith_kernel::search;
use corlith_kernel::tools::OperatorKey;
use corlith_plugin::PluginManager;
use corlith_tools::render;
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
    let (own, named) = match &options.key_file {
        // One in the settings that is none is not needed then.
        Some(file) => (key(env, None).ok().flatten(), key(env, Some(file))?),
        None => (key(env, None)?, None),
    };
    Archive::open_for_site(file, own.as_ref(), named.as_ref(), options.unencrypted)
}

/// Print a line. What an archive says of itself is in most of them, so nothing in it reaches the
/// terminal as a control character (sixty-ninth review BJ4).
fn say(io: &mut Io<'_>, text: impl std::fmt::Display) -> Result<()> {
    io.line(render::printable(&text.to_string()))
}

/// `error` as [`say`] would print it: names in an archive are in the texts of errors too.
fn said(error: Error) -> Error {
    let whole = error.to_string();
    if render::printable(&whole) == whole {
        return error;
    }
    match error {
        Error::NotFound(text) => Error::NotFound(render::printable(&text)),
        Error::AccessDenied(text) => Error::AccessDenied(render::printable(&text)),
        Error::Conflict(text) => Error::Conflict(render::printable(&text)),
        Error::Config(text) => Error::Config(render::printable(&text)),
        Error::Plugin(text) => Error::Plugin(render::printable(&text)),
        Error::Storage(text) => Error::Storage(render::printable(&text)),
        Error::Internal(text) => Error::Internal(render::printable(&text)),
        Error::Validation(_) | Error::RateLimited { .. } => {
            Error::conflict(render::printable(&whole))
        }
        Error::Unauthenticated => Error::Unauthenticated,
    }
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
    run_command(command, env, io, operator).await.map_err(said)
}

pub async fn restore(
    command: RestoreCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    run_restore(command, None, env, io, operator)
        .await
        .map_err(said)
}

/// [`restore`] of an archive nobody can restore again, for it is gone when this ends. `again` is
/// what the operator does instead ([`Options::again`]).
pub(crate) async fn restore_passing(
    command: RestoreCommand,
    again: String,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    run_restore(command, Some(again), env, io, operator)
        .await
        .map_err(said)
}

/// Write a backup of the site here to `file`, encrypted with `key`. It is told as `named`, the
/// place it is to have in the end.
pub(crate) async fn create(
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
    (file, named): (&Path, &Path),
    key: Option<&Key>,
) -> Result<Created> {
    env.settings.validate()?;
    let migrations = env.builder().migrations()?;
    let db = database(env, false).await?;
    let site = Site {
        settings: &env.settings,
        db: &db,
        migrations: &migrations,
    };
    let made = corlith_backup::create(&site, file, key).await?;
    say(io, format!("Wrote {}", named.display()))?;
    describe(io, &made.manifest, &made.digest, key.is_some())?;
    if made.pending > 0 {
        say(
            io,
            format!(
                "Not recorded in the audit log: {} migration(s) of this release are pending, \
                 and a backup does not apply them.",
                made.pending
            ),
        )?;
        return Ok(made);
    }
    // Such a site does not start, so nothing is recorded; the backup is as good as any.
    if let Err(error) = corlith_kernel::preview::refuse_marked(&env.settings.preview, &db).await {
        say(io, format!("Not recorded in the audit log: {error}"))?;
        return Ok(made);
    }
    let detail = json!({
        "digest": made.digest,
        "encrypted": key.is_some(),
        "rows": rows(&made.manifest),
        "files": made.manifest.files.count,
        "missing_files": made.manifest.missing_files,
    });
    record(env, operator, Act::Create, detail).await?;
    Ok(made)
}

/// A backup [`create_if_there`] made.
pub(crate) struct Before {
    /// The site's own key encrypted it: only then does it vouch for its plugins when it is put
    /// back.
    pub encrypted: bool,
    pub has_plugins: bool,
}

/// Back up the site here to a file as its settings say, if there is one ([`create`]).
pub(crate) async fn create_if_there(
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
    file: (&Path, &Path),
) -> Result<Option<Before>> {
    let migrations = env.builder().migrations()?;
    let db = database(env, false).await?;
    let site = Site {
        settings: &env.settings,
        db: &db,
        migrations: &migrations,
    };
    if site.applied().await?.is_none() {
        return Ok(None);
    }
    let key = key(env, None)?;
    let made = create(env, io, operator, file, key.as_ref()).await?;
    Ok(Some(Before {
        encrypted: key.is_some(),
        has_plugins: made.manifest.plugins.count > 0,
    }))
}

async fn run_command(
    command: BackupCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    match command {
        BackupCommand::Now => {
            let setup = env.setup().await?;
            governance::operations::start_backup(setup.context(), &Actor::operator(operator))
                .await?;
            say(
                io,
                "A backup was asked for. A worker makes it (`corlith serve`, or `corlith jobs \
                 work`); `corlith status` says how it went.",
            )
        }
        BackupCommand::List { json } => {
            let setup = env.setup().await?;
            let records = schedule::records(setup.context()).await?;
            if json {
                let text = serde_json::to_string_pretty(&records).map_err(Error::internal)?;
                return io.line(render::printable_json(&text));
            }
            if records.is_empty() {
                return say(io, "No scheduled backup is on record.");
            }
            for record in records {
                let size = record
                    .bytes
                    .map_or_else(String::new, |bytes| format!("  {bytes} bytes"));
                say(
                    io,
                    format!(
                        "{}  {}{size}  {}  {}  {}",
                        record.started_at,
                        record.state,
                        if record.encrypted {
                            "encrypted"
                        } else {
                            "not encrypted"
                        },
                        if record.asked {
                            "asked for"
                        } else {
                            "scheduled"
                        },
                        record.place,
                    ),
                )?;
                if let Some(error) = record.error {
                    say(io, format!("    {error}"))?;
                }
            }
            Ok(())
        }
        BackupCommand::Create { file, key_file } => {
            let key = key(env, key_file.as_deref())?;
            create(env, io, operator, (&file, &file), key.as_ref()).await?;
            if key.is_none() {
                say(
                    io,
                    "It is NOT encrypted: whoever has the file has the whole site, password \
                     hashes and private files too. Set backup.key to encrypt backups.",
                )?;
            }
            Ok(())
        }
        BackupCommand::Verify { file, key } => {
            let mut archive = open(env, &file, &key)?;
            corlith_backup::verify(&mut archive)?;
            say(
                io,
                format!(
                    "{} is whole: nothing is damaged or missing.",
                    file.display()
                ),
            )?;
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
                return io.line(render::printable_json(&text.map_err(Error::internal)?));
            }
            describe(
                io,
                archive.manifest(),
                archive.digest(),
                archive.encrypted(),
            )?;
            say(
                io,
                "Only the manifest was read. corlith backup verify reads all of it.",
            )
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
            say(io, format!("Wrote {}", out.display()))?;
            describe(io, &copy.manifest, &copy.digest, out_key.is_some())?;
            for table in &copy.unclassified {
                say(
                    io,
                    format!(
                        "{table} is empty in the copy: this release does not know what it holds."
                    ),
                )?;
            }
            say(
                io,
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
        Ok(None) => say(io, "Not recorded in an audit log: there is no site here."),
        Ok(Some(_)) => say(
            io,
            "Not recorded in the audit log: the site here has pending migrations.",
        ),
        Err(error) => say(io, format!("Not recorded in an audit log: {error}")),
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

async fn run_restore(
    command: RestoreCommand,
    again: Option<String>,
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
        sanitised: command.sanitised,
        any_size: command.any_size,
        again,
    };
    // Before anything is written: an older backup, or a copy, may stand under the name.
    describe(
        io,
        archive.manifest(),
        archive.digest(),
        archive.encrypted(),
    )?;
    let done = corlith_backup::restore(&site, &mut archive, &options).await?;
    say(
        io,
        format!(
            "Restored the {} taken {}: {} rows in {} tables, {} files and {} plugin files.",
            if archive.manifest().sanitised {
                "copy without personal data"
            } else {
                "backup"
            },
            taken(archive.manifest()),
            done.rows,
            done.tables,
            done.files,
            done.plugin_files
        ),
    )?;
    for problem in &done.unfinished {
        say(io, format!("NOT finished: {problem}"))?;
    }
    // Said here already: opening the site may fail for the same reason.
    if !done.unfinished.is_empty() {
        say(
            io,
            format!(
                "The database is the restored one. Correct what stopped the rest, then put \
                 everything in its place: {}.",
                options.once_more()
            ),
        )?;
    }
    match &done.ledger {
        Ledger::Settled => {
            // Made by a restore that was killed, it may never have been told of (seventy-first
            // review BL2).
            let plugins = &env.settings.plugins;
            if plugins.ledger_key.is_none() && matches!(kept_ledger_key(&plugins.dir), Ok(Some(_)))
            {
                say(
                    io,
                    format!(
                        "This server's ledger key, which protects the record of trusted plugin \
                         publishers, is in {}. Keep a copy of it apart from the database.",
                        plugins.dir.join(LEDGER_KEY_FILE).display()
                    ),
                )?;
            }
        }
        Ledger::KeyMissing if env.settings.plugins.allow_unauthenticated_ledger => say(
            io,
            "The record of trusted plugin publishers was written with a ledger key that this \
             server does not have. Nothing is held for that, since \
             plugins.allow_unauthenticated_ledger is set.",
        )?,
        Ledger::KeyMissing => say(
            io,
            "The record of trusted plugin publishers was written with a ledger key that this \
             server does not have: put the old site's key in plugins.ledger_key, or its \
             .ledger-key into the plugin directory. Until then the plugins are held.",
        )?,
        Ledger::Unkeyed => say(
            io,
            "The old site had no key for the record of trusted plugin publishers, and this server \
             has none: the record is taken as it is. In production plugins do not run without a \
             key: corlith plugin ledger-key generate makes one for plugins.ledger_key.",
        )?,
        Ledger::KeyMade(file) => say(
            io,
            format!(
                "Made a ledger key for this server, which had none: {}. Without one, nothing \
                 would hold the plugins of a backup whose record of trusted publishers nothing \
                 vouches for. Keep a copy of it apart from the database.",
                file.display()
            ),
        )?,
    }
    if done.ledger_head_passed_over {
        say(
            io,
            "The backup's .ledger-head was not taken: this site's own backup.key did not open the \
             backup, so nothing proves who wrote the record of trusted plugin publishers in it.",
        )?;
    }
    if done.replaced {
        say(
            io,
            "Files only the replaced site had are still in its storage.",
        )?;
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
        let held = held(&ctx.plugins.manager());
        Ok((search::rebuild_as(ctx, &actor).await?, held))
    };
    let (indexed, held) = after.await.map_err(|error: Error| {
        Error::conflict(format!(
            "the backup is restored, but opening the site, recording the restore in the audit \
             log or rebuilding the search index failed: {error}. Correct that, then run corlith \
             search rebuild"
        ))
    })?;
    say(
        io,
        format!(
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
        ),
    )?;
    if let Some(held) = held {
        say(io, held)?;
    }
    if done.unfinished.is_empty() {
        Ok(())
    } else {
        Err(Error::conflict(
            "the restore is not finished: correct what is named above, then run it again with \
             --replace",
        ))
    }
}

/// Why plugins are held, now that the site is open, and what to do; that the ledger's key is
/// missing was said before.
fn held(manager: &PluginManager) -> Option<String> {
    if manager.ledger_key_missing() {
        None
    } else if manager.ledger_adoption_pending() {
        Some(
            "Plugins are HELD: nothing outside the backup vouches for its record of trusted plugin \
             publishers. Run corlith plugin ledger-adopt, and decide on each entry."
                .to_owned(),
        )
    } else {
        manager.ledger_problem().map(|problem| {
            format!(
                "The record of trusted plugin publishers does not hold: {problem}. corlith plugin \
                 list says which plugins are held."
            )
        })
    }
}

fn rows(manifest: &Manifest) -> u64 {
    manifest.tables.iter().map(|table| table.rows).sum()
}

fn taken(manifest: &Manifest) -> impl std::fmt::Display {
    manifest.created.format("%Y-%m-%d %H:%M:%S UTC")
}

fn describe(io: &mut Io<'_>, manifest: &Manifest, digest: &str, encrypted: bool) -> Result<()> {
    say(
        io,
        format!(
            "Corlith {}, {}, taken {}{}{}",
            manifest.corlith,
            manifest.database,
            taken(manifest),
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
        ),
    )?;
    say(
        io,
        format!(
            "{} rows in {} tables, {} migrations; {} files ({} bytes); {} plugin files ({} bytes)",
            rows(manifest),
            manifest.tables.len(),
            manifest.migrations.len(),
            manifest.files.count,
            manifest.files.bytes,
            manifest.plugins.count,
            manifest.plugins.bytes,
        ),
    )?;
    say(io, format!("Digest: {digest}"))?;
    if !manifest.left_out.is_empty() {
        say(
            io,
            format!(
                "Left out, made anew by the site: {}",
                manifest.left_out.join(", ")
            ),
        )?;
    }
    if !manifest.unknown_tables.is_empty() {
        say(
            io,
            format!(
                "NOT in it, these tables are not Corlith's: {}",
                manifest.unknown_tables.join(", ")
            ),
        )?;
    }
    if manifest.missing_files > 0 {
        say(
            io,
            format!(
                "{} files the database names were not in their storage: {}{}",
                manifest.missing_files,
                manifest.missing.join(", "),
                if manifest.missing_files > manifest.missing.len() as u64 {
                    " and more"
                } else {
                    ""
                }
            ),
        )?;
    }
    Ok(())
}
