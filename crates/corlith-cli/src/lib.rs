//! The `corlith` command line.
//!
//! Commands are thin: they parse arguments, call the kernel's services (built exactly as
//! the server builds them, see [`Environment`]) and print the outcome. There is no business
//! logic here. Every command function writes to an [`Io`] so tests can drive it.
//!
//! Secrets are never taken from plain arguments: passwords come from standard input
//! (`--password-stdin`) or `CORLITH_PASSWORD`, signing keys from files.

pub mod ai;
pub mod api;
mod assist;
pub mod audit;
mod backup;
pub mod catalogue;
mod completion;
pub mod db;
pub mod design;
pub mod files;
pub mod jobs;
pub mod log;
mod logging;
pub mod mail;
mod personal;
pub mod plugin;
pub mod preview;
pub mod reference;
pub mod remote;
pub mod scaffold;
pub mod search;
pub mod serve;
pub mod setup;
pub mod sync;
pub mod targets;
pub mod theme;
pub mod tool;
pub mod user;

use std::io::{BufRead, IsTerminal as _, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Args, CommandFactory as _, Parser, Subcommand};
use corlith_admin::AdminModule;
use corlith_ai::{ModelProvider, PluginAssistant};
use corlith_core::settings::{ModelSource, ModelUser};
use corlith_core::{Error, Result, Settings, brand};
use corlith_db::Db;
use corlith_kernel::{App, AppBuilder, Setup};

pub use crate::logging::LogFormat;

/// Environment variable holding a password for `user create` / `user password`.
pub const PASSWORD_ENV: &str = corlith_kernel::tools::PASSWORD_ENV;

/// Environment variable naming the settings file.
const SETTINGS_FILE_ENV: &str = "CORLITH_SETTINGS_FILE";

#[derive(Debug, Parser)]
#[command(
    name = brand::SLUG,
    version,
    about = "Corlith content management framework",
    after_help = "corlith @NAME COMMAND runs COMMAND at the site of a target, such as `corlith \
                  @staging status`; `corlith targets` lists them. In PowerShell: --target NAME."
)]
pub struct Cli {
    /// Settings file; `CORLITH_SECTION__KEY` environment variables override it.
    #[arg(long, global = true, value_name = "FILE", default_value = brand::SETTINGS_FILE, env = SETTINGS_FILE_ENV)]
    pub settings: PathBuf,
    /// Log format (logs go to standard error; `RUST_LOG` sets the level).
    #[arg(long, global = true, value_enum, default_value_t = LogFormat::Text, env = "CORLITH_LOG_FORMAT")]
    pub log_format: LogFormat,
    /// `corlith @TARGET` sends it with a command that does harm, when the file of targets does not
    /// call the target production and its name was not given: refused if this site is.
    #[arg(long, hide = true, value_name = "TARGET", require_equals = true)]
    pub unless_production: Option<String>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run the web server on `http.bind` until Ctrl-C or SIGTERM.
    Serve,
    /// Set a new site up in the browser, with a code from this command's log, and then run it;
    /// or from a file of answers.
    Setup(setup::SetupArgs),
    /// Exit successfully only if the server on `http.bind` reports itself healthy.
    Healthcheck,
    /// Apply pending database migrations and install new modules.
    Migrate,
    /// Manage user accounts.
    #[command(subcommand)]
    User(UserCommand),
    /// Create and list roles.
    #[command(subcommand)]
    Role(tool::RoleTools),
    /// Sign, verify, install and manage sandboxed plugins.
    #[command(subcommand)]
    Plugin(PluginCommand),
    /// Export and import configuration as YAML files.
    #[command(subcommand)]
    Config(tool::ConfigTools),
    /// The AI plugin-authoring assistant.
    #[command(subcommand)]
    Ai(AiCommands),
    /// Check the audit log of authority changes.
    #[command(subcommand)]
    Audit(AuditCommand),
    /// Database administration.
    #[command(subcommand)]
    Db(DbCommand),
    /// Background jobs: run workers, list, retry, cancel and prune.
    #[command(subcommand)]
    Jobs(JobsCommand),
    /// The cache.
    #[command(subcommand)]
    Cache(tool::CacheTools),
    /// Agents: make, list, show, pause, resume and delete them, their tokens and budgets.
    #[command(subcommand)]
    Agent(tool::AgentTools),
    /// What API tokens ask a person for: list, show, approve, refuse, turn on and off.
    #[command(subcommand)]
    Approval(tool::ApprovalTools),
    /// Maintenance mode: on, off, status.
    #[command(subcommand)]
    Maintenance(tool::MaintenanceTools),
    /// Content items: list, show, create, change, publish, take down, delete, revisions.
    #[command(subcommand)]
    Content(tool::ContentTools),
    /// Import another site from the file it exports: run, status, messages, rollback.
    #[command(subcommand)]
    Import(tool::ImportTools),
    /// Terms of a term set: list, create, change, delete.
    #[command(subcommand)]
    Term(tool::TermTools),
    /// Content types: make one, add a field to one.
    #[command(subcommand)]
    Type(tool::TypeTools),
    /// Listings: list them, make one.
    #[command(subcommand)]
    Listing(tool::ListingTools),
    /// Say in plain language what the site should have, read the plan a language model draws up,
    /// and carry it out.
    Assist(assist::AssistArgs),
    /// Menus: list their links, add, change and remove one.
    #[command(subcommand)]
    Menu(tool::MenuTools),
    /// Outbound mail: send a test message, manage the suppression list.
    #[command(subcommand)]
    Mail(MailCommand),
    /// Back up the whole site to one file, check one, and make a copy without personal data.
    #[command(subcommand)]
    Backup(BackupCommand),
    /// Put a backup into this site, whichever database it came from (audited). Stop the server
    /// first.
    Restore(RestoreCommand),
    /// What plugins keep about one person: export or erase it.
    #[command(subcommand)]
    Personal(PersonalCommand),
    /// The web API: make, list and revoke API tokens.
    #[command(subcommand)]
    Api(ApiCommand),
    /// Site search: rebuild the index, show its status.
    #[command(subcommand)]
    Search(SearchCommand),
    /// Designed pages: find those with problems.
    #[command(subcommand)]
    Design(DesignCommand),
    /// Themes: check a theme, list installed ones, choose the site's, change its settings.
    /// Theme packages are installed, reviewed, enabled and rolled back with `plugin …`.
    #[command(subcommand)]
    Theme(ThemeCommand),
    /// What the site keeps for itself in its key/value store: list, show, write and remove an
    /// entry, for a repair (never a secret).
    #[command(subcommand)]
    State(tool::StateTools),
    /// The application log and the audit log: list, show, follow, undo a recorded change.
    #[command(subcommand)]
    Log(LogCommand),
    /// The media library's made renditions of images.
    #[command(subcommand)]
    Media(MediaCommand),
    /// The interface's wording: how much of it each language has, export and import a file for a
    /// translator.
    #[command(subcommand)]
    Translations(tool::TranslationTools),
    /// The named places this site runs at (`corlith.targets.yml`): list them, and with --check
    /// ask each who it is. `corlith @NAME COMMAND` runs a command there.
    Targets(targets::TargetsCommand),
    /// Put a copy of one target's site in place of another's: database, files and plugins. From
    /// production without personal data. What is replaced is backed up first.
    Sync(sync::SyncCommand),
    /// A copy of this site to try changes on: make, serve and compare one, and bring chosen
    /// changes over to this site.
    #[command(subcommand)]
    Preview(preview::PreviewCommand),
    /// What `sync` runs at a target.
    #[command(subcommand, hide = true)]
    Transfer(sync::TransferCommand),
    /// Start a theme, a content type or a plugin from a template. Never writes over a file.
    #[command(subcommand)]
    Scaffold(scaffold::ScaffoldCommand),
    /// Print a script that completes `corlith` commands in a shell. Put it where your shell looks
    /// for them, such as `corlith completion bash > ~/.local/share/bash-completion/completions/corlith`.
    Completion { shell: clap_complete::Shell },
    /// Tools at the top level: `status`, `routes`, `doctor`, `deploy`.
    #[command(flatten)]
    Tool(tool::TopTools),
}

