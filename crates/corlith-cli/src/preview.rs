//! `corlith preview`: a copy of the site here to try changes on, what differs between the two, and
//! the way of chosen changes back (ARCHITECTURE "Preview environments").
//!
//! The copy is the one `corlith sync` makes, the restore is `corlith restore`, and what a preview
//! does not do is held in the kernel ([`corlith_kernel::preview`]). Here is where a preview lives,
//! by what it is known, and which settings it has.

use std::fmt::Write as _;
use std::fs::{File, TryLockError};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use clap::parser::ValueSource;
use clap::{CommandFactory as _, FromArgMatches as _};
use corlith_backup::Site;
use corlith_core::settings::{Environment as Kind, PreviewSettings};
use corlith_core::{Error, Result, Settings, brand};
use corlith_db::Db;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::preview::compare::{Change, How, Side, parts_told};
use corlith_kernel::preview::kept::{self, Counts, RECORD};
use corlith_kernel::preview::promote::{self, Choice, Done, Origin, Plan, Report};
use corlith_kernel::preview::{self as kernel, Begun};
use corlith_kernel::tools::{Invoker, OperatorKey};
use corlith_kernel::{AppContext, Setup};
use corlith_tools::render;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::sync::{Backups, Work, copy_here, private, way_back};
use crate::{BackupKey, Cli, Command, Environment, Io, RestoreCommand, backup, boxed, serve, tool};

/// `corlith preview`.
#[derive(Debug, clap::Subcommand)]
pub enum PreviewCommand {
    /// Copy this site into a preview, without personal data unless --whole is given.
    Create(CreatePreview),
    /// The previews of this site.
    List {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Run a preview's web server until Ctrl-C or SIGTERM.
    Serve {
        name: String,
        /// Let the site assistant of the preview ask the language model this site is set up with
        /// (`[ai]`): it is sent what you type and what the model reads of the copy.
        #[arg(long)]
        with_assistant: bool,
    },
    /// Run a command at a preview, such as `corlith preview run spring status`.
    Run {
        name: String,
        /// Let the site assistant of the preview ask the language model this site is set up with
        /// (`[ai]`): it is sent what you type and what the model reads of the copy.
        #[arg(long)]
        with_assistant: bool,
        /// The command and what it takes.
        #[arg(
            value_name = "COMMAND",
            required = true,
            trailing_var_arg = true,
            allow_hyphen_values = true
        )]
        command: Vec<String>,
    },
    /// What changed in a preview, on this site, or on both since it was made: names and counts,
    /// never what is written.
    Diff {
        name: String,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Bring changes of a preview to this site. Shows what it would do and asks; this site is
    /// backed up first.
    Promote(PromotePreview),
    /// Delete previews, with their databases and files.
    Delete {
        #[arg(required_unless_present = "expired")]
        name: Option<String>,
        /// Every preview that is over its age.
        #[arg(long, conflicts_with = "name")]
        expired: bool,
        /// Leave the database it was given as it is, whatever is in it: for one that is gone, or
        /// that you empty yourself.
        #[arg(long, conflicts_with = "expired")]
        leave_database: bool,
    },
    /// Make the database of a preview this site's own, after `database.url` was pointed at it: it
    /// is no preview's any more, and is not emptied with one. Nothing in it is changed.
    Adopt {
        /// Do it without asking.
        #[arg(long)]
        yes: bool,
    },
    /// `preview changes` (a tool), run at a preview.
    #[command(flatten)]
    Tool(tool::PreviewTools),
}

#[derive(Debug, clap::Args)]
pub struct CreatePreview {
    /// What to call it: lower-case letters, digits and hyphens.
    name: String,
    /// Leave personal data in: accounts, addresses, what people sent.
    #[arg(long)]
    whole: bool,
    /// The port it is served on. Without it, a free one from 8100 on.
    #[arg(long)]
    port: Option<u16>,
    /// The address of this machine it is served on.
    #[arg(long, value_name = "IP", default_value_t = IpAddr::V4(Ipv4Addr::LOCALHOST))]
    bind: IpAddr,
    /// The address people reach it at, where a proxy passes requests on to it. Without it:
    /// `http://<name>.localhost:<port>`.
    #[arg(long, value_name = "URL")]
    address: Option<String>,
    /// The environment variable that holds the URL of an empty database for it. Without it, the
    /// preview has a SQLite file.
    #[arg(long, value_name = "VARIABLE")]
    database_url_env: Option<String>,
    /// Turn its web API on, for agents and programs that work in it with a token made there.
    #[arg(long)]
    web_api: bool,
    /// After how many days it is over: the next `preview create` then deletes it.
    #[arg(long, value_name = "DAYS", default_value_t = 14, value_parser = clap::value_parser!(u16).range(1..=365))]
    keep_days: u16,
}

#[derive(Debug, clap::Args)]
pub struct PromotePreview {
    name: String,
    /// Only these changes: `config`, `content`, `term`, a type such as `content/article`, or a
    /// name as `preview diff` shows it. Repeatable.
    #[arg(long, value_name = "WHICH")]
    only: Vec<String>,
    /// Also delete here what was deleted in the preview, named as `preview diff` shows it.
    /// Repeatable.
    #[arg(long, value_name = "NAME")]
    delete: Vec<String>,
    /// Show what it would do and the digest of that, and change nothing.
    #[arg(long, conflicts_with = "expect")]
    dry_run: bool,
    /// Do exactly what a --dry-run with this digest showed, without asking.
    #[arg(long, value_name = "DIGEST")]
    expect: Option<String>,
    /// Print JSON.
    #[arg(long)]
    json: bool,
}

impl PreviewCommand {
    /// Whether what it does cannot be taken back, or starts something at the site.
    pub(crate) fn weighs(&self) -> Weight {
        match self {
            Self::Create(command) if command.whole => Weight::Copies,
            Self::Create(_) | Self::List { .. } | Self::Diff { .. } | Self::Tool(_) => {
                Weight::Light
            }
            Self::Promote(command) if command.dry_run => Weight::Light,
            Self::Serve { .. } => Weight::Starts,
            // Of a preview, but which command it is is not known here.
            Self::Run { .. } | Self::Promote(_) | Self::Delete { .. } | Self::Adopt { .. } => {
                Weight::Loses
            }
        }
    }

    pub(crate) fn serves(&self) -> bool {
        matches!(self, Self::Serve { .. })
    }
}

