//! What setting a site up does, for the browser and for `--non-interactive` alike.

use std::path::{Path, PathBuf};

use corlith_auth::{User, UserStatus};
use corlith_core::settings::DatabaseSettings;
use corlith_core::{Error, Result, Settings, Text, ValidationErrors, msg};
use corlith_db::Db;
use corlith_entity::KvStore;
use corlith_kernel::governance::{Actor, UserChange, first_run};
use corlith_kernel::tools::{self, Invoker, OperatorKey};
use corlith_kernel::{AppContext, editorial, language};
use serde_json::json;

use super::answers::{Answers, LANGUAGES};
use super::{Begun, place};
use crate::Environment;

/// What the example site has: made-up items of each type.
const EXAMPLES: &[(&str, u32)] = &[("article", 6), ("page", 2)];
/// Seconds to wait for a database while somebody waits for the answer.
const LOOK_TIMEOUT_SECS: u64 = 8;

/// What a database is to a setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// Nothing is in it, or nothing is there yet (SQLite).
    Empty,
    /// Corlith's tables, and nothing anybody made.
    Unused,
    /// This setup's own, from before it was stopped.
    Begun,
    /// A site: somebody has an account there.
    Site,
    /// Content, files or a history, and nobody who could sign in.
    Used,
    /// Tables of something else.
    Foreign,
}

/// The file of an SQLite `url`.
pub fn sqlite_file(url: &str) -> Option<PathBuf> {
    let rest = url.trim().strip_prefix("sqlite:")?;
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let (file, _) = rest.split_once('?').unwrap_or((rest, ""));
    (!file.is_empty() && !file.starts_with(':')).then(|| PathBuf::from(file))
}

/// Whether the folder of a file that is not there yet could be: nothing on the way to it is a file.
/// Nothing is made or tried here; whether one can write there is found out by the last step.
fn may_be_made(file: &Path) -> bool {
    let mut folders = place::folder_of(file).ancestors();
    folders
        .find(|folder| folder.exists())
        .is_none_or(Path::is_dir)
}

fn no_file_there() -> Error {
    Error::invalid("database.path", msg!("first-run-path-unwritable"))
}

/// Look what is in the database of `settings`; nothing is changed or made there. What is wrong is
/// said in plain words and logged without the password.
pub async fn look(settings: &DatabaseSettings, run: Option<&str>) -> Result<Found> {
    if let Some(file) = sqlite_file(&settings.url)
        && !file.exists()
    {
        return may_be_made(&file)
            .then_some(Found::Empty)
            .ok_or_else(no_file_there);
    }
    let settings = DatabaseSettings {
        connect_timeout_secs: settings.connect_timeout_secs.min(LOOK_TIMEOUT_SECS),
        max_connections: 1,
        ..settings.clone()
    };
    let looked = async {
        // One in memory is this process's own, and new.
        let db = if settings.url.starts_with("sqlite:") && sqlite_file(&settings.url).is_none() {
            Db::connect(&settings).await?
        } else {
            Db::connect_to_look(&settings).await?
        };
        inside(&db, run).await
    };
    looked.await.map_err(|error| in_words(error, &settings.url))
}

/// What is in `db`; `run` is the setup under way on this server.
pub async fn inside(db: &Db, run: Option<&str>) -> Result<Found> {
    if db.table_names().await?.is_empty() {
        return Ok(Found::Empty);
    }
    if !db.table_exists(corlith_db::LEDGER).await? {
        return Ok(Found::Foreign);
    }
    if db.table_exists("kv").await?
        && let Some(run) = run
        && first_run::is_claimed_by(&KvStore::new(db.clone()), run).await?
    {
        return Ok(Found::Begun);
    }
    if corlith_backup::has_account(db).await? {
        return Ok(Found::Site);
    }
    if corlith_backup::in_use(db).await? {
        return Ok(Found::Used);
    }
    Ok(Found::Unused)
}

/// Refuse a database that has something in it which is not this setup's.
pub fn free(found: Found) -> Result<()> {
    let why = match found {
        Found::Empty | Found::Unused | Found::Begun => return Ok(()),
        Found::Site | Found::Used => msg!("first-run-database-used"),
        Found::Foreign => msg!("first-run-database-foreign"),
    };
    Err(Error::invalid("database.kind", why))
}

/// The user's password in `url`, as it stands there and as it was typed.
fn password_of(url: &str) -> Option<(String, String)> {
    let (_, rest) = url.split_once("://")?;
    let (login, _) = rest.rsplit_once('@')?;
    let (_, escaped) = login.split_once(':')?;
    let mut bytes = Vec::new();
    let mut rest = escaped.as_bytes();
    while let [first, tail @ ..] = rest {
        let coded = (*first == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|pair| hex::decode(pair).ok())
            .and_then(|pair| pair.first().copied());
        bytes.push(coded.unwrap_or(*first));
        rest = if coded.is_some() { &tail[2..] } else { tail };
    }
    Some((
        escaped.to_owned(),
        String::from_utf8_lossy(&bytes).into_owned(),
    ))
}