impl Command {
    /// The tool this command runs, if it is a tool command (it then exits with the statuses of
    /// [`corlith_tools::exit`]).
    pub fn tool(&self) -> Option<&tool::ToolCommand> {
        match self {
            Self::Tool(tool::TopTools(command))
            | Self::Role(tool::RoleTools(command))
            | Self::Config(tool::ConfigTools(command))
            | Self::Cache(tool::CacheTools(command))
            | Self::Agent(tool::AgentTools(command))
            | Self::Approval(tool::ApprovalTools(command))
            | Self::Maintenance(tool::MaintenanceTools(command))
            | Self::Content(tool::ContentTools(command))
            | Self::Import(tool::ImportTools(command))
            | Self::Term(tool::TermTools(command))
            | Self::Type(tool::TypeTools(command))
            | Self::Listing(tool::ListingTools(command))
            | Self::Menu(tool::MenuTools(command))
            | Self::State(tool::StateTools(command))
            | Self::Log(LogCommand::Tool(tool::LogTools(command)))
            | Self::Preview(preview::PreviewCommand::Tool(tool::PreviewTools(command)))
            | Self::Media(MediaCommand::Renditions(tool::RenditionTools(command)))
            | Self::Media(MediaCommand::Tool(tool::MediaTools(command)))
            | Self::Translations(tool::TranslationTools(command))
            | Self::User(UserCommand::Tool(tool::UserTools(command)))
            | Self::Search(SearchCommand::Tool(tool::SearchTools(command)))
            | Self::Jobs(JobsCommand::Tool(tool::JobsTools(command))) => Some(command),
            _ => None,
        }
    }
}