/// See [`PreviewCommand::weighs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Weight {
    Light,
    /// Everybody's personal data is copied to where fewer guards hold it.
    Copies,
    Starts,
    Loses,
}

const BEGUN: &str = "begun.json";
/// The first port tried for a preview.
const FIRST_PORT: u16 = 8100;
/// What is to stay free on the disk once a preview is made.
const SPARE: u64 = 1024 * 1024 * 1024;

/// What a preview is known by: written before anything else of it is made, and `ready` last.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    id: Uuid,
    name: String,
    ready: bool,
    /// Whether personal data was left in it.
    whole: bool,
    /// Whether its web API answers.
    #[serde(default)]
    web_api: bool,
    bind: IpAddr,
    port: u16,
    address: String,
    created: DateTime<Utc>,
    expires: DateTime<Utc>,
    /// The URL of its database, when that is not a file of its own. Has a password in it: the file
    /// is its owner's alone, and it is never printed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    database: Option<String>,
}

impl Record {
    fn expired(&self) -> bool {
        self.expires <= Utc::now()
    }
}

/// Where the previews of a site are.
#[derive(Debug)]
struct Previews(PathBuf);

impl Previews {
    fn of(env: &Environment) -> Result<Self> {
        if env.settings.preview.is_on() {
            return Err(Error::conflict(
                "this site is a preview: make previews at the site it was made of",
            ));
        }
        kept::place(&env.settings).map(Self).map_err(Error::storage)
    }

    fn failed(&self, error: impl std::fmt::Display) -> Error {
        Error::storage(format!("{}: {error}", self.0.display()))
    }

    /// One command at a time makes, deletes or promotes. Given back when the process ends.
    fn lock(&self) -> Result<File> {
        std::fs::create_dir_all(&self.0).map_err(|error| self.failed(error))?;
        private(&self.0).map_err(|error| self.failed(error))?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.0.join("lock"))
            .map_err(|error| self.failed(error))?;
        match lock.try_lock() {
            Ok(()) => Ok(lock),
            Err(TryLockError::WouldBlock) => Err(Error::conflict(
                "another `corlith preview` is at work at this site: wait for its end",
            )),
            Err(TryLockError::Error(error)) => Err(self.failed(error)),
        }
    }

    fn dir(&self, id: Uuid) -> PathBuf {
        self.0.join(id.to_string())
    }

    /// Every preview, oldest first.
    fn all(&self) -> Result<Vec<Record>> {
        let mut found = kept::records(&self.0, |record: &Record| record.id)
            .map_err(|error| self.failed(error))?;
        found.sort_by_key(|record| record.created);
        Ok(found)
    }

    fn named(&self, name: &str) -> Result<Record> {
        self.all()?
            .into_iter()
            .find(|record| record.name == name)
            .ok_or_else(|| {
                let name = render::printable(name);
                Error::not_found(format!(
                    "there is no preview `{name}`: see corlith preview list"
                ))
            })
    }

    fn write(&self, record: &Record) -> Result<()> {
        let dir = self.dir(record.id);
        let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|error| self.failed(error))?;
        serde_json::to_writer_pretty(&mut file, record).map_err(Error::internal)?;
        file.as_file()
            .sync_all()
            .map_err(|error| self.failed(error))?;
        file.persist(dir.join(RECORD))
            .map(drop)
            .map_err(|error| self.failed(error.error))
    }

    fn in_use(&self, id: Uuid) -> Result<File> {
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.0.join(format!("{id}.lock")))
            .map_err(|error| self.failed(error))
    }

    /// A preview that can be used, and what keeps it from being deleted meanwhile.
    fn open(&self, name: &str) -> Result<(Record, File)> {
        let record = self.named(name)?;
        let used = self.in_use(record.id)?;
        match used.try_lock_shared() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(Error::conflict(format!("`{name}` is being deleted")));
            }
            Err(TryLockError::Error(error)) => return Err(self.failed(error)),
        }
        // It may have gone while the lock was asked for.
        let record = self.named(name)?;
        if !record.ready {
            return Err(Error::conflict(format!(
                "`{name}` is not finished: it is being made, or was stopped half way, and then \
                 the next `corlith preview create` deletes it"
            )));
        }
        if record.expired() {
            return Err(Error::conflict(format!(
                "`{name}` is over since {}: corlith preview delete --expired deletes it",
                record.expires.format("%Y-%m-%d")
            )));
        }
        Ok((record, used))
    }

    /// The environment of the preview of `record`, for the site of `env`.
    fn environment(&self, record: &Record, env: &Environment) -> Result<Environment> {
        Ok(Environment {
            settings: settings(&env.settings, record, &self.dir(record.id))?,
            password_env: env.password_env.clone(),
            terminal: env.terminal,
            time_zone: env.time_zone.clone(),
            keep_ledger_key: true,
            // Not there: a preview is changed by its commands, not by a file.
            settings_from: self.dir(record.id).join(brand::SETTINGS_FILE),
            ..Environment::default()
        })
    }
}

/// The settings of the preview of `record`, in `dir`: the built-in ones, and of the live site's
/// those on this list. A setting that is not on it stays behind, and a secret is never put on it.
/// Nothing is read from the environment, which wins over a file and may name the live database.
fn settings(live: &Settings, record: &Record, dir: &Path) -> Result<Settings> {
    let mut own = Settings::default();
    own.app.name.clone_from(&live.app.name);
    own.app.base_url.clone_from(&record.address);
    own.app.environment = Kind::Development;
    own.http.bind = SocketAddr::new(record.bind, record.port).to_string();
    own.database.url = match &record.database {
        Some(url) => url.clone(),
        None => {
            let file = dir.join("site.sqlite").display().to_string();
            format!("sqlite://{}", file.replace('\\', "/"))
        }
    };
    own.storage.files_dir = dir.join("files");
    own.plugins.dir = dir.join("plugins");
    own.plugins.allow_unsigned = live.plugins.allow_unsigned;
    own.plugins
        .trusted_keys
        .clone_from(&live.plugins.trusted_keys);
    own.plugins
        .revoked_keys
        .clone_from(&live.plugins.revoked_keys);
    own.plugins.fuel_per_call = live.plugins.fuel_per_call;
    own.plugins.max_memory_bytes = live.plugins.max_memory_bytes;
    own.plugins.call_timeout_ms = live.plugins.call_timeout_ms;
    own.plugins.trust_official_publisher = live.plugins.trust_official_publisher;
    own.plugins.quotas = live.plugins.quotas.clone();
    own.plugins.catalogue.enabled = false;
    own.plugins.catalogue.daily_look = false;
    // Not the development server of the frontend, nor the render service: they are the live site's,
    // and would be given the preview's pages.
    own.assets.build_dir.clone_from(&live.assets.build_dir);
    own.text = live.text.clone();
    // Never `cors_origins`: pages of another origin have no business in a preview.
    own.api.enabled = record.web_api;
    own.api.requests_per_minute = live.api.requests_per_minute;
    own.api.client_requests_per_minute = live.api.client_requests_per_minute;
    own.api.max_body_bytes = live.api.max_body_bytes;
    own.preview = PreviewSettings {
        name: Some(record.name.clone()),
        made_from: Some(dir.join(BEGUN)),
    };
    let mut media = serde_json::Map::new();
    for name in [
        "upload",
        "quotas",
        "image_work",
        "uploads",
        "renditions",
        "serve",
        "gc_grace_secs",
        "signed_url_max_secs",
    ] {
        if let Some(value) = live.media.get(name) {
            media.insert(name.to_owned(), value.clone());
        }
    }
    own.media = serde_json::from_value(media.into()).map_err(Error::internal)?;
    own.validate()?;
    Ok(own)
}

