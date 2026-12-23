//! `db harden`: the low-privilege runtime role (see `corlith_kernel::harden`); `db
//! check-paths`: paths that name two items (`corlith_paths::store::PathStore::collisions`), and
//! follow-ups of address writes stuck waiting (`corlith_kernel::paths::stuck_follow_ups`);
//! `db site-key-reset`: replace a site key that cannot be read
//! (`corlith_kernel::governance::reset_site_key`); `db record-file-uses`: record which stored
//! files are named (`corlith_kernel::file_uses::record_existing`); `db check-file-uses`: whether
//! that record is this code's, so collection runs here, and the upgrade order it needs
//! (thirty-second review Y4).

use corlith_core::{Error, Result};
use corlith_db::Db;

use corlith_kernel::governance::{self, Actor, SiteKeyName};

use crate::user::read_password;
use crate::{DbCommand, Environment, Io, SiteKeyArg};
use corlith_kernel::tools::OperatorKey;

pub async fn run(
    command: DbCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    match command {
        DbCommand::CheckPaths => check_paths(env, io).await,
        DbCommand::RecordFileUses {
            as_this_version,
            yes,
        } => record_file_uses(env, as_this_version, yes, io, operator).await,
        DbCommand::CheckFileUses => check_file_uses(env, io).await,
        DbCommand::SiteKeyReset { key, yes } => site_key_reset(env, key, yes, io, operator).await,
        DbCommand::Harden { role, password } => {
            // The schema first, as its owner (the role is granted what exists).
            drop(env.setup().await?);
            let owner = match &env.db {
                Some(db) => db.clone(),
                None => {
                    let mut settings = env.settings.database.clone();
                    if let Some(owner) = &settings.owner_url {
                        settings.url.clone_from(owner);
                    }
                    Db::connect(&settings).await?
                }
            };
            if owner.backend() == corlith_db::Backend::Sqlite {
                return Err(Error::config(corlith_db::SQLITE_HAS_NO_ROLES));
            }
            let password = read_password(&password, env, io)?;
            let statements =
                corlith_kernel::harden::create_runtime_role(&owner, &role, &password).await?;
            for statement in statements {
                io.line(format!("  {statement}"))?;
            }
            io.line(format!(
                "Runtime role {role} is ready: it reads and writes the application's tables \
                 but cannot change or delete audit records or ledger entries, truncate, or \
                 change the schema."
            ))?;
            io.line(format!(
                "Run the application as it: set database.url to sign in as {role}, \
                 database.owner_url to the schema owner's connection (migrations run there) \
                 and database.runtime_role = \"{role}\"."
            ))
        }
    }
}

/// `db site-key-reset`: an explicit, audited replacement of a site key (the site never
/// replaces a stored key it cannot read by itself, fifteenth review F6).
async fn site_key_reset(
    env: &Environment,
    key: SiteKeyArg,
    yes: bool,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let which = match key {
        SiteKeyArg::TwoStep => SiteKeyName::TwoStep,
        SiteKeyArg::ApiToken => SiteKeyName::ApiToken,
        SiteKeyArg::ListingContinuation => SiteKeyName::ListingContinuation,
        SiteKeyArg::PluginSecrets => SiteKeyName::PluginSecrets,
    };
    let removed = match which {
        SiteKeyName::TwoStep => "every authenticator, recovery code and enrolment code",
        SiteKeyName::ApiToken => "every API token",
        SiteKeyName::ListingContinuation => "every link to a later listing page",
        SiteKeyName::PluginSecrets => "every secret setting of every plugin",
    };
    if !yes {
        return Err(Error::invalid(
            "yes",
            format!(
                "replacing the {} key removes {removed}: add --yes to go ahead",
                which.as_str()
            ),
        ));
    }
    let setup = env.setup().await?;
    let affected =
        governance::reset_site_key(setup.context(), &Actor::operator(operator), which).await?;
    io.line(format!(
        "The {} key was replaced; {removed} was removed ({affected} affected).",
        which.as_str()
    ))
}