/// `theme …`.
#[derive(Debug, Subcommand)]
pub enum ThemeCommand {
    /// Check a theme directory or package as an install would (manifest, every file,
    /// every stylesheet), without a site.
    Check {
        /// The theme directory (`plugin.toml`, `assets/`) or a packed `.tar.gz`.
        path: PathBuf,
    },
    /// List installed themes and which one the site uses.
    List,
    /// Choose the site's theme (an installed, enabled theme that compiles), or the built-in
    /// look. Audited.
    Use {
        /// The theme's id.
        id: Option<String>,
        /// Use the built-in look instead of a theme.
        #[arg(long, conflicts_with = "id")]
        built_in: bool,
    },
    /// Show a theme's settings, or replace them with a JSON file's (colours `#rrggbb`, held to
    /// WCAG AA contrast; fonts; options; a logo from the media library). Audited.
    Settings {
        /// The theme's id.
        id: String,
        /// JSON settings: `{ "tokens": {...}, "options": {...}, "logo": "<file id>" }`.
        #[arg(long, value_name = "FILE")]
        file: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum ApiCommand {
    /// API tokens (each acts as its owner, narrowed to its scope, until it expires or is
    /// revoked).
    #[command(subcommand)]
    Token(TokenCommand),
}

#[derive(Debug, Subcommand)]
pub enum TokenCommand {
    /// Make a token for USER and print it (once).
    Create {
        /// The account the token acts as.
        #[arg(long)]
        user: String,
        /// What the token is for.
        #[arg(long)]
        name: String,
        /// A permission the token may use (repeat); none: everything the account may do.
        #[arg(long = "scope", value_name = "PERMISSION")]
        scopes: Vec<String>,
        /// Lifetime in days (default 90, at most 365).
        #[arg(long)]
        expires_in_days: Option<i64>,
    },
    /// List tokens (never their secrets), newest first.
    List {
        /// Only this account's.
        #[arg(long)]
        user: Option<String>,
    },
    /// Revoke a token, by id or by its `crlt_…` prefix.
    Revoke { token: String },
}

#[derive(Debug, Subcommand)]
pub enum JobsCommand {
    /// Run workers and the scheduler for the configured queues (`[jobs.queues]`) until
    /// Ctrl-C or SIGTERM, for running them apart from the web server (set
    /// `jobs.workers = false` there). Running jobs finish within the grace period, the rest
    /// are handed back.
    Work,
    /// `jobs list`, `jobs show`, `jobs run-due` (tools).
    #[command(flatten)]
    Tool(tool::JobsTools),
    /// Run a dead or cancelled job again, from its first attempt.
    Retry { id: String },
    /// Cancel a pending job at once, or ask the worker of a running one to stop it.
    Cancel { id: String },
    /// Pause a queue on every server: what may wait in it waits until `jobs resume`. Jobs that
    /// run go on, and what must not wait runs all the same. The queues of the site's mail and of
    /// notifications cannot be paused.
    Pause {
        /// The queue's name, such as `packages` (what plugins do), `backups` or `default`.
        queue: String,
    },
    /// Let the jobs of a paused queue run again.
    Resume {
        /// The queue's name.
        queue: String,
    },
    /// Delete finished jobs: past their retention (`[jobs.retention]`), or with `--state`,
    /// those in that final state that finished at least `--older-than-hours` ago.
    Prune {
        /// A final state: succeeded, dead or cancelled.
        #[arg(long)]
        state: Option<String>,
        /// With `--state`: only jobs that finished at least this long ago.
        #[arg(long, default_value_t = 0, requires = "state")]
        older_than_hours: u64,
        /// With `--state`: only this queue.
        #[arg(long, requires = "state")]
        queue: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum LogCommand {
    /// `log list`, `log show`, `log undo` (tools).
    #[command(flatten)]
    Tool(tool::LogTools),
    /// Print the last records of a log and then each new one as it comes, until Ctrl-C.
    Follow(log::Follow),
}

#[derive(Debug, Subcommand)]
pub enum MediaCommand {
    /// The smaller versions of images that pages show: remove those that were made, or have
    /// the missing ones made.
    #[command(subcommand)]
    Renditions(tool::RenditionTools),
    #[command(flatten)]
    Tool(tool::MediaTools),
}

#[derive(Debug, Subcommand)]
pub enum MailCommand {
    /// Send a test message to ADDRESS straight through the configured transport and report
    /// whether it accepted it (the log transport only logs).
    Test { address: String },
    /// Stop all mail to ADDRESS (it is skipped, not sent, until `unsuppress`).
    Suppress { address: String },
    /// Allow mail to ADDRESS again.
    Unsuppress { address: String },
    /// List suppressed addresses, newest first.
    Suppressions {
        /// At most this many (default 100, at most 500).
        #[arg(long, default_value_t = 100)]
        limit: u32,
    },
}

/// The key of a backup.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct BackupKey {
    /// Read the key (at least 64 hexadecimal digits) from FILE instead of `backup.key`.
    #[arg(long, value_name = "FILE")]
    key_file: Option<PathBuf>,
    /// Also read a backup that is not encrypted although there is a key. Nothing proves who
    /// made it.
    #[arg(long)]
    unencrypted: bool,
}

#[derive(Debug, Subcommand)]
pub enum BackupCommand {
    /// Write the database, the uploaded files and the installed plugins to one new file, while
    /// the site runs (audited). Encrypted when there is a key (`backup.key` or --key-file).
    Create {
        /// The file to write. It must not exist.
        file: PathBuf,
        /// Encrypt with the key (at least 64 hexadecimal digits) in FILE instead of `backup.key`.
        #[arg(long, value_name = "FILE")]
        key_file: Option<PathBuf>,
    },
    /// Start the scheduled backup now, as `[backup.schedule]` says (audited). A worker makes it
    /// (`corlith serve`, or `corlith jobs work`); `corlith status` says how it went.
    Now,
    /// The records of the scheduled backups, newest first: when, what became of each, how large,
    /// whether encrypted, asked for or scheduled, where, and why one is not kept.
    List {
        /// As JSON.
        #[arg(long)]
        json: bool,
    },
    /// Read a whole backup and check that nothing in it is damaged or missing. Needs no database.
    Verify {
        file: PathBuf,
        #[command(flatten)]
        key: BackupKey,
    },
    /// Say what a backup holds, from its manifest; the rest is not read. Needs no database.
    Show {
        file: PathBuf,
        #[command(flatten)]
        key: BackupKey,
        /// Print the whole manifest as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Make a copy of a backup for development, with personal data removed or replaced
    /// (audited when this machine has the site).
    Sanitise {
        /// The backup to copy. It is not changed.
        file: PathBuf,
        /// The file to write. It must not exist.
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
        #[command(flatten)]
        key: BackupKey,
        /// Encrypt the copy with the key in FILE. Without it the copy is not encrypted.
        #[arg(long, value_name = "FILE")]
        out_key_file: Option<PathBuf>,
    },
}

/// `corlith restore`.
#[derive(Debug, clap::Args)]
pub struct RestoreCommand {
    /// The backup, made with `corlith backup`.
    file: PathBuf,
    #[command(flatten)]
    key: BackupKey,
    /// Also into a site that is not empty: everything it has is replaced, for good.
    #[arg(long)]
    replace: bool,
    /// Keep the API tokens of the backup. Without it all of them are revoked.
    #[arg(long)]
    keep_api_tokens: bool,
    /// Let the jobs that waited when the backup was made run, mail among them. Without it they
    /// are cancelled (`jobs retry` runs one after all).
    #[arg(long)]
    keep_jobs: bool,
    /// With --replace: also a copy without personal data (`backup sanitise`) in place of a site
    /// in use.
    #[arg(long)]
    sanitised: bool,
    /// Also a backup that says it becomes more than a hundred times as large as its file.
    #[arg(long)]
    any_size: bool,
    /// Put every file into this storage (`local` or `s3`), whichever it was in.
    #[arg(long, value_name = "STORAGE")]
    files_to: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum PersonalCommand {
    /// Print as JSON the records and queued messages plugins keep about ADDRESS, also of
    /// disabled plugins (audited, without the address).
    Export { address: String },
    /// Delete what `export` prints. It cannot be undone; without `--yes` it only says how much
    /// there is.
    Erase {
        address: String,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum SearchCommand {
    /// Index every searched item again, in this process, and forget what is no longer
    /// searched (audited). Searching keeps working meanwhile.
    Rebuild,
    /// `search status` (a tool).
    #[command(flatten)]
    Tool(tool::SearchTools),
}

#[derive(Debug, Subcommand)]
pub enum DesignCommand {
    /// Look at every designed page as it is stored: which kinds of parts are used and how
    /// often, and the pages with something missing or unreadable. Fails if there are any.
    /// Changes nothing.
    Check,
}

#[derive(Debug, Subcommand)]
pub enum AuditCommand {
    /// Recompute the audit log's hash chain: fails if a record was changed, removed from
    /// the middle or added outside the chain, and prints the head to note elsewhere.
    Verify {
        /// Also recompute every content item's chain of revisions: fails if a revision was
        /// changed, removed, reordered or slipped in, or an item's current revision is gone.
        #[arg(long)]
        content: bool,
    },
    /// Carry a waiting content record that names an action this version does not know — left by
    /// a rollback, or written into the database by hand — into the audit log as an invalid
    /// record made by you, with what it said, and remove it: the content check then no longer
    /// fails on it. `db check-paths` lists such records with their ids. It shows what the record
    /// says and, without `--yes`, does nothing more. A record younger than ten minutes is refused:
    /// a newer release may still carry it.
    CarryUnknown {
        /// The waiting record's id.
        row: uuid::Uuid,
        /// Carry a record too long to be carried whole, cut to its first bytes; the rest is lost.
        #[arg(long)]
        cut: bool,
        /// Confirm: the record is carried as invalid, and a newer release will not carry it.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum DbCommand {
    /// Create the low-privilege runtime role (Postgres, MySQL/MariaDB; run as the schema
    /// owner): no DDL, and no changing or deleting audit records or ledger entries.
    Harden {
        /// The role's name (lowercase letters, digits and underscores).
        #[arg(long)]
        role: String,
        #[command(flatten)]
        password: PasswordArgs,
    },
    /// List every path that names more than one item across the site-wide and a language's
    /// alias slot (or an alias and a manual redirect), stored before such writes were refused.
    /// Fails while there is one; nothing is changed.
    CheckPaths,
    /// Record which stored files content, configuration, key/value entries, working copies and
    /// redirects name (what was stored before each place was recorded with its writes). Files
    /// are collected as garbage only once this has run; the collection job runs it itself when
    /// it is needed, and reads the items again after a change of a text format, which this does at
    /// once. Adds records only: safe to run at any time.
    RecordFileUses {
        /// Recovery after a rollback (thirty-third review Z13): when newer code recorded the
        /// site, mark it recorded for this code instead, so that this code collects again. Only
        /// once every instance runs this code: files only newer code knows to be named would
        /// be collected. Needs `--yes`.
        #[arg(long)]
        as_this_version: bool,
        /// Confirm `--as-this-version`.
        #[arg(long)]
        yes: bool,
    },
    /// Report whether the record of which stored files are named is this code's and was made with
    /// the text formats as they are now, so that garbage collection runs here, and what an
    /// upgrade must do first: stop every instance on older code before starting this one; list
    /// stored places whose uses could not be read (nothing is collected meanwhile) and stored
    /// objects of deleted files that storage has not confirmed removed for over an hour. Fails
    /// while there is one. Changes nothing.
    CheckFileUses,
    /// Replace a site key that is stored but can no longer be read (a damaged restore or a
    /// manual change): the site refuses to replace it by itself, because what it protects
    /// stops working. `two-step` removes every authenticator, recovery code and enrolment
    /// code (members of roles that require two-step sign-in set one up again, with an
    /// enrolment code); `api-token` revokes every API token; `listing-continuation` only
    /// voids the links to later listing pages visitors hold. Audited.
    SiteKeyReset {
        /// Which key.
        #[arg(long, value_enum)]
        key: SiteKeyArg,
        /// Confirm: what the old key protected is removed.
        #[arg(long)]
        yes: bool,
    },
}

/// The site keys `db site-key-reset` replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum SiteKeyArg {
    TwoStep,
    ApiToken,
    ListingContinuation,
    PluginSecrets,
}

/// `ai …`: the assistant's commands ([`AiCommand`]) and building a draft.
#[derive(Debug, Subcommand)]
pub enum AiCommands {
    #[command(flatten)]
    Assistant(AiCommand),
    /// Build a draft directory inside the build sandbox container and write the validated
    /// component (nothing is compiled on this machine).
    Build {
        /// The draft directory (as `ai draft` wrote it).
        #[arg(value_name = "DIR")]
        dir: PathBuf,
        /// Where to write the component (default: `<DIR>.wasm`); must not exist.
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
        /// The developer-workspace image drafts are built in (`docker/dev.Dockerfile`).
        #[arg(long, value_name = "IMAGE", default_value = corlith_kernel::assistant::DEFAULT_IMAGE)]
        image: String,
        /// Build only in the image with exactly this id (`sha256:` and 64 hex digits, as
        /// `docker image inspect --format {{.Id}}` prints it): a tag moved to another image,
        /// or an image rebuilt since, is refused.
        #[arg(long, value_name = "SHA256", value_parser = parse_image_digest)]
        image_digest: Option<String>,
    },
}

/// An image id as `docker image inspect` prints it: `sha256:` and 64 hex digits (kept in
/// lower case, as Docker prints it).
fn parse_image_digest(value: &str) -> std::result::Result<String, String> {
    let value = value.trim();
    let hex = value.strip_prefix("sha256:").unwrap_or_default();
    if hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(value.to_ascii_lowercase())
    } else {
        Err("expected `sha256:` followed by 64 hex digits".to_owned())
    }
}

/// Where a password comes from. Never a plain argument (it would end up in shell history
/// and process listings).
#[derive(Debug, Clone, Default, Args)]
pub struct PasswordArgs {
    /// Read the password from the first line of standard input (otherwise
    /// `CORLITH_PASSWORD` is used).
    #[arg(long)]
    pub password_stdin: bool,
}

#[derive(Debug, Subcommand)]
pub enum UserCommand {
    /// `user create`, `user block`, `user unblock` (tools).
    #[command(flatten)]
    Tool(tool::UserTools),
    /// Set a user's password.
    Password {
        username: String,
        #[command(flatten)]
        password: PasswordArgs,
    },
    /// Remove a user's authenticator and recovery codes (lock-out recovery): they sign in
    /// with their password alone, or set up a new authenticator if a role requires one.
    /// Audited; ends the account's sessions.
    TwoStepReset { username: String },
    /// Issue an account the enrolment code it enters at its next sign-in, before it sets up
    /// the authenticator a role requires (for an account without a confirmed address, or a
    /// site that sends no mail). Printed once, valid for a day, used once. Audited.
    TwoStepEnrolmentCode { username: String },
}

/// `corlith plugin ledger-key …`.
#[derive(Debug, Subcommand)]
pub enum LedgerKeyCommand {
    /// Print a new random ledger key (64 hex digits) to put in the settings file as
    /// `plugins.ledger_key` (or `CORLITH_PLUGINS__LEDGER_KEY`). It is shown once and kept nowhere.
    Generate {
        /// Write it to `.ledger-key` in the plugin directory instead, when the one the site kept
        /// there is lost and you have no copy. Never over a file that is there. The next start
        /// takes it, or says what to decide first (`plugin ledger-adopt`).
        #[arg(long)]
        file: bool,
    },
}

/// `corlith plugin catalogue …`: for whoever runs a catalogue. No site is needed.
#[derive(Debug, Subcommand)]
pub enum CatalogueCommand {
    /// Make the folder a web server serves from the plugins' pages and packages, and sign the
    /// list. A folder made before is brought up to date: it says what changed, its number goes
    /// up, and a version once published stays as it was.
    Build {
        /// The folder with `catalogue.yml` (its `name`) and `<id>/page/<id>.md` for each plugin,
        /// with its pictures and, for news, security and withdrawn versions, `versions.yml`.
        pages: PathBuf,
        /// The folder with the signed packages (`*.tar.gz`), every version that stays on offer.
        #[arg(long, value_name = "DIR")]
        packages: PathBuf,
        /// The folder to write: `index.json`, `files/` and `pictures/`. Your own copy, not the
        /// server's.
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
        /// Secret key file that signs the list (from `plugin keygen`; not the one that signs
        /// packages, and not the reserve). Repeatable.
        #[arg(long = "key", value_name = "FILE", required = true)]
        keys: Vec<PathBuf>,
        /// Public key that may have signed the list that is there, when it was another.
        #[arg(long, value_name = "PUBLIC_KEY")]
        trust: Vec<String>,
    },
    /// Sign the same list again with today's date and a higher number, after checking that it is
    /// the one you signed. Sites warn of a list that nobody renewed for 60 days.
    Renew {
        /// The folder `build` wrote: your own copy, not the server's.
        folder: PathBuf,
        /// Secret key file that signs the list (repeatable).
        #[arg(long = "key", value_name = "FILE", required = true)]
        keys: Vec<PathBuf>,
        /// Public key that may have signed the list that is there, when it was another.
        #[arg(long, value_name = "PUBLIC_KEY")]
        trust: Vec<String>,
    },
    /// Read the folder as a new site would: signatures, every file; and say how many days are
    /// left before sites call the list old.
    Check {
        /// The folder `build` wrote.
        folder: PathBuf,
        /// Public key a site starts from (repeatable); none: those that come with Corlith.
        #[arg(long = "trust", value_name = "PUBLIC_KEY")]
        keys: Vec<String>,
        /// Public key of the reserve a site starts from.
        #[arg(long, value_name = "PUBLIC_KEY", requires = "keys")]
        reserve: Vec<String>,
    },
    /// With the reserve: say which keys sign the list from now on, and sign it with them. Every
    /// key not named here ends at once, on every site that sees this list: for a change of keys,
    /// and after a theft.
    Appoint {
        /// The folder `build` wrote: your own copy, not the server's.
        folder: PathBuf,
        /// Secret key file of the reserve. Put it away again afterwards.
        #[arg(long, value_name = "FILE")]
        reserve: PathBuf,
        /// Secret key file that signs from now on, and signs this list (repeatable).
        #[arg(long = "key", value_name = "FILE", required = true)]
        keys: Vec<PathBuf>,
        /// Public key that also signs from now on.
        #[arg(long, value_name = "PUBLIC_KEY")]
        also: Vec<String>,
        /// Public key that signed the list that is there.
        #[arg(long, value_name = "PUBLIC_KEY")]
        trust: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum PluginCommand {
    /// Make and keep a catalogue: the signed list of plugins that sites browse.
    #[command(subcommand)]
    Catalogue(CatalogueCommand),
    /// Search the plugins this site can browse (Plugins > Browse in the admin).
    Search {
        /// Words the plugin's name or description holds; none: all plugins.
        words: Vec<String>,
        /// Fetch the list anew first. The first time this is needed: your server then asks the
        /// address in `plugins.catalogue.address` (corlith.org), which sees your server's address.
        #[arg(long)]
        look: bool,
    },
    /// List the installed plugins that have a newer version, and those whose version was
    /// withdrawn.
    Outdated {
        /// Fetch the list anew first (see `plugin search --look`).
        #[arg(long)]
        look: bool,
    },
    /// Fetch the newest version of an installed plugin. It replaces the running one, waits or is
    /// staged for review as this site's settings say, as an uploaded file would.
    Update { id: String },
    /// The publisher ledger key (`plugins.ledger_key`).
    #[command(subcommand)]
    LedgerKey(LedgerKeyCommand),
    /// Adopt the configured `plugins.ledger_key` for a publisher ledger that has entries beyond
    /// the head last exported (so the key was not adopted at start and plugins are held). With no
    /// option it lists those entries; to adopt, decide on every one of them with `--accept` or
    /// `--reject` (its hash, as listed). Accepted entries are vouched for like the rest; rejected
    /// ones stay in the ledger but are never trusted. Audited with both lists.
    LedgerAdopt {
        /// Accept this surplus ledger entry (its hash, repeatable).
        #[arg(long = "accept", value_name = "ENTRY_HASH")]
        accept: Vec<String>,
        /// Reject this surplus ledger entry (its hash, repeatable).
        #[arg(long = "reject", value_name = "ENTRY_HASH")]
        reject: Vec<String>,
    },
    /// Generate an ed25519 signing key pair into a directory.
    Keygen {
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
        /// Succeed without changes when the directory already holds a key pair.
        #[arg(long)]
        keep_existing: bool,
    },
    /// Pack a plugin directory (`plugin.toml`, `plugin.wasm`, optional `assets/`).
    Pack {
        /// The plugin directory.
        src: PathBuf,
        /// The package to write (`.tar.gz`).
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
        /// Secret key file (from `plugin keygen`); the package is signed when given.
        #[arg(long, value_name = "FILE")]
        key: Option<PathBuf>,
        /// Use this compiled component instead of `<src>/plugin.wasm`.
        #[arg(long, value_name = "FILE")]
        component: Option<PathBuf>,
        /// Include this CycloneDX JSON software bill of materials (instead of
        /// `<src>/sbom.cdx.json`); it is validated against the manifest.
        #[arg(long, value_name = "FILE")]
        sbom: Option<PathBuf>,
        /// Hand the plugin over from the previous signing key to `--key`: the secret key
        /// file of the key the installed versions are signed with. Sites then let this
        /// package upgrade those versions without a new review.
        #[arg(long, value_name = "PREVIOUS_KEY_FILE", requires = "key")]
        rotation: Option<PathBuf>,
        /// When the release was published (RFC 3339, for example `2026-12-13T09:00:00Z`;
        /// default: now). The signature covers it (signature version 3), and sites with a
        /// minimum release age (`plugins.release_age`) measure the age of the release from it.
        /// Only a signed package carries one.
        #[arg(long, value_name = "RFC3339", requires = "key")]
        published_at: Option<String>,
    },
    /// Check a package and whether this site's trust policy accepts it.
    Verify {
        file: PathBuf,
        /// Additionally trust this hex public key, or `@file` holding one (repeatable).
        #[arg(long = "trust", value_name = "PUBLIC_KEY")]
        trusted_keys: Vec<String>,
    },
    /// Install a plugin (it starts disabled): by its id from the plugins this site can browse, or
    /// from a package file.
    Install {
        /// A plugin's id (`forms`), or a file (`forms-1.0.0.tar.gz`, `./forms`).
        what: String,
    },
    /// Grant capabilities and enable an installed plugin.
    Enable {
        id: String,
        /// Capability to grant (repeatable); every requested capability is required.
        #[arg(
            long = "grant",
            value_name = "CAPABILITY",
            required_unless_present = "grant_all_requested",
            conflicts_with = "grant_all_requested"
        )]
        grants: Vec<String>,
        /// Grant exactly what the plugin's manifest requests.
        #[arg(long)]
        grant_all_requested: bool,
        /// The consent digest `plugin review` showed (the whole package and its signer):
        /// consent is bound to it, so a package changed since it was reviewed is refused.
        #[arg(long, value_name = "SHA256")]
        reviewed: String,
        /// A restriction `plugin review` lists as removed by enabling it (repeat for each):
        /// the list must be exactly the one shown.
        #[arg(long = "accept-removed", value_name = "HOOK")]
        accept_removed: Vec<String>,
    },
    /// Show what a plugin asks for (capabilities, hooks, routes, permissions, settings,
    /// publisher, SBOM) and the digest to enable it with.
    Review {
        id: String,
        /// Review the update staged beside the running version instead.
        #[arg(long)]
        candidate: bool,
    },
    /// Approve the update staged for review beside the running version: it replaces the
    /// running version with the capabilities granted here.
    Approve {
        id: String,
        /// The staged version (as `plugin review --candidate` shows it).
        version: String,
        /// Capability to grant (repeatable); every requested capability is required.
        #[arg(
            long = "grant",
            value_name = "CAPABILITY",
            required_unless_present = "grant_all_requested",
            conflicts_with = "grant_all_requested"
        )]
        grants: Vec<String>,
        /// Grant exactly what the staged version requests.
        #[arg(long)]
        grant_all_requested: bool,
        /// The consent digest `plugin review --candidate` showed.
        #[arg(long, value_name = "SHA256")]
        reviewed: String,
        /// A restriction `plugin review --candidate` lists as removed by approving it
        /// (repeat for each): the list must be exactly the one shown.
        #[arg(long = "accept-removed", value_name = "HOOK")]
        accept_removed: Vec<String>,
    },
    /// Discard the update staged for review; the running version is unchanged.
    Reject { id: String },
    /// Disable a plugin (its grants are kept). A security-critical plugin needs the
    /// confirmation `plugin list` prints: every restriction it removes (`--confirm-restriction`),
    /// bound to the version and consent digest shown (`--confirm-version`, `--confirm-digest`);
    /// a confirmation for another version than the one installed now is refused.
    Disable {
        id: String,
        /// One restriction this removes (repeat for each).
        #[arg(long = "confirm-restriction")]
        confirm: Vec<String>,
        /// The version the confirmation was shown for.
        #[arg(long = "confirm-version", value_name = "VERSION")]
        confirm_version: Option<String>,
        /// The consent digest shown with it.
        #[arg(long = "confirm-digest", value_name = "SHA256")]
        confirm_digest: Option<String>,
    },
    /// Uninstall a plugin and delete its files (security-critical: as for `disable`).
    Uninstall {
        id: String,
        /// One restriction this removes (repeat for each).
        #[arg(long = "confirm-restriction")]
        confirm: Vec<String>,
        /// The version the confirmation was shown for.
        #[arg(long = "confirm-version", value_name = "VERSION")]
        confirm_version: Option<String>,
        /// The consent digest shown with it.
        #[arg(long = "confirm-digest", value_name = "SHA256")]
        confirm_digest: Option<String>,
    },
    /// Run an earlier installed version of a plugin held after its publisher's key was
    /// revoked, despite that revocation: an itemised, audited decision. `plugin list`
    /// names the recoverable versions with their contents digests and what each removes.
    Recover {
        id: String,
        /// The installed version to run.
        #[arg(long, value_name = "VERSION")]
        version: String,
        /// Its contents digest, as `plugin list` shows it.
        #[arg(long, value_name = "SHA256")]
        contents: String,
        /// A restriction running it removes (repeat for each): exactly the ones listed.
        #[arg(long = "accept-removed", value_name = "HOOK")]
        accept_removed: Vec<String>,
        /// Why (recorded in the audit log).
        #[arg(long)]
        reason: String,
    },
    /// List the publisher keys: trusted by the settings, revoked (with the reason).
    Keys,
    /// Revoke a publisher key for good: every plugin it signed stops (security-critical
    /// ones keep denying until disabled or uninstalled) and nothing it signed installs or
    /// runs again. Audited.
    RevokeKey {
        /// The public key, 64 hex digits.
        key: String,
        /// Why (recorded with the revocation).
        #[arg(long)]
        reason: String,
    },
    /// List installed plugins: versions, trust, interface, dependencies and dependents.
    List,
    /// List the installed versions of a plugin.
    Versions { id: String },
    /// Make an installed version the active one (one that needs review must be enabled
    /// again with its grants).
    Activate { id: String, version: String },
    /// Return to the version that was active before the current one.
    Rollback { id: String },
}

#[derive(Debug, Subcommand)]
pub enum AiCommand {
    /// Draft a plugin from instructions and write its source files.
    Draft {
        /// What the plugin should do, or `@path` to read the instructions from a file.
        #[arg(long)]
        instructions: String,
        /// Directory to write the draft into (must not exist or be empty).
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
        /// Suggested plugin id.
        #[arg(long)]
        plugin_id: Option<String>,
    },
    /// Run the qualification suite against the configured model: exits non-zero unless
    /// the model qualifies for plugin authoring.
    Qualify {
        /// The plugin SDK crate the compile check builds drafts against.
        #[arg(
            long,
            value_name = "DIR",
            env = "CORLITH_PLUGIN_SDK",
            default_value = "sdk/corlith-plugin-sdk"
        )]
        sdk: PathBuf,
        /// The developer-workspace image drafts are compiled in (`docker/dev.Dockerfile`;
        /// drafts are never compiled on this machine itself).
        #[arg(long, value_name = "IMAGE", default_value = corlith_kernel::assistant::DEFAULT_IMAGE)]
        image: String,
        /// Compile only in the image with exactly this id (see `ai build --image-digest`).
        #[arg(long, value_name = "SHA256", value_parser = parse_image_digest)]
        image_digest: Option<String>,
        /// Skip the sandboxed compile check (manifest and behaviour checks still run).
        #[arg(long)]
        no_compile: bool,
        /// Check this provider of `[ai.providers]`, before anything uses it, instead of the one
        /// the plugin assistant asks.
        #[arg(long, value_name = "NAME")]
        provider: Option<String>,
    },
}

/// What commands run against: settings plus, for tests, an existing database and model
/// provider.
#[derive(Default)]
pub struct Environment {
    pub settings: Settings,
    /// Use this database instead of connecting with `database.url`.
    pub db: Option<Db>,
    /// Use this model provider instead of the one configured by `ai` settings.
    pub provider: Option<Arc<dyn ModelProvider>>,
    /// The model is lent, for the site-owner assistant alone: nothing else may ask it.
    pub site_assistant_only: bool,
    /// The value of [`PASSWORD_ENV`].
    pub password_env: Option<String>,
    /// Whether a person at a terminal can be asked something.
    pub terminal: bool,
    /// The time zone of this machine, to suggest for the site.
    pub time_zone: Option<String>,
    /// Deliver mail through this transport instead of the one `[mail]` describes (tests).
    pub mail_transport: Option<Arc<dyn corlith_mail::Transport>>,
    /// Keep the ledger key in the plugin directory when the settings have none
    /// ([`AppBuilder::keep_ledger_key`]): on for a loaded environment.
    pub keep_ledger_key: bool,
    /// The file the settings were read from; empty: the usual one ([`Self::settings_file`]).
    pub settings_from: PathBuf,
}

impl std::fmt::Debug for Environment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the password, and settings only through their own (secret-free) summary.
        f.debug_struct("Environment")
            .field("db", &self.db.is_some())
            .field("provider", &self.provider.is_some())
            .field("mail_transport", &self.mail_transport.is_some())
            .finish_non_exhaustive()
    }
}