/// `corlith preview`.
pub async fn run(
    command: PreviewCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let previews = Previews::of(env)?;
    match command {
        PreviewCommand::Create(command) => {
            boxed(|| create(&command, &previews, env, io, operator)).await
        }
        PreviewCommand::List { json } => list(&previews, json, io),
        PreviewCommand::Serve {
            name,
            with_assistant,
        } => {
            let (record, _used) = previews.open(&name)?;
            let mut there = previews.environment(&record, env)?;
            if with_assistant {
                lend_the_model(&mut there, env);
            }
            io.line(format!("{} is at {}", record.name, record.address))?;
            io.out.flush().map_err(Error::internal)?;
            let expires = record.expires;
            boxed(|| serve::run(&there, until(expires))).await
        }
        PreviewCommand::Run {
            name,
            with_assistant,
            command,
        } => {
            let command = parsed(command)?;
            let (record, _used) = previews.open(&name)?;
            let mut there = previews.environment(&record, env)?;
            if with_assistant {
                lend_the_model(&mut there, env);
            }
            boxed(|| crate::run(command, &there, io, operator)).await
        }
        PreviewCommand::Diff { name, json } => {
            boxed(|| diff(&name, json, &previews, env, io, operator)).await
        }
        PreviewCommand::Promote(command) => {
            boxed(|| promote(&command, &previews, env, io, operator)).await
        }
        PreviewCommand::Delete {
            name,
            expired,
            leave_database,
        } => boxed(|| delete(name, (expired, leave_database), &previews, env, io)).await,
        PreviewCommand::Adopt { yes } => boxed(|| adopt(yes, &previews, env, io, operator)).await,
        PreviewCommand::Tool(tool::PreviewTools(command)) => {
            boxed(|| tool::run(&command, env, io, operator)).await
        }
    }
}

/// Give `preview` the way to the language model of `live`, for the site assistant alone (the package
/// assistant stays without one) and only as long as this process runs: nothing of it is written to
/// the preview. Only where the operator says
/// so on the command line, since a preview asks no other server by itself. Of the live site's
/// providers only the one that assistant asks is there, and no key of another (eightieth review BU9).
fn lend_the_model(preview: &mut Environment, live: &Environment) {
    let mut ai = live.settings.ai.clone();
    ai.plugin_assistant_provider = None;
    if let Some(chosen) = &ai.site_assistant_provider {
        ai.providers.retain(|name, _| name == chosen);
        ai.api_key = None;
    } else {
        ai.providers.clear();
    }
    preview.settings.ai = ai;
    preview.settings.ai.site_assistant = true;
    preview.site_assistant_only = true;
    preview.provider.clone_from(&live.provider);
}

/// Completes when the server is told to stop, or when the preview is over (`expires`). Asked of the
/// clock each time, since a machine that sleeps does not count the time.
async fn until(expires: DateTime<Utc>) {
    let over = async {
        while let Ok(left) = (expires - Utc::now()).to_std() {
            tokio::time::sleep(left.min(std::time::Duration::from_secs(60))).await;
        }
    };
    tokio::select! {
        () = serve::shutdown_signal() => {}
        () = over => tracing::warn!("this preview is over: its server stops"),
    }
}

/// The command in `words`, for a preview. Refused are those that ask the settings file, which a
/// preview does not have, or replace the whole site, which makes it no preview of this one.
fn parsed(words: Vec<String>) -> Result<Command> {
    let refused = |why: &str| Err(Error::invalid("command", why.to_owned()));
    let all = std::iter::once(brand::SLUG.to_owned()).chain(words);
    let matches = Cli::command()
        .try_get_matches_from(all)
        .map_err(|error| Error::invalid("command", error.to_string()))?;
    let given = |name: &str| matches.value_source(name) == Some(ValueSource::CommandLine);
    if given("settings") || given("log_format") || given("unless_production") {
        return refused(
            "a preview has its own settings: leave the options of `corlith` itself out",
        );
    }
    let cli = Cli::from_arg_matches(&matches)
        .map_err(|error| Error::invalid("command", error.to_string()))?;
    match &cli.command {
        Command::Serve => refused("corlith preview serve runs a preview's server"),
        Command::Preview(PreviewCommand::Tool(_)) => Ok(cli.command),
        Command::Preview(_) => refused("a preview has no previews"),
        Command::Setup(_) | Command::Targets(_) | Command::Sync(_) | Command::Transfer(_) => {
            refused("is not one a preview has: it goes by the settings file of a site")
        }
        Command::Restore(_) => refused(
            "a preview is a copy of this site: delete it and make another in place of a restore",
        ),
        Command::Healthcheck
        | Command::Migrate
        | Command::User(_)
        | Command::Role(_)
        | Command::Plugin(_)
        | Command::Config(_)
        | Command::Ai(_)
        | Command::Audit(_)
        | Command::Db(_)
        | Command::Jobs(_)
        | Command::Cache(_)
        | Command::Agent(_)
        | Command::Approval(_)
        | Command::Maintenance(_)
        | Command::Content(_)
        | Command::Import(_)
        | Command::Term(_)
        | Command::Type(_)
        | Command::Listing(_)
        | Command::Assist(_)
        | Command::Menu(_)
        | Command::Mail(_)
        | Command::Backup(_)
        | Command::Personal(_)
        | Command::Api(_)
        | Command::Search(_)
        | Command::Theme(_)
        | Command::Design(_)
        | Command::State(_)
        | Command::Log(_)
        | Command::Media(_)
        | Command::Translations(_)
        | Command::Scaffold(_)
        | Command::Completion { .. }
        | Command::Tool(_) => Ok(cli.command),
    }
}