/// `db check-paths`: one path names one item across the site-wide slot and the language slots
/// it reaches (thirteenth review D4); a pair stored before that was enforced is listed, never
/// resolved here — which item keeps the path is the site's decision (fourteenth review E8).
/// Aliases and redirects a listing's page answers instead (listings resolve first), and those
/// at or under a language's URL prefix (read in that language instead: unreachable), are listed
/// too.
async fn check_paths(env: &Environment, io: &mut Io<'_>) -> Result<()> {
    let setup = env.setup().await?;
    let ctx = setup.context();
    let found = ctx.paths.store().collisions().await?;
    let shadowed = corlith_kernel::listings::shadowed(ctx).await?;
    let prefixed = corlith_kernel::paths::under_language_prefixes(ctx).await?;
    let stuck = corlith_kernel::paths::stuck_follow_ups(ctx.paths.store().db()).await?;
    if found.is_empty() && shadowed.is_empty() && prefixed.is_empty() && stuck.is_empty() {
        return io.line("No path names more than one item.");
    }
    let slot = |language: &str| {
        if language == corlith_paths::schema::NO_LANGUAGE {
            "site-wide".to_owned()
        } else {
            format!("language {language}")
        }
    };
    for collision in &found {
        io.line(collision.path.clone())?;
        for held in &collision.held {
            let slot = slot(&held.language);
            match (&held.entity_type, held.entity_id) {
                (Some(entity_type), Some(id)) => {
                    io.line(format!("  {slot}: alias of {entity_type} {id}"))?;
                }
                _ => io.line(format!("  {slot}: a manually managed redirect"))?,
            }
        }
    }
    for hidden in &shadowed {
        let slot = slot(&hidden.language);
        let held = match &hidden.item {
            Some((entity_type, id)) => format!("alias of {entity_type} {id}"),
            None => "a redirect".to_owned(),
        };
        io.line(format!(
            "{}\n  {slot}: {held}, answered by listing {} instead",
            hidden.path, hidden.listing
        ))?;
    }
    for hidden in &prefixed {
        let slot = slot(&hidden.slot);
        let held = match &hidden.item {
            Some((entity_type, id)) => format!("alias of {entity_type} {id}"),
            None => "a redirect".to_owned(),
        };
        io.line(format!(
            "{}\n  {slot}: {held}, under the URL prefix of language {} (unreachable)",
            hidden.path, hidden.language
        ))?;
    }
    for waiting in &stuck.listed {
        io.line(format!(
            "a follow-up ({}) recorded at {} is still waiting",
            waiting.kind,
            waiting.recorded_at.to_text()
        ))?;
    }
    let mut problems = Vec::new();
    if !found.is_empty() {
        problems.push(format!(
            "{} path(s) name more than one item: give each item its own alias (Paths → Aliases), \
             or delete the redirect",
            found.len()
        ));
    }
    if !shadowed.is_empty() {
        problems.push(format!(
            "{} alias(es) or redirect(s) are answered by a listing's page: move the alias or \
             the listing's page (Listings)",
            shadowed.len()
        ));
    }
    if !prefixed.is_empty() {
        problems.push(format!(
            "{} alias(es) or redirect(s) are under a language's URL prefix: move them (Paths), \
             or change the language's prefix (Languages)",
            prefixed.len()
        ));
    }
    if !stuck.is_empty() {
        problems.push(format!(
            "{} follow-up(s) of address writes or authority changes have waited more than {} \
             minutes (an eviction's audit record reaches the audit log only once carried out): \
             see the log for why carrying them out fails",
            stuck.count(),
            corlith_kernel::paths::FOLLOW_UPS_STUCK_AFTER.as_secs() / 60
        ));
    }
    Err(Error::conflict(problems.join("; ")))
}