impl Environment {
    /// Settings from `file` and the environment, plus [`PASSWORD_ENV`].
    pub fn load(file: &Path) -> Result<Self> {
        Ok(Self::of(Settings::load_from(file)?, file))
    }

    /// [`Self::load`] for a site still to be set up: its settings are not checked.
    fn unfinished(file: &Path) -> Result<Self> {
        let settings = corlith_core::settings::Given::read(file).draft()?;
        Ok(Self::of(settings, file))
    }

    fn of(settings: Settings, file: &Path) -> Self {
        Self {
            settings,
            password_env: std::env::var(PASSWORD_ENV).ok(),
            keep_ledger_key: true,
            settings_from: file.to_owned(),
            terminal: std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
            time_zone: std::env::var("TZ")
                .ok()
                .filter(|zone| !zone.is_empty())
                .or_else(|| iana_time_zone::get_timezone().ok()),
            ..Self::default()
        }
    }

    /// The settings file, there or not. The targets stand beside it.
    pub fn settings_file(&self) -> &Path {
        if self.settings_from.as_os_str().is_empty() {
            Path::new(brand::SETTINGS_FILE)
        } else {
            &self.settings_from
        }
    }

    /// The application builder, configured exactly as the server's.
    pub fn builder(&self) -> AppBuilder {
        let mut builder = App::builder(self.settings.clone())
            .module(AdminModule)
            .module(corlith_backup::schedule::ScheduledBackups::new(
                &self.settings,
            ));
        if self.keep_ledger_key {
            builder = builder.keep_ledger_key();
        }
        if let Some(db) = &self.db {
            builder = builder.db(db.clone());
        }
        if let Some(provider) = &self.provider {
            builder = builder.model_provider(Arc::clone(provider));
        }
        if self.site_assistant_only {
            builder = builder.model_for_the_site_assistant_only();
        }
        if let Some(transport) = &self.mail_transport {
            builder = builder.mail_transport(Arc::clone(transport));
        }
        builder
    }