/// A name that is a label of a host name too.
fn check_name(name: &str) -> Result<()> {
    let plain = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-';
    let ends = |c: Option<&u8>| c.is_some_and(|c| *c != b'-');
    let bytes = name.as_bytes();
    if (1..=32).contains(&bytes.len())
        && bytes.iter().all(|c| plain(*c))
        && ends(bytes.first())
        && ends(bytes.last())
    {
        return Ok(());
    }
    Err(Error::invalid(
        "name",
        "takes 1 to 32 lower-case letters, digits and hyphens, none of them at an end",
    ))
}

/// The host of `url`, without its port.
fn host(url: &str) -> Option<String> {
    let url: axum::http::Uri = url.parse().ok()?;
    url.scheme()?;
    url.host().map(str::to_ascii_lowercase)
}

/// `address` as a browser names it in a request: without a `/` at its end, and without the port
/// that its scheme has anyway.
fn as_asked(address: &str) -> String {
    let address = address.trim_end_matches('/');
    let port = match address.split_once("://") {
        Some((scheme, _)) if scheme.eq_ignore_ascii_case("http") => ":80",
        Some((scheme, _)) if scheme.eq_ignore_ascii_case("https") => ":443",
        _ => return address.to_owned(),
    };
    address.strip_suffix(port).unwrap_or(address).to_owned()
}

/// The port of the new preview: the one asked for, or the first that nobody has.
fn port(command: &CreatePreview, others: &[Record], live: &str) -> Result<u16> {
    let live = live.parse::<SocketAddr>().ok().map(|at| at.port());
    let taken = |port: u16| live == Some(port) || others.iter().any(|other| other.port == port);
    let free = |port: u16| TcpListener::bind((command.bind, port)).is_ok();
    match command.port {
        Some(0) => Err(Error::invalid("port", "is a number from 1 on")),
        Some(port) if taken(port) => Err(Error::conflict(format!(
            "port {port} is that of this site or of another preview"
        ))),
        Some(port) => Ok(port),
        None => (FIRST_PORT..FIRST_PORT + 1000)
            .find(|port| !taken(*port) && free(*port))
            .ok_or_else(|| Error::conflict("no port from 8100 on is free: name one with --port")),
    }
}

/// The database of the site here, without the site around it.
async fn database(env: &Environment) -> Result<Db> {
    match &env.db {
        Some(db) => Ok(db.clone()),
        None => Db::connect(&env.settings.database).await,
    }
}

/// Refused unless every migration of this release is applied to the site here, and none is applied
/// by looking.
async fn up_to_date(env: &Environment) -> Result<()> {
    let migrations = env.builder().migrations()?;
    let db = database(env).await?;
    kernel::refuse_marked(&env.settings.preview, &db).await?;
    let site = Site {
        settings: &env.settings,
        db: &db,
        migrations: &migrations,
    };
    match site.applied().await? {
        None => Err(Error::conflict("there is no site here to preview")),
        Some(applied) if applied.len() < migrations.len() => Err(Error::conflict(
            "migrations of this release are pending: run corlith migrate first",
        )),
        Some(_) => Ok(()),
    }
}

/// The database `variable` names for a preview, which must hold nothing.
async fn named_database(variable: &str, env: &Environment) -> Result<String> {
    let url = env
        .secret(variable)
        .filter(|url| !url.trim().is_empty())
        .ok_or_else(|| {
            Error::invalid(
                "database_url_env",
                format!("the environment variable {variable} is not set"),
            )
        })?;
    let mut settings = Settings::default().database;
    settings.url.clone_from(&url);
    // The error of a connection may name the server; the URL, with the password, is in none.
    let db = Db::connect(&settings).await?;
    if corlith_backup::holds_nothing(&db).await? {
        Ok(url)
    } else {
        Err(Error::conflict(format!(
            "the database {variable} names holds something. A preview takes only an empty one: \
             nothing was changed"
        )))
    }
}

async fn create(
    command: &CreatePreview,
    previews: &Previews,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    check_name(&command.name)?;
    env.settings.validate()?;
    let _one = previews.lock()?;
    up_to_date(env).await?;
    clean(previews, env, io).await?;
    let others = previews.all()?;
    if others.iter().any(|other| other.name == command.name) {
        return Err(Error::conflict(format!(
            "there is a preview `{}`: corlith preview delete {0} deletes it",
            command.name
        )));
    }
    let port = port(command, &others, &env.settings.http.bind)?;
    let address = match &command.address {
        Some(address) => as_asked(address),
        None => format!("http://{}.localhost:{port}", command.name),
    };
    let own = host(&address).ok_or_else(|| {
        Error::invalid("address", "is an address such as https://try.example.org")
    })?;
    // A browser sends the cookies of a host to every port of it.
    let shared = Some(&own) == host(&env.settings.app.base_url).as_ref()
        || others
            .iter()
            .any(|other| Some(&own) == host(&other.address).as_ref());
    if shared {
        return Err(Error::invalid(
            "address",
            "has the host of this site or of another preview, and a browser would send the \
             sessions of one to the other: give the preview a host of its own",
        ));
    }
    let database = match &command.database_url_env {
        Some(variable) => Some(named_database(variable, env).await?),
        None => None,
    };

    let created = Utc::now();
    let mut record = Record {
        id: Uuid::now_v7(),
        name: command.name.clone(),
        ready: false,
        whole: command.whole,
        web_api: command.web_api,
        bind: command.bind,
        port,
        address,
        created,
        expires: created + chrono::Duration::days(i64::from(command.keep_days)),
        database,
    };
    // Everything the settings refuse is refused before anything is made.
    let there = previews.environment(&record, env)?;
    let dir = previews.dir(record.id);
    std::fs::create_dir(&dir)
        .and_then(|()| private(&dir))
        .map_err(|error| previews.failed(error))?;
    let made = async {
        previews.write(&record)?;
        let making: std::pin::Pin<Box<dyn Future<Output = Result<Begun>>>> =
            boxed(|| fill(&record, &there, env, io, operator));
        let begun = making.await?;
        begun.write(&dir.join(BEGUN))?;
        record.ready = true;
        previews.write(&record)
    };
    if let Err(error) = made.await {
        let gone = remove(&record, false, previews, env, io).await;
        return Err(match gone {
            Ok(()) => Error::conflict(format!("{error}. No preview was made")),
            Err(left) => Error::conflict(format!(
                "{error}. No preview was made, and what there is of it was not removed: {left}"
            )),
        });
    }
    io.line(told_created(&record))
}