/// `db record-file-uses`: record what stored places name; with `--as-this-version --yes`, the
/// recovery after a rollback (thirty-third review Z13): a mark newer code set is replaced by
/// this code's, so this code collects again.
async fn record_file_uses(
    env: &Environment,
    as_this_version: bool,
    yes: bool,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    if as_this_version && !yes {
        return Err(Error::invalid(
            "yes",
            "--as-this-version lets this code collect files on a site newer code recorded: files \
             only the newer code knows to be named would be deleted. Stop every instance on \
             newer code first, then add --yes to go ahead",
        ));
    }
    let setup = env.setup().await?;
    let ctx = setup.context();
    let recorded = corlith_kernel::file_uses::record_existing(ctx).await?;
    io.line(format!(
        "Recorded the files named by {} items ({} revisions), {} configuration documents, {} \
         key/value entries, {} working copies, {} redirects and {} records and files of plugins.",
        recorded.entities,
        recorded.revisions,
        recorded.documents,
        recorded.entries,
        recorded.working_copies,
        recorded.redirects,
        recorded.plugins
    ))?;
    if recorded.failed > 0 {
        return Err(Error::conflict(format!(
            "{} stored place(s) could not be read for the files they name: nothing is \
             collected until they are (`corlith db check-file-uses` lists them)",
            recorded.failed
        )));
    }
    if as_this_version {
        let lowered =
            corlith_kernel::file_uses::mark_recorded_for_this_code(ctx, &Actor::operator(operator))
                .await?;
        if let Some(previous) = lowered {
            io.line(format!(
                "The record was marked by newer code (version {previous}); it is now marked for \
                 this code (version {}). Files only newer code knew to be named may now be \
                 collected.",
                corlith_kernel::file_uses::USES_VERSION
            ))?;
        }
    }
    let marked = corlith_kernel::file_uses::recorded_version(ctx).await?;
    if marked > corlith_kernel::file_uses::USES_VERSION {
        return io.line(format!(
            "Newer code recorded the site (version {marked}; this code: {}), so this binary still \
             collects nothing. Run the newer one, or after a rollback add `--as-this-version --yes`.",
            corlith_kernel::file_uses::USES_VERSION
        ));
    }
    if !corlith_kernel::file_uses::formats_recorded(ctx).await? {
        return io.line(
            "A text format changed meanwhile: the next collection run reads the items again \
             before it collects anything.",
        );
    }
    io.line("Garbage collection may run.")
}