    /// Migrate and install, without the HTTP stack.
    pub async fn setup(&self) -> Result<Setup> {
        self.builder().setup().await
    }

    /// The plugin assistant, without touching the database.
    pub fn assistant(&self) -> Result<Option<PluginAssistant>> {
        if self.site_assistant_only {
            return Ok(None);
        }
        Ok(self.model_gateway(None)?.map(|models| {
            corlith_kernel::assistant::plugin_assistant(
                models,
                corlith_kernel::default_assistant_config(),
            )
        }))
    }

    /// The value of environment variable `name` (a tool's secret): [`PASSWORD_ENV`] as this
    /// environment was given it.
    pub fn secret(&self, name: &str) -> Option<String> {
        if name == PASSWORD_ENV {
            self.password_env.clone()
        } else {
            std::env::var(name).ok()
        }
    }

    /// The provider `ai …` commands ask: the one called `name`, else the plugin assistant's.
    fn model_source(&self, name: Option<&str>) -> Result<ModelSource> {
        match name {
            Some(name) => self.settings.ai.named_source(name),
            None => self.settings.ai.source_for(ModelUser::PluginAssistant),
        }
    }

    /// The way to that provider under its own data policy (to the injected one, if there is one);
    /// the operator has no token budget.
    pub fn model_gateway(&self, name: Option<&str>) -> Result<Option<corlith_ai::ModelGateway>> {
        if self.site_assistant_only {
            return Ok(None);
        }
        corlith_ai::ModelGateway::to(
            &self.model_source(name)?,
            self.provider.clone(),
            Arc::new(corlith_ai::Unmetered),
        )
    }
}