/// What to do next, once a preview is there.
fn told_created(record: &Record) -> String {
    let name = &record.name;
    let mut text = format!(
        "Made the preview {name}, which is over on {}.\n  corlith preview serve {name}   serves \
         it at {}\n  corlith preview run {name} user create …   makes an account to sign in there \
         with",
        record.expires.format("%Y-%m-%d"),
        record.address,
    );
    text.push_str(if record.whole {
        "\nEverybody's data is in it. Accounts have their passwords, and no two-step sign-in."
    } else {
        "\nPersonal data was taken out of it: accounts have no password."
    });
    if record.web_api {
        text.push_str("\nIts web API answers, to tokens made there.");
    }
    let _ = write!(
        text,
        "\nIt sends no mail, asks no other server for anything and publishes nothing by schedule."
    );
    text
}

/// Put a copy of the site of `env` into that of `there`, and say what the two hold.
async fn fill(
    record: &Record,
    there: &Environment,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<Begun> {
    let actor = Actor::operator(operator);
    // Before the copy: what changes while it is written is a change of the live site.
    let live = {
        let setup = env.setup().await?;
        kernel::state::of(setup.context(), &actor).await?
    };
    let mut work = Work::begin(env)?;
    let restored = async {
        let file = copy_here(record.whole, &work, env, io, operator).await?;
        let bytes = file.metadata().map_err(Error::storage)?.len();
        if let Ok(free) = fs4::available_space(work.dir())
            && bytes.saturating_mul(2).saturating_add(SPARE) > free
        {
            return Err(Error::storage(
                "the disk of this site's files has too little room for a preview",
            ));
        }
        let restore = RestoreCommand {
            file,
            key: BackupKey {
                key_file: None,
                unencrypted: true,
            },
            replace: false,
            keep_api_tokens: false,
            keep_jobs: false,
            sanitised: !record.whole,
            any_size: true,
            files_to: Some("local".to_owned()),
        };
        backup::restore(restore, there, io, operator).await
    };
    let restored = restored.await;
    work.end();
    restored?;
    {
        let setup = there.setup().await?;
        kernel::mark(setup.context(), &actor, record.id).await?;
        governance::forget_site_keys(setup.context(), &actor).await?;
    }
    // As it opens from now on, with keys of its own.
    let setup = there.setup().await?;
    let preview = kernel::state::of(setup.context(), &actor).await?;
    Ok(Begun { preview, live })
}

/// Delete what is over its age, and what was stopped while it was made: nobody makes one now, for
/// the caller has the lock.
async fn clean(previews: &Previews, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    for record in previews.all()? {
        let why = match (record.ready, record.expired()) {
            (false, _) => "was stopped while it was made",
            (_, true) => "is over its age",
            _ => continue,
        };
        // One that cannot be deleted does not keep another from being made.
        match remove(&record, false, previews, env, io).await {
            Ok(()) => io.line(format!("Deleted {}, which {why}.", record.name))?,
            Err(error) => io.line(format!(
                "{} {why} and could not be deleted: {error}",
                record.name
            ))?,
        }
    }
    Ok(())
}

/// Delete the preview of `record`: the tables of a database that says it is this preview's, unless
/// it is to be left, and the preview's directory. Refused when the site here runs on its database.
async fn remove(
    record: &Record,
    leave_database: bool,
    previews: &Previews,
    env: &Environment,
    io: &mut Io<'_>,
) -> Result<()> {
    let used = previews.in_use(record.id)?;
    match used.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Err(Error::conflict(format!(
                "`{}` is in use: stop its server and what runs there first",
                record.name
            )));
        }
        Err(TryLockError::Error(error)) => return Err(previews.failed(error)),
    }
    // Asked of the database itself: two addresses may lead to one (seventy-eighth review BS1).
    if kernel::marked_in(&database(env).await?).await? == Some(record.id) {
        return Err(Error::conflict(format!(
            "this site runs on the database of `{}`. Nothing was deleted: corlith preview adopt \
             makes it the site's own",
            record.name
        )));
    }
    let found = match &record.database {
        Some(url) if !leave_database => empty(record, url, env).await?,
        _ => Found::Nothing,
    };
    match found {
        Found::Nothing => {}
        // A copy that was stopped before it was marked, or what somebody put there since: whose it
        // is cannot be known, and with the record gone nobody would know of it at all (seventy-eighth
        // review BS7).
        Found::Unmarked if !record.ready => {
            return Err(Error::conflict(format!(
                "the database given for `{0}` holds something and does not say whose it is. It may \
                 be a whole copy of this site, with its keys, so the preview stays listed. Empty \
                 that database, then run corlith preview delete {0}; or leave it as it is with \
                 --leave-database",
                record.name
            )));
        }
        Found::Unmarked | Found::Another => io.line(format!(
            "The database made for {} does not say that it is that preview's, and was left as it \
             is.",
            record.name
        ))?,
    }
    // The record goes last: without it nobody would know what the rest is.
    let mut left = record.clone();
    left.ready = false;
    previews.write(&left)?;
    let dir = previews.dir(record.id);
    for entry in std::fs::read_dir(&dir).map_err(|error| previews.failed(error))? {
        let entry = entry.map_err(|error| previews.failed(error))?;
        if entry.file_name() != RECORD {
            gone(&entry.path())
                .await
                .map_err(|error| previews.failed(error))?;
        }
    }
    gone(&dir).await.map_err(|error| previews.failed(error))?;
    drop(used);
    let _ = std::fs::remove_file(previews.0.join(format!("{}.lock", record.id)));
    Ok(())
}