/// `db check-file-uses` (thirty-second review Y4): the version of the record of which stored
/// files are named, against this code's; collection runs only where they are equal. Always
/// prints the upgrade order: an instance on older code writes without recording what the
/// newer code records, and a release from before uses were recorded collects without asking.
async fn check_file_uses(env: &Environment, io: &mut Io<'_>) -> Result<()> {
    let setup = env.setup().await?;
    let recorded = corlith_kernel::file_uses::recorded_version(setup.context()).await?;
    let known = corlith_kernel::file_uses::USES_VERSION;
    let formats = corlith_kernel::file_uses::formats_recorded(setup.context()).await?;
    let behind = corlith_kernel::file_uses::late_saves_behind(setup.context()).await?;
    let unreadable = corlith_kernel::file_uses::unreadable(setup.context()).await?;
    io.line(match recorded.cmp(&known) {
        std::cmp::Ordering::Less => format!(
            "Which stored files are named is not recorded for this code (recorded: {recorded}, \
             this code: {known}). Nothing is collected until `corlith db record-file-uses` or \
             the next collection run records it."
        ),
        std::cmp::Ordering::Equal if !formats => format!(
            "Which stored files are named is recorded for this code (version {known}), but the \
             text formats have changed since the items were read (their rules, a format added or \
             removed, or an upgrade that renders text differently), or the database's clock was set \
             back, or they are being read again for one of these. \
             Nothing is collected until the next collection runs, or `corlith db \
             record-file-uses`, have read them."
        ),
        std::cmp::Ordering::Equal => match behind {
            Some(since) if unreadable.total > 0 => format!(
                "Which stored files are named is recorded for this code (version {known}), but \
                 what was saved since {since} has not been read in full, because a stored place \
                 cannot be read (listed below). Nothing is collected until it can."
            ),
            Some(since) => format!(
                "Which stored files are named is recorded for this code (version {known}), but \
                 what was saved since {since} has not been read in full: the hourly collection \
                 runs go on with it, but none got to its end in its time (`jobs.timeout_secs`). \
                 Either more is saved, or removed meanwhile, than they read in that time, or they \
                 do not run often enough. Nothing is collected until one has, or `corlith db \
                 record-file-uses` has read everything."
            ),
            None => format!(
                "Which stored files are named is recorded for this code (version {known}): garbage \
                 collection runs."
            ),
        },
        std::cmp::Ordering::Greater => format!(
            "Newer code recorded which stored files are named (version {recorded}; this code: \
             {known}). This binary collects nothing; run the newer one."
        ),
    })?;
    io.line(
        "Upgrading: stop every instance (and job worker) on older code before starting the new \
         one. Older code saves without recording what the new code records, and a release from \
         before file uses were recorded deletes files only content, configuration or other \
         places name — nothing stored can stop an older binary that is already running.",
    )?;
    let mut problems = Vec::new();
    if recorded > known {
        problems.push(
            "this binary is older than the code that recorded the site's file uses (after a \
             rollback: `corlith db record-file-uses --as-this-version --yes`)"
                .to_owned(),
        );
    }
    // Places a pass could not read (thirty-third review Z4): nothing is collected meanwhile.
    for place in &unreadable.listed {
        io.line(format!("could not be read for the files it names: {place}"))?;
    }
    if unreadable.total > 0 {
        problems.push(format!(
            "{} stored place(s) could not be read for the files they name: nothing is collected \
             until they are (see the log for why)",
            unreadable.total
        ));
    }
    // Stored objects of deleted files storage keeps refusing to remove (thirty-third review Z2).
    let (stuck, total) = setup
        .context()
        .media
        .files()
        .stuck_removals(corlith_kernel::media::REMOVAL_STUCK_AFTER, 20)
        .await?;
    for removal in &stuck {
        io.line(format!(
            "not removed yet: {} object {} of file {} ({}, {} attempt(s), asked {})",
            removal.backend,
            removal.storage_key,
            removal.file_id,
            removal.cause,
            removal.attempts,
            removal.requested_at.to_text()
        ))?;
    }
    if total > 0 {
        problems.push(format!(
            "{total} stored object(s) of deleted or erased files have not been removed for over \
             an hour: storage keeps refusing (see the log); the removal job keeps retrying"
        ));
    }
    // Originals a look after a stopped deletion found missing (thirty-ninth review AF8).
    let (lost, total) = setup.context().media.files().lost_originals(20).await?;
    for object in &lost {
        io.line(format!(
            "missing its stored bytes: {} object {} of file {} (found {})",
            object.backend,
            object.storage_key,
            object.file_id,
            object.lost_at.to_text()
        ))?;
    }
    if total > 0 {
        problems.push(format!(
            "{total} uploaded file(s) are missing their stored bytes: a deletion stopped while it \
             ran may have landed on them late; restore them from a backup (the removal job sees \
             them back on its next run and stops reporting them) or delete the files"
        ));
    }
    // What is outstanding of the hold protocol (thirty-fifth review AB8): an earlier release
    // may be started, or run beside this one, only once all three are zero. Informational:
    // outstanding work is the normal state of a running site.
    let outstanding = setup.context().media.files().outstanding().await?;
    io.line(format!(
        "outstanding: {} hold(s) of writes, {} removal(s) not settled, {} upload(s) not stored{}",
        outstanding.holds,
        outstanding.removals,
        outstanding.storing,
        if outstanding.is_clear() {
            " (an earlier release may be started)"
        } else {
            " (wait for zero before rolling back to, or running, an earlier release)"
        }
    ))?;
    if problems.is_empty() {
        Ok(())
    } else {
        Err(corlith_core::Error::conflict(problems.join("; ")))
    }
}