/// The settings file to use when `asked` is asked for and the environment names `named`: the usual
/// one in the working directory where the environment's is not there. The image names one in its
/// volume; a site that has run in it with `/app/corlith.toml` keeps its settings.
fn settings_file(asked: PathBuf, named: Option<&std::ffi::OsStr>) -> PathBuf {
    let usual = Path::new(brand::SETTINGS_FILE);
    let missing = named == Some(asked.as_os_str()) && matches!(asked.try_exists(), Ok(false));
    if missing && usual.is_file() {
        tracing::info!(
            "{SETTINGS_FILE_ENV} names a file that is not there: {} in the working directory is \
             used",
            usual.display()
        );
        return usual.to_owned();
    }
    asked
}

/// Standard output and input of a command.
pub struct Io<'a> {
    pub out: &'a mut dyn Write,
    pub input: &'a mut dyn BufRead,
}

impl std::fmt::Debug for Io<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Io").finish_non_exhaustive()
    }
}

impl Io<'_> {
    /// Print one line of output.
    pub fn line(&mut self, text: impl std::fmt::Display) -> Result<()> {
        writeln!(self.out, "{text}").map_err(|error| Error::internal(format!("output: {error}")))
    }
}

/// Run a parsed command (`serve` stops on Ctrl-C or SIGTERM), as the operator whose key the
/// caller holds (the binary's entry claims it: [`main`]).
pub async fn run(
    command: Command,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &corlith_kernel::tools::OperatorKey,
) -> Result<()> {
    // Hooks that a command fires are the system's; the requests `serve` answers, and what comes
    // of them, say whose they are themselves.
    corlith_core::hooks::acting_as("system", boxed(|| dispatch(command, env, io, operator))).await
}