/// Remove `path` and what is in it. A link is removed, not what it leads to. Tried for a while: on
/// Windows a file cannot be removed until the last connection to a database in it is closed.
async fn gone(path: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        let there = match path.symlink_metadata() {
            Ok(there) => there,
            // SQLite removes what stands beside its file when the last connection closes.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let removed = if there.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        match removed {
            Err(_) if tries < 20 => tries += 1,
            done => return done,
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// What is left in a preview's database once it was emptied, as far as it says that it is one.
enum Found {
    Nothing,
    /// Something, and no mark.
    Unmarked,
    /// The mark of another preview.
    Another,
}

/// Empty the database at `url`, if it is marked as that of the preview of `record`.
async fn empty(record: &Record, url: &str, env: &Environment) -> Result<Found> {
    let mut settings = Settings::default().database;
    url.clone_into(&mut settings.url);
    let db = Db::connect(&settings).await?;
    if corlith_backup::holds_nothing(&db).await? {
        return Ok(Found::Nothing);
    }
    match kernel::marked_in(&db).await? {
        Some(id) if id == record.id => {}
        Some(_) => return Ok(Found::Another),
        None => return Ok(Found::Unmarked),
    }
    let migrations = env.builder().migrations()?;
    let site = Site {
        settings: &env.settings,
        db: &db,
        migrations: &migrations,
    };
    corlith_backup::clear(&site).await?;
    Ok(Found::Nothing)
}

/// Make the database of a preview, which the site here was pointed at, the site's own. The record
/// goes first: stopped after that, the database still says whose it was, and this can be run again.
async fn adopt(
    yes: bool,
    previews: &Previews,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    env.settings.validate()?;
    let _one = previews.lock()?;
    let Some(id) = kernel::marked_in(&database(env).await?).await? else {
        return Err(Error::conflict(
            "this site's database is not a preview's: there is nothing to adopt",
        ));
    };
    let record = previews.all()?.into_iter().find(|record| record.id == id);
    let used = previews.in_use(id)?;
    match used.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Err(Error::conflict(
                "that preview is in use: stop its server and what runs there first",
            ));
        }
        Err(TryLockError::Error(error)) => return Err(previews.failed(error)),
    }
    let name = record.as_ref().map_or_else(
        || "a preview that is not listed here".to_owned(),
        |record| format!("the preview {}", record.name),
    );
    if !yes {
        crate::sync::confirm(
            &format!(
                "This site's database is that of {name}. From now on it is the site's own: the \
                 site sends mail, asks other servers and publishes by schedule from it, and the \
                 preview is no longer listed."
            ),
            "run it with --yes",
            env.terminal,
            io,
        )?;
    }
    let dir = previews.dir(id);
    if record.is_some() {
        std::fs::remove_file(dir.join(RECORD)).map_err(|error| previews.failed(error))?;
    }
    let setup = env.builder().adopting_preview().setup().await?;
    governance::adopt_preview(setup.context(), &Actor::operator(operator)).await?;
    drop(used);
    let _ = std::fs::remove_file(previews.0.join(format!("{id}.lock")));
    io.line("The database is this site's own now. Nothing in it was changed.")?;
    if dir.is_dir() {
        io.line(format!(
            "What else the preview had, its files and plugins, is still in {}. It is not used \
             unless your settings name it, and not deleted for you.",
            dir.display()
        ))?;
    }
    Ok(())
}

async fn delete(
    name: Option<String>,
    (expired, leave_database): (bool, bool),
    previews: &Previews,
    env: &Environment,
    io: &mut Io<'_>,
) -> Result<()> {
    let _one = previews.lock()?;
    let chosen = match &name {
        Some(name) => vec![previews.named(name)?],
        None => {
            let mut all = previews.all()?;
            all.retain(|record| expired && record.expired());
            all
        }
    };
    if chosen.is_empty() {
        return io.line("No preview is over its age.");
    }
    for record in chosen {
        remove(&record, leave_database, previews, env, io).await?;
        io.line(format!("Deleted {}.", record.name))?;
    }
    Ok(())
}

/// What is told of a preview: the URL of a database of its own is not.
fn told(record: &Record) -> serde_json::Value {
    json!({
        "name": record.name,
        "id": record.id,
        "ready": record.ready,
        "expired": record.expired(),
        "personal_data": record.whole,
        "web_api": record.web_api,
        "address": record.address,
        "created": record.created,
        "expires": record.expires,
        "own_database": record.database.is_some(),
    })
}

fn print(value: &impl Serialize, io: &mut Io<'_>) -> Result<()> {
    io.line(serde_json::to_string_pretty(value).map_err(Error::internal)?)
}

fn list(previews: &Previews, json: bool, io: &mut Io<'_>) -> Result<()> {
    let all = previews.all()?;
    if json {
        let all: Vec<_> = all.iter().map(told).collect();
        return print(&json!({ "previews": all }), io);
    }
    if all.is_empty() {
        return io.line("No previews. corlith preview create NAME makes one.");
    }
    for record in all {
        let state = if !record.ready {
            "not finished"
        } else if record.expired() {
            "over"
        } else {
            "ready"
        };
        io.line(format!(
            "{}  {}  {state}, made {}, over on {}, {}",
            record.name,
            record.address,
            record.created.format("%Y-%m-%d %H:%M"),
            record.expires.format("%Y-%m-%d"),
            if record.whole {
                "with personal data"
            } else {
                "without personal data"
            },
        ))?;
    }
    Ok(())
}

/// Both sites, open.
struct Both {
    preview: Setup,
    live: Setup,
}

impl Both {
    async fn open(record: &Record, previews: &Previews, env: &Environment) -> Result<Self> {
        let there = previews.environment(record, env)?;
        Ok(Self {
            preview: there.setup().await?,
            live: env.setup().await?,
        })
    }

    fn contexts(&self) -> [&AppContext; 2] {
        [self.preview.context(), self.live.context()]
    }
}

/// What a comparison does not look at, in the words it is told in.
const NOT_COMPARED: &str = "accounts, roles, API tokens, agents, plugins and what they keep, what \
                            people put on their public cards, secrets and what `settings` hold";