/// `text` without the password of `url`.
fn without_password(text: &str, url: &str) -> String {
    let mut text = text.to_owned();
    if let Some((escaped, typed)) = password_of(url) {
        for secret in [escaped, typed] {
            if !secret.is_empty() {
                text = text.replace(&secret, "***");
            }
        }
    }
    text
}

/// What a database driver said, in words that help whoever typed the answers.
fn in_words(error: Error, url: &str) -> Error {
    if let Error::Validation(_) = error {
        return error;
    }
    let said = without_password(&error.to_string(), url);
    tracing::warn!(error = %said, "the setup could not use the database");
    let low = said.to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| low.contains(part));
    let (field, message) = if let Error::Config(_) = error {
        // Written by Corlith itself: a server too old, a setting that does not fit.
        return Error::invalid("database.kind", Text::plain(said));
    } else if has(&[
        "password authentication failed",
        "access denied for user",
        "no password supplied",
    ]) {
        ("database.user", msg!("first-run-database-login"))
    } else if has(&["unknown database"]) || (has(&["database"]) && has(&["does not exist"])) {
        ("database.name", msg!("first-run-database-name"))
    } else if has(&["access denied", "permission denied"]) && !url.starts_with("sqlite:") {
        ("database.user", msg!("first-run-database-rights"))
    } else if has(&["file is not a database", "unable to open", "malformed"]) {
        ("database.path", msg!("first-run-database-file"))
    } else if has(&["lookup", "no such host", "name or service", "host is known"]) {
        ("database.host", msg!("first-run-database-host"))
    } else if has(&["timed out", "refused", "unreachable", "connection reset"]) {
        ("database.host", msg!("first-run-database-silent"))
    } else {
        ("database.kind", msg!("first-run-database-failed"))
    };
    Error::invalid(field, message)
}

/// A site that was set up a moment ago.
pub struct Done {
    /// What it runs with, as `corlith serve` would load it.
    pub env: Environment,
    pub administrator: User,
}

impl std::fmt::Debug for Done {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Done").finish_non_exhaustive()
    }
}

/// What was being done when it failed, for whoever waits: the log has the rest.
fn failed(step: &'static str, error: Error, url: &str) -> Error {
    match error {
        Error::Validation(_) => error,
        Error::Conflict(text) => Error::invalid("form", Text::plain(text)),
        error => {
            let said = without_password(&error.to_string(), url);
            tracing::error!(step, error = %said, "the setup stopped");
            let why = match step {
                "tables" => msg!("first-run-tables-failed"),
                _ => msg!("first-run-failed"),
            };
            Error::invalid("form", why)
        }
    }
}

/// Set the site up. Whatever stops it, nothing looks finished before the first administrator is
/// there, and the same answers go on from where it stopped.
pub async fn perform(
    begun: &Begun,
    answers: &Answers,
    env: &Environment,
    operator: &OperatorKey,
) -> Result<Done> {
    let made = answers.settings(begun)?;
    let place = &begun.place;
    place.try_out()?;
    let url = made.settings.database.url.clone();
    let looked = look(&made.settings.database, place.run()?.as_deref()).await?;
    free(looked)?;
    if let Some(file) = sqlite_file(&url) {
        // Here its folder is made: until now nothing was final.
        place::can_write(place::folder_of(&file)).map_err(|_| no_file_there())?;
    }
    let run = place.begin(begun.ledger_key.as_deref())?;

    let env = site(env, made.settings);
    let setup = env.setup().await;
    let setup = setup.map_err(|error| failed("tables", error, &url))?;
    let ctx = setup.context();
    let actor = Actor::operator(operator);
    let filled = async {
        first_run::begin(ctx, &actor, &run).await?;
        say_language(ctx, &actor, &answers.language).await?;
        let zone = editorial::Settings {
            time_zone: answers.site.time_zone.trim().to_owned(),
        };
        editorial::save_settings(ctx, &actor, zone).await?;
        if answers.start == "example" {
            examples(ctx, operator).await?;
        }
        Ok(())
    };
    Box::pin(filled)
        .await
        .map_err(|error| failed("contents", error, &url))?;

    place.write_settings(&made.text)?;
    // From here on the site exists.
    let administrator = &answers.administrator;
    let change = UserChange {
        username: administrator.username.trim().to_owned(),
        email: administrator.email.trim().to_owned(),
        status: UserStatus::Active,
        roles: Vec::new(),
        password: Some(administrator.password.clone()),
    };
    let created = Box::pin(first_run::create_administrator(ctx, &actor, &run, change)).await;
    let administrator = created.map_err(|error| failed("administrator", of(error), &url))?;
    if let Err(error) = place.set_done() {
        // The account is what keeps setup shut; this record only does so sooner.
        tracing::warn!(%error, "could not record that the site is set up");
    }
    Ok(Done { env, administrator })
}