async fn dispatch(
    command: Command,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &corlith_kernel::tools::OperatorKey,
) -> Result<()> {
    match command {
        Command::Serve => boxed(|| serve::run(env, serve::shutdown_signal())).await,
        Command::Setup(args) => boxed(|| setup::run(args, env, io, operator)).await,
        Command::Healthcheck => boxed(|| serve::healthcheck(env, io)).await,
        Command::Migrate => boxed(|| migrate(env, io)).await,
        Command::Tool(tool::TopTools(command))
        | Command::Role(tool::RoleTools(command))
        | Command::Config(tool::ConfigTools(command))
        | Command::Cache(tool::CacheTools(command))
        | Command::Agent(tool::AgentTools(command))
        | Command::Approval(tool::ApprovalTools(command))
        | Command::Maintenance(tool::MaintenanceTools(command))
        | Command::Content(tool::ContentTools(command))
        | Command::Import(tool::ImportTools(command))
        | Command::Term(tool::TermTools(command))
        | Command::Type(tool::TypeTools(command))
        | Command::Listing(tool::ListingTools(command))
        | Command::Menu(tool::MenuTools(command))
        | Command::State(tool::StateTools(command))
        | Command::Log(LogCommand::Tool(tool::LogTools(command)))
        | Command::Preview(preview::PreviewCommand::Tool(tool::PreviewTools(command)))
        | Command::Media(MediaCommand::Renditions(tool::RenditionTools(command)))
        | Command::Media(MediaCommand::Tool(tool::MediaTools(command)))
        | Command::Translations(tool::TranslationTools(command))
        | Command::Search(SearchCommand::Tool(tool::SearchTools(command)))
        | Command::Jobs(JobsCommand::Tool(tool::JobsTools(command))) => {
            boxed(|| tool::run(&command, env, io, operator)).await
        }
        Command::User(UserCommand::Tool(tool::UserTools(command))) => {
            boxed(|| user::tool(&command, env, io, operator)).await
        }
        Command::Assist(args) => boxed(|| assist::run(args, env, io, operator)).await,
        Command::Log(command) => boxed(|| log::run(command, env, io, operator)).await,
        Command::Completion { shell } => completion(shell, io),
        Command::Targets(command) => targets::run(&command, env, io),
        Command::Sync(command) => sync::sync(&command, env, io),
        Command::Transfer(command) => boxed(|| sync::transfer(command, env, io, operator)).await,
        Command::Preview(command) => boxed(|| preview::run(command, env, io, operator)).await,
        Command::Scaffold(command) => scaffold::run(&command, io),
        Command::User(command) => boxed(|| user::run(command, env, io, operator)).await,
        Command::Plugin(command) => boxed(|| plugin::run(command, env, io, operator)).await,
        Command::Audit(command) => boxed(|| audit::run(command, env, io, operator)).await,
        Command::Db(command) => boxed(|| db::run(command, env, io, operator)).await,
        Command::Jobs(command) => boxed(|| jobs::run(command, env, io, operator)).await,
        Command::Mail(command) => boxed(|| mail::run(command, env, io, operator)).await,
        Command::Backup(command) => boxed(|| backup::run(command, env, io, operator)).await,
        Command::Restore(command) => boxed(|| backup::restore(command, env, io, operator)).await,
        Command::Personal(command) => boxed(|| personal::run(command, env, io, operator)).await,
        Command::Api(command) => boxed(|| api::run(command, env, io, operator)).await,
        Command::Theme(command) => boxed(|| theme::run(command, env, io, operator)).await,
        Command::Search(command) => boxed(|| search::run(command, env, io, operator)).await,
        Command::Design(DesignCommand::Check) => boxed(|| design::check(env, io)).await,
        Command::Ai(AiCommands::Assistant(command)) => boxed(|| ai::run(command, env, io)).await,
        Command::Ai(AiCommands::Build {
            dir,
            out,
            image,
            image_digest,
        }) => {
            let sandbox = corlith_kernel::assistant::Sandbox {
                image,
                digest: image_digest,
                ..corlith_kernel::assistant::Sandbox::default()
            };
            boxed(|| ai::build(&dir, out.as_deref(), sandbox, io)).await
        }
    }
}

/// The script that completes `corlith` commands in `shell`.
pub fn completion(shell: clap_complete::Shell, io: &mut Io<'_>) -> Result<()> {
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut Cli::command(), brand::SLUG, &mut script);
    let script = String::from_utf8(script).map_err(Error::internal)?;
    io.out
        .write_all(completion::with_targets(shell, script).as_bytes())
        .map_err(|error| Error::internal(format!("writing output: {error}")))
}

/// The future `make` gives, on the heap. Each command's is large (unoptimised builds especially).
/// `Box::pin` of one has it on the caller's stack first, and a function that chooses between
/// commands has room there for every one of them: here it is this function's, and gone after.
#[inline(never)]
fn boxed<'a, F: Future + 'a>(
    make: impl FnOnce() -> F,
) -> Pin<Box<dyn Future<Output = F::Output> + 'a>> {
    Box::pin(make())
}

/// `migrate`: apply migrations and module installs, and list what changed.
pub async fn migrate(env: &Environment, io: &mut Io<'_>) -> Result<()> {
    let setup = env.setup().await?;
    let report = setup.report();
    if report.migrations.is_empty()
        && report.installed_modules.is_empty()
        && report.reference_index.is_none()
    {
        return io.line("Nothing to do: the database is up to date.");
    }
    for migration in &report.migrations {
        io.line(format!(
            "Applied migration {}/{}",
            migration.provider, migration.name
        ))?;
    }
    for module in &report.installed_modules {
        io.line(format!("Installed module {module}"))?;
    }
    if let Some(written) = report.reference_index {
        io.line(format!(
            "Built the entity reference index ({written} references)"
        ))?;
    }
    Ok(())
}

/// Stack of the thread commands run on, and in unoptimised builds of the runtime's own: clap's
/// parser and the futures of commands and pages (some 100 KiB for the front page) are deep there,
/// where each is copied on its way to the next frame. That is more than the main thread has on
/// Windows (1 MiB), and more than the runtime's threads have by default (2 MiB). Reserved, not used.
const STACK_BYTES: usize = 16 * 1024 * 1024;

/// Stack of the threads that answer requests in an optimised build, twice tokio's own: an
/// overflow ends the program (fiftieth review BB4). No more than that: room it does not need
/// would only hide a recursion that grows (sixtieth review BA7).
const SERVING_STACK_BYTES: usize = 4 * 1024 * 1024;

/// The stacks of the runtime's threads, in a build with or without optimisation.
const fn serving_stack(optimised: bool) -> usize {
    if optimised {
        SERVING_STACK_BYTES
    } else {
        STACK_BYTES
    }
}

/// The runtime commands and the server run on.
fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(serving_stack(!cfg!(debug_assertions)))
        .build()
}