async fn diff(
    name: &str,
    as_json: bool,
    previews: &Previews,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let (record, _used) = previews.open(name)?;
    let begun = Begun::read(&previews.dir(record.id).join(BEGUN))?;
    let both = Both::open(&record, previews, env).await?;
    let actor = Actor::operator(operator);
    let compared = kernel::compared(both.contexts(), &actor, &begun).await?;
    let changes = compared.changes;
    // For the page of previews at the site.
    if let Err(error) = kept::keep(&previews.dir(record.id), &changes) {
        tracing::warn!("the page of previews will not show this comparison: {error}");
    }
    let of = |side: Side| changes.iter().filter(move |change| change.side == side);
    if as_json {
        let all = json!({
            "preview": told(&record),
            "counts": Counts::of(&changes),
            "changes": changes,
            "not_compared": NOT_COMPARED,
        });
        return print(&all, io);
    }
    for (side, title) in [
        (Side::Preview, "Changed in the preview"),
        (Side::Live, "Changed on this site since it was made"),
        (Side::Both, "Changed on both, and not alike"),
        (Side::Same, "Changed on both alike"),
    ] {
        let mut found = of(side).peekable();
        if found.peek().is_none() {
            continue;
        }
        io.line(format!("{title} ({}):", of(side).count()))?;
        for change in found {
            io.line(format!("  {}", line(change)))?;
        }
    }
    if changes.is_empty() {
        io.line(format!("Nothing differs since {name} was made."))?;
    }
    io.line(format!("Not compared: {NOT_COMPARED}."))
}

/// A change as one line. Names in it come from the sites.
fn line(change: &Change) -> String {
    let mut text = render::printable(&change.to_string());
    if !change.stand_ins.is_empty() {
        text.push_str(" — holds something in place of personal data, so it is not brought over");
    }
    text
}

fn show(report: &Report, io: &mut Io<'_>) -> Result<()> {
    let printable = render::printable;
    let mut section = |title: &str, lines: Vec<String>| -> Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        io.line(format!("{title} ({}):", lines.len()))?;
        lines
            .iter()
            .try_for_each(|line| io.line(format!("  {}", printable(line))))
    };
    let brings = report.brings.iter().map(|one| {
        let how = match one.how {
            How::Created => "create",
            How::Changed => "change",
            How::Deleted => "DELETE",
        };
        let mut text = format!("{how} {}", one.name);
        if one.how == How::Changed && !one.parts.is_empty() {
            let _ = write!(text, " ({})", parts_told(&one.parts));
        }
        if !one.notes.is_empty() {
            let _ = write!(text, ": {}", one.notes.join("; "));
        }
        text
    });
    section("Brings", brings.collect())?;
    section(
        "Does not bring what changed on both sides",
        report.conflicts.iter().map(ToString::to_string).collect(),
    )?;
    let stays = |all: &[promote::Stays]| {
        all.iter()
            .map(|one| format!("{}: {}", one.name, one.why))
            .collect()
    };
    section("Cannot bring", stays(&report.refused))?;
    section("Left for you", stays(&report.left))?;
    io.line(format!("Never brought: {NOT_COMPARED}."))
}

/// Compare the two as they are now, and decide what is brought.
async fn planned(
    both: &Both,
    begun: &Begun,
    record: &Record,
    choice: &Choice,
    operator: &OperatorKey,
) -> Result<(Plan, kernel::state::State)> {
    let actor = Actor::operator(operator);
    let compared = kernel::compared(both.contexts(), &actor, begun).await?;
    let origin = Origin {
        id: record.id,
        name: record.name.clone(),
    };
    let plan = promote::plan(
        both.contexts(),
        &Invoker::operator(operator),
        origin,
        (&compared.changes, &compared.now),
        choice,
    )
    .await?;
    Ok((plan, compared.now))
}

async fn promote(
    command: &PromotePreview,
    previews: &Previews,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let _one = previews.lock()?;
    let (record, _used) = previews.open(&command.name)?;
    let begun_file = previews.dir(record.id).join(BEGUN);
    let mut begun = Begun::read(&begun_file)?;
    let both = Both::open(&record, previews, env).await?;
    let choice = Choice {
        only: command.only.clone(),
        delete: command.delete.clone(),
    };
    let (plan, _) = boxed(|| planned(&both, &begun, &record, &choice, operator)).await?;
    let digest = plan.report.digest.clone();
    if command.dry_run && command.json {
        return print(&json!({ "dry_run": true, "plan": plan.report }), io);
    }
    if !command.json {
        show(&plan.report, io)?;
    }
    if command.dry_run {
        return io.line(format!(
            "Nothing was changed. To do exactly this: the same command with --expect {digest} in \
             place of --dry-run"
        ));
    }
    // Also when nothing is left to bring: what was shown is not what would be done now.
    if command
        .expect
        .as_ref()
        .is_some_and(|shown| *shown != digest)
    {
        return Err(changed("since the plan with that digest was shown"));
    }
    if plan.is_empty() {
        if command.json {
            return print(&json!({ "dry_run": false, "plan": plan.report }), io);
        }
        return io.line("There is nothing to bring.");
    }
    match &command.expect {
        Some(_) => {}
        None if command.json => {
            return Err(unagreed(
                "--json asks nothing: give the digest with --expect",
            ));
        }
        None => crate::sync::confirm(
            "This changes the site here, which is backed up first.",
            "run it with --dry-run, then with --expect and the digest that prints",
            env.terminal,
            io,
        )?,
    }

    // What the backup says goes nowhere when JSON is asked for.
    let mut nowhere = std::io::sink();
    let mut said = if command.json {
        Io {
            out: &mut nowhere,
            input: &mut *io.input,
        }
    } else {
        Io {
            out: &mut *io.out,
            input: &mut *io.input,
        }
    };
    let backups = Backups(&previews.0);
    let before = back_up(&backups, previews, env, &mut said, operator).await?;
    let made = boxed(|| planned(&both, &begun, &record, &choice, operator)).await;
    let (plan, now) = match made {
        Ok(made) if made.0.report.digest == digest => made,
        other => {
            let _ = std::fs::remove_file(&before);
            other?;
            return Err(changed("while it was agreed to and backed up"));
        }
    };
    if let Err(error) = backups.remember(&before) {
        said.line(format!(
            "That backup will never be removed for you: {error}"
        ))?;
    }

    let mut done = Done::default();
    let [_, live] = both.contexts();
    let invoker = Invoker::operator(operator);
    let ran = boxed(|| promote::run(live, &invoker, &plan, &mut done)).await;
    // Also of a run that stopped: what it brought is no change any more.
    done.settle([&mut begun.preview, &mut begun.live], &now);
    begun.write(&begun_file)?;
    // What was found before is not how the two stand now.
    kept::forget(&previews.dir(record.id))?;
    let summary = format!(
        "{} configuration document(s), {} item(s) saved, {} deleted",
        done.documents.len(),
        done.revisions.len(),
        done.deleted.len()
    );
    if let Err(error) = ran {
        return Err(Error::conflict(format!(
            "stopped part way. Brought before that: {summary}. {error}. Compare again with corlith \
             preview diff {}; the backup from before is {}",
            record.name,
            before.display()
        )));
    }
    backups.keep_the_newest("promotions", &mut said)?;
    if command.json {
        return print(
            &json!({ "dry_run": false, "plan": plan.report, "done": done, "backup": before }),
            io,
        );
    }
    io.line(format!("Brought from {}: {summary}.", record.name))
}