/// The problems of an account under the keys of its answers.
fn of(error: Error) -> Error {
    match error {
        Error::Validation(found) => {
            let mut errors = ValidationErrors::new();
            errors.merge_prefixed("administrator", found);
            Error::Validation(errors)
        }
        error => error,
    }
}

/// What the new site runs with.
fn site(env: &Environment, settings: Settings) -> Environment {
    Environment {
        settings,
        db: None,
        provider: env.provider.clone(),
        site_assistant_only: env.site_assistant_only,
        password_env: None,
        terminal: env.terminal,
        time_zone: env.time_zone.clone(),
        mail_transport: env.mail_transport.clone(),
        keep_ledger_key: true,
        settings_from: env.settings_from.clone(),
    }
}

/// Make `code` the site's language.
async fn say_language(ctx: &AppContext, actor: &Actor, code: &str) -> Result<()> {
    let mut settings = ctx.languages.settings().await?;
    if settings.default == code {
        return Ok(());
    }
    let name = LANGUAGES.iter().find(|(known, _)| *known == code);
    if let Some((code, name)) = name {
        settings.default = (*code).to_owned();
        settings.languages = vec![language::Language {
            code: (*code).to_owned(),
            name: (*name).to_owned(),
            direction: language::Direction::Ltr,
            enabled: true,
            prefix: None,
            domain: None,
        }];
    }
    language::save_settings(ctx, actor, settings).await?;
    Ok(())
}

/// Make the example items, those a stopped setup did not get to.
async fn examples(ctx: &AppContext, operator: &OperatorKey) -> Result<()> {
    let invoker = Invoker::operator(operator);
    for (item_type, count) in EXAMPLES {
        let input = json!({ "type": item_type });
        let listed = tools::run(
            ctx,
            &invoker,
            "content.list",
            input,
            tools::Flags::default(),
        );
        let there = Box::pin(listed).await?;
        let items = there.output["items"].as_array();
        if items.is_some_and(|items| !items.is_empty()) {
            continue;
        }
        let input = json!({
            "type": item_type,
            "count": count,
            "published": true,
            "allow_production": true,
        });
        let sample = tools::run(
            ctx,
            &invoker,
            "content.sample",
            input,
            tools::Flags::default(),
        );
        Box::pin(sample).await?;
    }
    Ok(())
}

/// How a server whose site has no account gets one, for its log: setup refuses a database in use.
pub async fn advice(ctx: &AppContext, settings_file: &Path) -> &'static str {
    let place = place::Place {
        settings: settings_file.to_owned(),
        dir: ctx.settings.plugins.dir.clone(),
    };
    let run = place.run().ok().flatten();
    match inside(&ctx.db, run.as_deref()).await {
        Ok(Found::Empty | Found::Unused | Found::Begun) => {
            "this site has no account yet; stop the server and run `corlith setup`, or make one \
             with `corlith user create`"
        }
        _ => {
            "this site has no account, and its database is in use, so that `corlith setup` does \
             not open: make one with `corlith user create NAME EMAIL --role administrator`"
        }
    }
}

/// Record that the site of `ctx` is set up when it has an account, so that a lost settings file or
/// database never makes it look new. Never fails: a site without the record is still one with an
/// account.
pub async fn note(ctx: &AppContext, settings_file: &Path) -> bool {
    let place = place::Place {
        settings: settings_file.to_owned(),
        dir: ctx.settings.plugins.dir.clone(),
    };
    if place.is_done() {
        return true;
    }
    let anybody = corlith_auth::UserQuery {
        limit: 1,
        ..corlith_auth::UserQuery::default()
    };
    match ctx.users.list(&anybody).await {
        Ok(users) if users.total > 0 => {
            if let Err(error) = place.set_done() {
                tracing::warn!(%error, "could not record that the site is set up");
            }
            true
        }
        Ok(_) => false,
        Err(error) => {
            tracing::warn!(%error, "could not look whether the site has an account");
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_is_never_repeated() {
        let url = "mysql://root:p%40ss%2F@db:3306/site";
        let text = without_password("cannot use p@ss/ (p%40ss%2F) at db", url);
        assert_eq!(text, "cannot use *** (***) at db");
    }

    #[test]
    fn what_a_driver_says_is_put_in_words() {
        let url = "postgres://me:geheim@db/site";
        for (said, field) in [
            (
                "password authentication failed for user \"me\"",
                "database.user",
            ),
            (
                "Access denied for user 'me'@'%' (using password: YES)",
                "database.user",
            ),
            ("database \"site\" does not exist", "database.name"),
            ("Unknown database 'site'", "database.name"),
            ("failed to lookup address information", "database.host"),
            ("pool timed out while waiting for geheim", "database.host"),
            ("something else geheim", "database.kind"),
        ] {
            let Error::Validation(errors) = in_words(Error::storage(said), url) else {
                panic!("{said}: no answer is named");
            };
            let text = errors.get(field);
            assert_eq!(text.len(), 1, "{said}: {errors}");
            assert!(!errors.to_string().contains("geheim"), "{errors}");
        }
    }
}