/// Entry point of the binary: parse, set up logging, run, report errors.
pub fn main() -> ExitCode {
    match std::thread::Builder::new()
        .name("corlith".to_owned())
        .stack_size(STACK_BYTES)
        .spawn(run_main)
        .map(std::thread::JoinHandle::join)
    {
        Ok(Ok(code)) => code,
        Ok(Err(panic)) => std::panic::resume_unwind(panic),
        Err(error) => {
            eprintln!("Error: could not start: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_main() -> ExitCode {
    // The operator's key, claimed before anything else runs: nothing else in this process can
    // claim it (thirty-seventh review AD9).
    let Some(operator) = corlith_kernel::tools::OperatorKey::claim() else {
        eprintln!("Error: the operator's key was already claimed in this process");
        return ExitCode::FAILURE;
    };
    // For another site: nothing of this one is opened.
    if let Some(code) = remote::intercept(std::env::args_os().skip(1).collect()) {
        return code;
    }
    let cli = Cli::parse();
    let default_level = match cli.command {
        Command::Serve | Command::Setup(_) | Command::Jobs(JobsCommand::Work) => "info",
        Command::Preview(ref command) if command.serves() => "info",
        _ => "warn",
    };
    logging::init(cli.log_format, default_level);
    let told_apart = cli.command.tool().is_some()
        || matches!(cli.command, Command::Preview(_))
        || cli.unless_production.is_some();
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Error: could not start the async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    // On the heap: every command's future together is too large for the main thread's
    // stack in debug builds.
    let result = runtime.block_on(Box::pin(async {
        let mut stdout = std::io::stdout().lock();
        let mut stdin = std::io::stdin().lock();
        let mut io = Io {
            out: &mut stdout,
            input: &mut stdin,
        };
        // A shell asks for it at its start, wherever it is: no site is needed.
        if let Command::Completion { shell } = cli.command {
            return completion(shell, &mut io);
        }
        let named = std::env::var_os(SETTINGS_FILE_ENV);
        let settings = settings_file(cli.settings, named.as_deref());
        let env = match cli.command {
            // What is still missing is what it asks for.
            Command::Setup(_) => Environment::unfinished(&settings)?,
            _ => Environment::load(&settings)?,
        };
        if let Some(target) = &cli.unless_production {
            remote::not_at_production(target, env.settings.app.environment.is_production())?;
        }
        run(cli.command, &env, &mut io, &operator).await
    }));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error}");
            if told_apart {
                ExitCode::from(tool::exit_status(&error))
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    /// Without the setting this ends the test process, as it ended the server at its first page.
    #[cfg(debug_assertions)]
    #[test]
    fn the_threads_that_serve_have_room_for_an_unoptimised_page() {
        /// `depth` times 64 KiB of stack, and up to three times that where nothing is optimised.
        fn descend(depth: usize) -> usize {
            let frame = std::hint::black_box([1_u8; 64 * 1024]);
            if depth == 0 {
                return 0;
            }
            descend(depth - 1) + usize::from(std::hint::black_box(&frame)[depth])
        }
        let runtime = runtime().expect("runtime");
        let task = runtime.spawn(async { descend(48) });
        assert_eq!(runtime.block_on(task).expect("the task"), 48);
    }

    /// Sixty-third review BD5: asked of the choice itself, since tests run unoptimised.
    #[test]
    fn an_optimised_build_serves_from_small_stacks() {
        assert_eq!(serving_stack(true), 4 * 1024 * 1024);
        assert_eq!(serving_stack(false), STACK_BYTES);
    }

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    /// The plugin author guide documents every `plugin` subcommand and each of its options,
    /// so a new required option (such as `enable --reviewed`) cannot go undocumented.
    #[test]
    fn the_author_guide_documents_every_plugin_command_and_option() {
        let guide = include_str!("../../../docs/plugins/authoring.md");
        let mut cli = Cli::command();
        let plugin = cli
            .find_subcommand_mut("plugin")
            .expect("the plugin command");
        let mut missing = Vec::new();
        for command in plugin.get_subcommands() {
            let name = command.get_name();
            if !guide.contains(&format!("corlith plugin {name}")) {
                missing.push(format!("corlith plugin {name}"));
            }
            for option in command.get_arguments().filter_map(|arg| arg.get_long()) {
                if !guide.contains(&format!("--{option}")) {
                    missing.push(format!("corlith plugin {name} --{option}"));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "docs/plugins/authoring.md does not mention {missing:?}"
        );
    }

    #[test]
    fn every_subcommand_has_help() {
        fn walk(command: &mut clap::Command, path: &mut Vec<String>, seen: &mut usize) {
            *seen += 1;
            let mut args = vec!["corlith".to_owned()];
            args.extend(path.iter().cloned());
            args.push("--help".to_owned());
            let error = Cli::try_parse_from(&args).expect_err("--help exits");
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp,
                "{args:?}"
            );
            assert!(!error.to_string().is_empty());
            for sub in command.get_subcommands_mut() {
                if sub.get_name() == "help" {
                    continue;
                }
                path.push(sub.get_name().to_owned());
                walk(sub, path, seen);
                path.pop();
            }
        }
        let mut command = Cli::command();
        command.build();
        let mut seen = 0;
        walk(&mut command, &mut Vec::new(), &mut seen);
        // corlith, serve, setup, healthcheck, migrate, completion, status, routes, doctor, deploy(2: status, mark), maintenance(3: on, off, status), user(14: with list,
        // show, delete, assign-role, remove-role, sessions, end-sessions, sign-in-link), personal(2: export, erase), backup(6: create, now, list, verify, show, sanitise), restore, role(6: create, list, permissions, grant, revoke, delete), plugin(23, with `ledger-key` and its `generate`, `catalogue` and its build, renew, check, appoint), config(7: export, import, status, diff, get, set, delete),
        // ai(3: draft, qualify, build), audit(2: verify, carry-unknown), db(5: harden, check-paths, record-file-uses, check-file-uses, site-key-reset), jobs(9: work, list, show, run-due,
        // retry, cancel, pause, resume, prune), cache(4: clear, invalidate, bins, warm), mail(4: test, suppress, unsuppress, suppressions), api(token: create, list, revoke),
        // theme(4: check, list, use, settings), search(2: rebuild, status), design(check), state(4: list, get, set, delete), log(4: list, show, follow, undo),
        // media(renditions: list, add, change, remove, flush, build), translations(3: status, export, import),
        // content(20: types, describe, sample, list, preview-links, withdraw-preview-links,
        // show, create, update, publish, move-stage, unpublish, delete, revisions, revert, rekey,
        // release-key, export, import, prune), import(5: inspect, run, status, messages, rollback), term(5: list, create, update, delete, rekey),
        // menu(4: list, add, update,
        // remove), agent(12: create, list, show, set-budgets, pause, resume, delete, pause-all,
        // resume-all, create-token, revoke-token, policy), approval(7: tools, list, show,
        // approve, refuse, enable, disable), type(2: create, add-field), listing(2: list, create),
        // assist and their groups.
        assert_eq!(
            seen,
            1 + 8 + (1 + 7) + 1
                // targets, sync; transfer (hidden): about, send, receive; scaffold: theme,
                // content-type, plugin
                + 2 + (1 + 3) + (1 + 3)
                + (1 + 2)
                + (1 + 3)
                + (1 + 14)
                + (1 + 4)
                + (1 + 2)
                + (1 + 6)
                + 1
                + (1 + 6)
                + (1 + 23 + 1 + 4)
                + (1 + 7)
                + (1 + 3)
                + (1 + 2)
                + (1 + 5)
                + (1 + 9)
                + (1 + 4)
                + (1 + 4)
                + (1 + 3)
                + (1 + (1 + 6))
                + (1 + 3)
                + (1 + 4)
                + (1 + (1 + 3))
                + (1 + 5)
                + (1 + 2)
                + (1 + 1)
                + (1 + 20)
                + (1 + 12)
                + (1 + 5)
                + (1 + 4)
                + (1 + 2)
                + (1 + 2)
                + 1
                // preview: create, list, serve, run, diff, promote, delete, adopt, changes
                + (1 + 9)
                // menu: create, rename; term: create-set; type: change-field, remove-field;
                // listing: update, delete; media: list
                + 8
        );
    }

    #[test]
    fn passwords_and_keys_are_never_plain_arguments() {
        let command = Cli::command();
        let mut stack = vec![&command];
        while let Some(command) = stack.pop() {
            for arg in command.get_arguments() {
                let id = arg.get_id().as_str();
                assert!(
                    !(id.contains("password") && arg.get_action().takes_values()),
                    "`{id}` must not take a password value"
                );
            }
            stack.extend(command.get_subcommands());
        }
        assert!(
            Cli::try_parse_from(["corlith", "user", "create", "a", "a@x", "--password", "x"])
                .is_err()
        );
    }

    #[test]
    fn enable_needs_grants_or_grant_all() {
        assert!(Cli::try_parse_from(["corlith", "plugin", "enable", "hello"]).is_err());
        assert!(
            Cli::try_parse_from([
                "corlith",
                "plugin",
                "enable",
                "hello",
                "--grant",
                "log",
                "--grant-all-requested"
            ])
            .is_err()
        );
        // Consent is bound to a reviewed manifest: the digest is required.
        assert!(
            Cli::try_parse_from([
                "corlith", "plugin", "enable", "hello", "--grant", "log", "--grant", "kv",
            ])
            .is_err()
        );
        let cli = Cli::try_parse_from([
            "corlith",
            "plugin",
            "enable",
            "hello",
            "--grant",
            "log",
            "--grant",
            "kv",
            "--reviewed",
            "ab12",
        ])
        .expect("parses");
        assert!(matches!(
            cli.command,
            Command::Plugin(PluginCommand::Enable { ref grants, grant_all_requested: false, ref reviewed, .. })
                if grants == &["log", "kv"] && reviewed == "ab12"
        ));
    }

    #[test]
    fn settings_file_and_log_format_are_global() {
        let cli = Cli::try_parse_from([
            "corlith",
            "migrate",
            "--settings",
            "x.toml",
            "--log-format",
            "json",
        ])
        .expect("parses");
        assert_eq!(cli.settings, Path::new("x.toml"));
        assert_eq!(cli.log_format, LogFormat::Json);
    }
}