fn unagreed(why: &str) -> Error {
    Error::invalid(corlith_tools::CONFIRM_FIELD, why.to_owned())
}

fn changed(when: &str) -> Error {
    Error::conflict(format!(
        "the preview or this site changed {when}. Nothing was brought: look at it again"
    ))
}

/// Back the site here up before it is changed, and say how to go back.
async fn back_up(
    backups: &Backups<'_>,
    previews: &Previews,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<PathBuf> {
    let before = backups.free_name();
    // Under its name only when it is whole. One that is there was left by a run that was killed.
    let made = previews.0.join("before.part");
    let _ = std::fs::remove_file(&made);
    let there = backup::create_if_there(env, io, operator, (&made, &before))
        .await?
        .ok_or_else(|| Error::internal("a site that was open is not there"))?;
    std::fs::rename(&made, &before).map_err(Error::storage)?;
    let file = crate::remote::quote(&before.display().to_string())?;
    io.line(way_back(&file, &there))?;
    Ok(before)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eightieth review BU9: a preview that is lent the model has the provider its assistant asks,
    /// and no key of another.
    #[test]
    fn only_the_provider_that_is_asked_is_lent() {
        let mut live = Environment::default();
        let ai = &mut live.settings.ai;
        ai.api_key = Some("key-of-the-own".into());
        ai.plugin_assistant_provider = Some("other".to_owned());
        for name in ["asked", "other"] {
            let described = serde_json::json!({ "provider": "anthropic", "api_key": name });
            let described = serde_json::from_value(described).expect("a provider");
            ai.providers.insert(name.to_owned(), described);
        }
        let lent = |live: &Environment| {
            let mut preview = Environment::default();
            lend_the_model(&mut preview, live);
            preview.settings.ai
        };
        let own = lent(&live);
        assert_eq!(own.api_key(), Some("key-of-the-own"));
        assert!(own.providers.is_empty() && own.plugin_assistant_provider.is_none());
        live.settings.ai.site_assistant_provider = Some("asked".to_owned());
        let named = lent(&live);
        assert_eq!(named.api_key(), None);
        assert_eq!(named.providers.keys().collect::<Vec<_>>(), ["asked"]);
    }

    fn record(web_api: bool) -> Record {
        let now = Utc::now();
        Record {
            id: Uuid::now_v7(),
            name: "spring".to_owned(),
            ready: true,
            whole: false,
            web_api,
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 8100,
            address: "http://spring.localhost:8100".to_owned(),
            created: now,
            expires: now + chrono::Duration::days(1),
            database: None,
        }
    }

    /// Everything of the live site that leads outside, or opens something, is set; none of it is
    /// the preview's (seventy-eighth review BS4, BS5, BS10).
    #[test]
    fn a_preview_has_no_setting_that_leads_out_of_it() {
        const SECRET: &str = "secret-of-the-site";
        let mut live = Settings::default();
        live.database.owner_url = Some(format!("postgres://{SECRET}"));
        live.ssr.enabled = true;
        live.assets.dev_server_url = Some("http://localhost:5173".to_owned());
        live.api.enabled = true;
        live.api.cors_origins = vec!["https://app.example.org".to_owned()];
        live.api.requests_per_minute = 7;
        live.ai.api_key = Some(SECRET.into());
        live.ai.providers.insert(
            "other".to_owned(),
            serde_json::from_value(json!({ "provider": "anthropic", "api_key": SECRET }))
                .expect("a provider"),
        );
        live.ai.plugin_assistant_provider = Some("other".to_owned());
        live.mail = serde_json::from_value(json!({ "transport": "smtp", "password": SECRET }))
            .expect("mail settings");
        live.media = serde_json::from_value(json!({
            "s3": { "secret_access_key": SECRET },
            "public_backend": "s3",
            "temp_dir": SECRET,
        }))
        .expect("media settings");
        let builtin = Settings::default();
        let dir = std::env::temp_dir();
        for open in [false, true] {
            let own = settings(&live, &record(open), &dir).expect("settings");
            assert_eq!(own.ssr, builtin.ssr);
            assert!(!own.ssr.enabled);
            assert_eq!(own.assets.dev_server_url, None);
            assert_eq!(own.api.enabled, open);
            assert!(own.api.cors_origins.is_empty());
            assert_eq!(own.api.requests_per_minute, 7);
            assert_eq!(own.database.owner_url, None);
            assert_eq!(own.ai, builtin.ai);
            assert_eq!(own.ai.api_key, None);
            assert_eq!(own.mail.get("transport"), None);
            assert_eq!(own.mail.get("password"), None);
            for name in ["s3", "public_backend", "temp_dir"] {
                assert_eq!(own.media.get(name), None, "{name}");
            }
        }
    }

    #[test]
    fn an_address_is_what_a_browser_asks_for() {
        for (given, asked) in [
            ("http://x.example:80", "http://x.example"),
            ("HTTPS://x.example:443/", "HTTPS://x.example"),
            ("https://x.example:80", "https://x.example:80"),
            ("http://x.example:8080", "http://x.example:8080"),
            ("http://[::1]:80", "http://[::1]"),
            ("nowhere", "nowhere"),
        ] {
            assert_eq!(as_asked(given), asked);
        }
    }

    /// A copy with everybody's data in it is not made at a production site without its name.
    #[test]
    fn a_whole_copy_weighs_more_than_one_without_personal_data() {
        let weighs = |args: &[&str]| {
            let all = ["corlith", "preview", "create", "spring"]
                .iter()
                .chain(args);
            let cli = <Cli as clap::Parser>::try_parse_from(all).expect("parses");
            match cli.command {
                Command::Preview(command) => command.weighs(),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(weighs(&[]), Weight::Light);
        assert_eq!(weighs(&["--whole"]), Weight::Copies);
    }
}
