//! `corlith @NAME <command>`: a command run by the site at a target ([`crate::targets`]).
//!
//! The system's own `ssh`, `docker` or `podman` is started with an argument vector; no shell of
//! this machine sees any of it. With `ssh` there is one at the other side, so what goes there is
//! quoted by [`quote`], in one place.

use std::ffi::OsString;
use std::io::{BufRead, IsTerminal as _, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as Process, ExitCode, ExitStatus};

use clap::Parser as _;
use clap::error::ErrorKind;
use corlith_core::{Error, Result, brand};
use corlith_tools::{exit, render};

use crate::targets::{Place, Server, Target, Targets};
use crate::{
    AiCommand, AiCommands, ApiCommand, AuditCommand, BackupCommand, CatalogueCommand, Cli, Command,
    DbCommand, DesignCommand, JobsCommand, LedgerKeyCommand, LogCommand, MailCommand, MediaCommand,
    PersonalCommand, PluginCommand, SearchCommand, ThemeCommand, TokenCommand, UserCommand,
};

/// The option that names a target where a shell gives `@` a meaning of its own (PowerShell).
const TARGET: &str = "--target";
const YES: &str = "--yes";
/// The option (hidden, [`Cli::unless_production`]) that goes with a grave command to a target the
/// file does not call production.
const UNLESS_PRODUCTION: &str = "--unless-production";

/// `word` as a POSIX shell reads it back: itself where no shell would see anything in it, else in
/// single quotes, inside which only the single quote means something.
pub fn quote(word: &str) -> Result<String> {
    if word.contains('\0') {
        return Err(Error::invalid("argument", "has a zero byte in it"));
    }
    let plain = |c: char| c.is_ascii_alphanumeric() || "_-./:,@+=".contains(c);
    // `=` first is a command's path in some shells.
    if !word.is_empty() && word.chars().all(plain) && !word.starts_with('=') {
        return Ok(word.to_owned());
    }
    Ok(format!("'{}'", word.replace('\'', r"'\''")))
}

/// Whether the command's input and output are a person's terminal, or bytes for a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Talk {
    Terminal,
    Bytes,
}

/// A program to start, with its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Where it runs; none: here.
    dir: Option<PathBuf>,
}

impl Invocation {
    /// `corlith args` at `target`; `settings` is the settings file of the site here.
    pub fn new(target: &Target, settings: &Path, args: &[String], talk: Talk) -> Result<Self> {
        let itself = || {
            std::env::current_exe()
                .map_err(|error| Error::internal(format!("this program's own path: {error}")))
        };
        let owned = |args: &[String]| args.iter().map(OsString::from).collect::<Vec<_>>();
        let corlith = || std::iter::once(brand::SLUG.to_owned()).chain(args.iter().cloned());
        Ok(match &target.place {
            Place::Here => {
                let mut all = vec!["--settings".into(), settings.as_os_str().to_owned()];
                all.extend(owned(args));
                Self {
                    program: itself()?,
                    args: all,
                    dir: None,
                }
            }
            Place::Directory(dir) => Self {
                program: itself()?,
                args: owned(args),
                dir: Some(dir.clone()),
            },
            Place::Server(server, path) => {
                // Not one of the directories a shell looks up for a relative path (`CDPATH`).
                let path = if path.starts_with('/') {
                    path.clone()
                } else {
                    format!("./{path}")
                };
                let mut line = format!("cd {} && exec", quote(&path)?);
                for word in corlith() {
                    line.push(' ');
                    line.push_str(&quote(&word)?);
                }
                ssh(server, line, talk)
            }
            Place::Container {
                server,
                runtime,
                container,
                path,
            } => {
                let mut words = vec!["exec".to_owned(), "-i".to_owned()];
                if talk == Talk::Terminal {
                    words.push("-t".to_owned());
                }
                if let Some(path) = path {
                    words.push("-w".to_owned());
                    words.push(path.clone());
                }
                words.push(container.clone());
                words.extend(corlith());
                match server {
                    None => Self {
                        program: runtime.program().into(),
                        args: owned(&words),
                        dir: None,
                    },
                    Some(server) => {
                        let mut line = format!("exec {}", runtime.program());
                        for word in words {
                            line.push(' ');
                            line.push_str(&quote(&word)?);
                        }
                        ssh(server, line, talk)
                    }
                }
            }
        })
    }

    /// The process, its input and output those of this one.
    pub fn process(&self) -> Process {
        let mut process = Process::new(&self.program);
        process.args(&self.args);
        if let Some(dir) = &self.dir {
            process.current_dir(dir);
            // What this shell sets is for the site here: the other's database is in its own file.
            for (name, _) in std::env::vars_os() {
                let text = name.to_string_lossy().to_uppercase();
                if text.starts_with(brand::ENV_PREFIX) {
                    process.env_remove(&name);
                }
            }
        }
        process
    }

    /// What to say when it could not be started.
    pub fn failed(&self, error: &std::io::Error) -> Error {
        Error::config(format!("{}: {error}", self.program.display()))
    }
}

/// `line` for the login shell at `server`. The server gets no use of the user's agent, display or
/// forwarded ports; everything else, host keys first of all, is as the user's `ssh` is set up.
fn ssh(server: &Server, line: String, talk: Talk) -> Invocation {
    let mut args: Vec<OsString> = ["-a", "-x", "-o", "ClearAllForwardings=yes"]
        .map(OsString::from)
        .into();
    args.push(if talk == Talk::Terminal { "-t" } else { "-T" }.into());
    if let Some(port) = server.port {
        args.push("-p".into());
        args.push(port.to_string().into());
    }
    if let Some(user) = &server.user {
        args.push("-l".into());
        args.push(user.into());
    }
    args.push("--".into());
    args.push(server.host.clone().into());
    args.push(line.into());
    Invocation {
        program: "ssh".into(),
        args,
        dir: None,
    }
}

/// The status to exit with after `status`: the same, or that of a program a signal ended.
fn passed_on(status: ExitStatus) -> u8 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return u8::try_from(128 + signal).unwrap_or(exit::FAILURE);
    }
    status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(exit::FAILURE)
}

/// A command line with a target in it: `corlith [--settings FILE] @NAME …`.
struct Asked {
    settings: PathBuf,
    target: String,
    args: Vec<String>,
}

/// The target in `args` (without the program), if there is one before the command.
fn asked(args: Vec<OsString>) -> Option<Result<Asked>> {
    let mut settings = PathBuf::from(brand::SETTINGS_FILE);
    let mut before = Vec::new();
    let mut args = args.into_iter();
    let target = loop {
        let arg = args.next()?;
        let text = arg.to_str()?;
        if text == "--settings" {
            settings = args.next()?.into();
        } else if let Some(file) = text.strip_prefix("--settings=") {
            settings = file.into();
        } else if text == "--log-format" {
            before.push(format!("{text}={}", args.next()?.to_str()?));
        } else if text.starts_with("--log-format=") {
            before.push(text.to_owned());
        } else if text == TARGET {
            break args.next()?.to_str()?.to_owned();
        } else if let Some(name) = text.strip_prefix("--target=") {
            break name.to_owned();
        } else if text.starts_with('@') {
            break text.to_owned();
        } else {
            return None;
        }
    };
    let mut all = before;
    for arg in args {
        match arg.into_string() {
            Ok(arg) => all.push(arg),
            Err(_) => return Some(Err(Error::invalid("argument", "is not text"))),
        }
    }
    Some(Ok(Asked {
        settings,
        target,
        args: all,
    }))
}

/// Run the command line `args` (without the program) at the target it names; `None` when it names
/// none and is for this site.
pub fn intercept(args: Vec<OsString>) -> Option<ExitCode> {
    let asked = asked(args)?;
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let run = || {
        let asked = asked?;
        let targets = Targets::beside(&asked.settings)?;
        let target = targets.get(&asked.target)?;
        // Questions go beside the output, which may be somebody's file.
        let args = agreed(
            target,
            asked.args,
            terminal,
            &mut std::io::stdin().lock(),
            &mut std::io::stderr(),
        )?;
        let talk = if terminal {
            Talk::Terminal
        } else {
            Talk::Bytes
        };
        let invocation = Invocation::new(target, &asked.settings, &args, talk)?;
        let status = invocation
            .process()
            .status()
            .map_err(|error| invocation.failed(&error))?;
        Ok(passed_on(status))
    };
    Some(match run() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("Error: {error}");
            ExitCode::from(corlith_tools::exit_code(&error))
        }
    })
}

/// `args` as they go to `target`, once whoever runs them agreed to what they do there.
fn agreed(
    target: &Target,
    args: Vec<String>,
    terminal: bool,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<Vec<String>> {
    match args.first() {
        None => return Err(Error::invalid("command", "say what to run there")),
        Some(first) if first.starts_with('@') => {
            return Err(Error::invalid("command", "one target at a time"));
        }
        Some(_) => {}
    }
    let end = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    let named = |arg: &String| arg.strip_prefix("--yes=").map(str::to_owned);
    let names: Vec<String> = args[..end].iter().filter_map(named).collect();
    let mut rest: Vec<String> = Vec::with_capacity(args.len());
    let mut at_end = end;
    for (at, arg) in args.iter().enumerate() {
        if at < end && named(arg).is_some() {
            at_end -= 1;
        } else {
            rest.push(arg.clone());
        }
    }
    for name in &names {
        if name.strip_prefix('@').unwrap_or(name) != target.name {
            return Err(Error::invalid(
                "yes",
                format!("`--yes={name}` names another target than @{}", target.name),
            ));
        }
    }
    let grave = grave(&rest).filter(|_| names.is_empty());
    if grave.is_some() && !target.production {
        // The file may be wrong, and somebody else may have written it: the site has a say too
        // (seventy-first review BL10).
        rest.insert(0, format!("{UNLESS_PRODUCTION}={}", target.name));
        return Ok(rest);
    }
    if let Some(why) = grave {
        let question = format!(
            "This {why}, at @{}: {}, a production site.",
            target.name, target.place
        );
        confirm_by_name(&question, &target.name, terminal, input, out)?;
    } else if names.is_empty() {
        return Ok(rest);
    }
    // The site there is told that it was agreed to, where the command has a word for it.
    let mut said = rest.clone();
    said.insert(at_end, YES.to_owned());
    let unknown = parsed(&rest).is_err() && !names.is_empty();
    Ok(if unknown || parsed(&said).is_ok() {
        said
    } else {
        rest
    })
}

/// Refuse a grave command that was sent to `target` without its name, as to a site that is not
/// production, where the site itself says that it is.
pub(crate) fn not_at_production(target: &str, production: bool) -> Result<()> {
    if !production {
        return Ok(());
    }
    let name = render::printable(target);
    Err(Error::invalid(
        corlith_tools::CONFIRM_FIELD,
        format!(
            "this site is production (its own app.environment says so), and the file of targets \
             does not say it of @{name}. Nothing was done. Correct the file, or add --yes={name}"
        ),
    ))
}

/// Have `name` typed, after `question`.
pub fn confirm_by_name(
    question: &str,
    name: &str,
    terminal: bool,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<()> {
    let question = render::printable(question);
    let unconfirmed = |why: String| Error::invalid(corlith_tools::CONFIRM_FIELD, why);
    if !terminal {
        return Err(unconfirmed(format!(
            "{question} Nothing was done. Nobody is there to ask: add --yes={name} (--yes alone \
             does not cover it)"
        )));
    }
    let failed = |error: std::io::Error| Error::internal(format!("asking: {error}"));
    writeln!(out, "{question} Type its name, {name}, to go on:").map_err(failed)?;
    let mut answer = String::new();
    input.read_line(&mut answer).map_err(failed)?;
    if answer.trim() == name {
        Ok(())
    } else {
        Err(unconfirmed(
            "that is not its name. Nothing was done".to_owned(),
        ))
    }
}

fn parsed(args: &[String]) -> std::result::Result<Cli, clap::Error> {
    Cli::try_parse_from(std::iter::once(brand::SLUG).chain(args.iter().map(String::as_str)))
}

/// Why the command is not to be run at a production site without its name; `None` when it is no
/// more than any other.
fn grave(args: &[String]) -> Option<&'static str> {
    match parsed(args) {
        Ok(cli) => weigh(&cli.command),
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            None
        }
        Err(_) => Some("is a command this version of the program does not know"),
    }
}

const LOSES: &str = "cannot be undone";
const MAY_LOSE: &str = "may carry out a step that cannot be undone";
const COPIES: &str = "copies everybody's personal data into a preview there";
const POWER: &str = "changes who may do what, or what may run";
const STARTS: &str = "applies pending migrations and starts work beside the site's own server";

/// Every command that is not a tool is decided on here: a new one does not compile until it is.
fn weigh(command: &Command) -> Option<&'static str> {
    if let Some(tool) = command.tool() {
        return if tool.dry_run() {
            None
        } else if tool.changes_authority() {
            Some(POWER)
        } else {
            tool.destroys().then_some(LOSES)
        };
    }
    match command {
        Command::Healthcheck
        | Command::Completion { .. }
        | Command::Targets(_)
        | Command::Scaffold(_) => None,
        Command::Serve | Command::Setup(_) => Some(STARTS),
        Command::Migrate => Some(LOSES),
        Command::Restore(_) | Command::Sync(_) => Some(LOSES),
        Command::Transfer(command) => command.changes().then_some(LOSES),
        Command::Preview(command) => match command.weighs() {
            crate::preview::Weight::Light => None,
            crate::preview::Weight::Copies => Some(COPIES),
            crate::preview::Weight::Starts => Some(STARTS),
            crate::preview::Weight::Loses => Some(LOSES),
        },
        Command::User(command) => match command {
            UserCommand::Password { .. }
            | UserCommand::TwoStepReset { .. }
            | UserCommand::TwoStepEnrolmentCode { .. } => Some(POWER),
            UserCommand::Tool(_) => None,
        },
        Command::Plugin(command) => plugin(command),
        Command::Ai(command) => match command {
            AiCommands::Assistant(AiCommand::Draft { .. } | AiCommand::Qualify { .. })
            | AiCommands::Build { .. } => None,
        },
        Command::Audit(command) => match command {
            AuditCommand::Verify { .. } => None,
            AuditCommand::CarryUnknown { yes, .. } => yes.then_some(LOSES),
        },
        Command::Db(command) => match command {
            DbCommand::Harden { .. } => Some(POWER),
            DbCommand::CheckPaths | DbCommand::CheckFileUses => None,
            DbCommand::RecordFileUses {
                as_this_version, ..
            } => as_this_version.then_some(LOSES),
            DbCommand::SiteKeyReset { yes, .. } => yes.then_some(LOSES),
        },
        Command::Jobs(command) => match command {
            JobsCommand::Work => Some(STARTS),
            JobsCommand::Prune { .. } | JobsCommand::Cancel { .. } => Some(LOSES),
            JobsCommand::Pause { .. } => {
                Some("holds back the site's work until somebody resumes it")
            }
            JobsCommand::Retry { .. } | JobsCommand::Resume { .. } | JobsCommand::Tool(_) => None,
        },
        Command::Mail(command) => match command {
            MailCommand::Test { .. }
            | MailCommand::Suppress { .. }
            | MailCommand::Suppressions { .. } => None,
            MailCommand::Unsuppress { .. } => Some("lets mail go to somebody who stopped it"),
        },
        Command::Backup(command) => match command {
            BackupCommand::Create { .. }
            | BackupCommand::Verify { .. }
            | BackupCommand::Show { .. }
            | BackupCommand::Sanitise { .. }
            | BackupCommand::List { .. }
            | BackupCommand::Now => None,
        },
        // It asks before it runs a plan, and once more for each step that destroys something; but it
        // may run one there.
        Command::Assist(_) => Some(MAY_LOSE),
        Command::Personal(command) => match command {
            PersonalCommand::Export { .. } => None,
            PersonalCommand::Erase { yes, .. } => yes.then_some(LOSES),
        },
        Command::Api(ApiCommand::Token(command)) => match command {
            TokenCommand::Create { .. } | TokenCommand::Revoke { .. } => Some(POWER),
            TokenCommand::List { .. } => None,
        },
        Command::Theme(command) => match command {
            ThemeCommand::Check { .. }
            | ThemeCommand::List
            | ThemeCommand::Use { .. }
            | ThemeCommand::Settings { .. } => None,
        },
        Command::Design(DesignCommand::Check) => None,
        Command::Search(SearchCommand::Rebuild | SearchCommand::Tool(_))
        | Command::Log(LogCommand::Tool(_) | LogCommand::Follow(_))
        | Command::Media(MediaCommand::Renditions(_) | MediaCommand::Tool(_))
        | Command::Role(_)
        | Command::Agent(_)
        | Command::Approval(_)
        | Command::Config(_)
        | Command::Cache(_)
        | Command::Maintenance(_)
        | Command::Content(_)
        | Command::Import(_)
        | Command::Term(_)
        | Command::Type(_)
        | Command::Listing(_)
        | Command::Menu(_)
        | Command::State(_)
        | Command::Translations(_)
        | Command::Tool(_) => None,
    }
}

fn plugin(command: &PluginCommand) -> Option<&'static str> {
    match command {
        PluginCommand::Search { .. }
        | PluginCommand::Outdated { .. }
        | PluginCommand::Keygen { .. }
        | PluginCommand::Pack { .. }
        | PluginCommand::Verify { .. }
        | PluginCommand::Review { .. }
        | PluginCommand::Reject { .. }
        | PluginCommand::Keys
        | PluginCommand::List
        | PluginCommand::Versions { .. }
        | PluginCommand::LedgerKey(LedgerKeyCommand::Generate { file: false })
        | PluginCommand::Catalogue(
            CatalogueCommand::Build { .. }
            | CatalogueCommand::Renew { .. }
            | CatalogueCommand::Check { .. }
            | CatalogueCommand::Appoint { .. },
        ) => None,
        PluginCommand::Uninstall { .. } => Some(LOSES),
        PluginCommand::Install { .. }
        | PluginCommand::Update { .. }
        | PluginCommand::LedgerAdopt { .. }
        | PluginCommand::LedgerKey(LedgerKeyCommand::Generate { file: true })
        | PluginCommand::Enable { .. }
        | PluginCommand::Approve { .. }
        | PluginCommand::Disable { .. }
        | PluginCommand::Recover { .. }
        | PluginCommand::RevokeKey { .. }
        | PluginCommand::Activate { .. }
        | PluginCommand::Rollback { .. } => Some(POWER),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AWKWARD: &[&str] = &[
        "plain",
        "",
        " ",
        "two  words",
        "it's",
        "'",
        "''",
        "\"double\"",
        "a\nb",
        "\n",
        "tab\there",
        "$(id)",
        "`id`",
        "${HOME}",
        "$HOME",
        "~",
        "~root",
        "-rf",
        "--yes",
        "=ls",
        "a=b",
        "*",
        "?",
        "[a]",
        "{a,b}",
        "a;id",
        "a&id",
        "a|id",
        "a>b",
        "<a",
        "#no",
        "!!",
        "\\",
        "a\\",
        "\\'",
        "'\\''",
        "%s",
        "é漢😀",
        "\u{1b}[2J",
        "C:\\a b\\c",
    ];

    fn owned(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    /// The `sh` of this machine. Without one the test fails, rather than prove nothing in silence
    /// (seventy-first review BL9); whoever cannot have one says so with `CORLITH_TEST_WITHOUT_SH`.
    fn sh() -> Option<PathBuf> {
        let runs = |shell: &Path| {
            Process::new(shell)
                .args(["-c", "exit 7"])
                .status()
                .is_ok_and(|status| status.code() == Some(7))
        };
        // Git's, which does not put its own on the `PATH` of Windows.
        let found = ["sh", "C:/Program Files/Git/bin/sh.exe"]
            .map(PathBuf::from)
            .into_iter()
            .find(|shell| runs(shell));
        assert!(
            found.is_some() || std::env::var_os("CORLITH_TEST_WITHOUT_SH").is_some(),
            "NOT TESTED: how a shell reads what `corlith @NAME` sends over ssh. There is no `sh` \
             here: install Git for Windows, or set CORLITH_TEST_WITHOUT_SH=1 to go on without"
        );
        found
    }

    /// What a real shell makes of it. The vectors below and the stand-in of `tests/targets.rs`
    /// read it too, but as this program understands a shell.
    #[test]
    fn a_shell_reads_back_what_was_quoted() {
        let mut script = String::from("printf '%s\\0'");
        for word in AWKWARD {
            script.push(' ');
            script.push_str(&quote(word).expect("can be quoted"));
        }
        let Some(shell) = sh() else {
            return;
        };
        let mut shell = Process::new(shell)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("sh starts");
        // As a script on its input: how this machine passes arguments is not what is tested.
        shell
            .stdin
            .take()
            .expect("input")
            .write_all(script.as_bytes())
            .expect("writes");
        let out = shell.wait_with_output().expect("ends");
        assert!(out.status.success());
        let mut read: Vec<&[u8]> = out.stdout.split(|byte| *byte == 0).collect();
        assert_eq!(read.pop(), Some(&b""[..]));
        let wanted: Vec<&[u8]> = AWKWARD.iter().map(|word| word.as_bytes()).collect();
        assert_eq!(read, wanted);
    }

    #[test]
    fn quoting_leaves_plain_words_alone_and_refuses_a_zero_byte() {
        for (word, quoted) in [
            ("status", "status"),
            ("--format=json", "--format=json"),
            ("/srv/site", "/srv/site"),
            ("", "''"),
            ("=ls", "'=ls'"),
            ("a b", "'a b'"),
            ("it's", r"'it'\''s'"),
            ("$(id)", "'$(id)'"),
            ("é", "'é'"),
        ] {
            assert_eq!(quote(word).expect(word), quoted);
        }
        quote("a\0b").expect_err("a zero byte");
    }

    fn at(place: Place) -> Target {
        Target {
            name: "there".to_owned(),
            production: true,
            place,
        }
    }

    fn vector(place: Place, args: &[&str], talk: Talk) -> (String, Vec<String>) {
        let invocation = Invocation::new(&at(place), Path::new("corlith.toml"), &owned(args), talk)
            .expect("a vector");
        (
            invocation.program.display().to_string(),
            invocation
                .args
                .iter()
                .map(|arg| arg.to_str().expect("text").to_owned())
                .collect(),
        )
    }

    #[test]
    fn each_transport_gets_a_vector() {
        let server = || Server {
            host: "www.example.org".to_owned(),
            user: Some("deploy".to_owned()),
            port: Some(2222),
        };
        let (program, args) = vector(
            Place::Server(server(), "/srv/my site".to_owned()),
            &["config", "set", "a", "$(id) 'x'"],
            Talk::Bytes,
        );
        assert_eq!(program, "ssh");
        assert_eq!(
            args,
            [
                "-a",
                "-x",
                "-o",
                "ClearAllForwardings=yes",
                "-T",
                "-p",
                "2222",
                "-l",
                "deploy",
                "--",
                "www.example.org",
                r"cd '/srv/my site' && exec corlith config set a '$(id) '\''x'\'''",
            ]
        );
        let bare = Server {
            user: None,
            port: None,
            ..server()
        };
        let (_, args) = vector(
            Place::Server(bare, "site".to_owned()),
            &["status"],
            Talk::Terminal,
        );
        assert_eq!(
            args[4..],
            [
                "-t",
                "--",
                "www.example.org",
                "cd ./site && exec corlith status"
            ]
        );
        let container = |server| Place::Container {
            server,
            runtime: crate::targets::Runtime::Podman,
            container: "site-1".to_owned(),
            path: Some("/app/a b".to_owned()),
        };
        let (program, args) = vector(container(None), &["log", "a b"], Talk::Terminal);
        assert_eq!(program, "podman");
        assert_eq!(
            args,
            [
                "exec", "-i", "-t", "-w", "/app/a b", "site-1", "corlith", "log", "a b"
            ]
        );
        let (program, args) = vector(container(Some(server())), &["log", "a b"], Talk::Bytes);
        assert_eq!(program, "ssh");
        assert_eq!(
            args.last().map(String::as_str),
            Some("exec podman exec -i -w '/app/a b' site-1 corlith log 'a b'")
        );
        // Nothing about host keys is ever said to `ssh`.
        assert!(!args.iter().any(|arg| arg.contains("HostKey")), "{args:?}");
    }

    #[test]
    fn a_target_stands_before_the_command() {
        let read = |args: &[&str]| {
            asked(args.iter().map(OsString::from).collect()).map(|asked| {
                let asked = asked.expect("text");
                (asked.settings, asked.target, asked.args)
            })
        };
        assert!(read(&["status"]).is_none());
        assert!(read(&["user", "show", "@bob"]).is_none());
        assert!(read(&["--settings", "@x"]).is_none());
        assert!(read(&[]).is_none());
        let (settings, target, args) = read(&["@staging", "log", "@x"]).expect("a target");
        assert_eq!(settings, Path::new("corlith.toml"));
        assert_eq!((target.as_str(), args), ("@staging", owned(&["log", "@x"])));
        for line in [
            ["--settings", "s.toml", "--target", "staging", "status"].as_slice(),
            &["--settings=s.toml", "--target=staging", "status"],
        ] {
            let (settings, target, args) = read(line).expect("a target");
            assert_eq!(settings, Path::new("s.toml"));
            assert_eq!((target.as_str(), args), ("staging", owned(&["status"])));
        }
        let (_, _, args) = read(&["--log-format", "json", "@a", "status"]).expect("a target");
        assert_eq!(args, owned(&["--log-format=json", "status"]));
    }

    /// `agreed` at a production target, or another; `typed`: what is typed at a terminal.
    fn agree(production: bool, args: &[&str], typed: Option<&str>) -> Result<Vec<String>> {
        let target = Target {
            production,
            ..at(Place::Here)
        };
        agreed(
            &target,
            owned(args),
            typed.is_some(),
            &mut typed.unwrap_or_default().as_bytes(),
            &mut Vec::new(),
        )
    }

    #[test]
    fn a_production_target_is_named_before_harm_is_done() {
        let unconfirmed = |args: &[&str], typed: Option<&str>| {
            let error = agree(true, args, typed).expect_err("is asked for");
            assert_eq!(
                corlith_tools::exit_code(&error),
                exit::UNCONFIRMED,
                "{args:?}"
            );
        };
        for args in [
            ["user", "delete", "bob"].as_slice(),
            &["user", "delete", "bob", "--yes"],
            &["user", "password", "bob"],
            &["role", "grant", "editor", "--permission", "a"],
            &["config", "import", "c", "--yes"],
            &["deploy", "--yes"],
            &["restore", "f", "--replace"],
            &["migrate"],
            &["serve"],
            &["plugin", "install", "x"],
            &["api", "token", "create", "--user", "a", "--name", "b"],
            &["agent", "resume-all"],
            &["approval", "approve", "a", "b"],
            &["approval", "enable"],
            &["log", "undo", "a"],
            &["personal", "erase", "a@example.org", "--yes"],
            &["transfer", "receive", "--bytes", "1"],
            &["sync", "@a", "@b"],
            // Of another release, for all that is known here.
            &["obliterate", "--now"],
            &["user", "delete", "bob", "--shred"],
        ] {
            unconfirmed(args, None);
            unconfirmed(args, Some("yes\n"));
            unconfirmed(args, Some(""));
            agree(true, args, Some("there\n")).expect("its name");
            // At another target nothing is asked here, and the site there is told to refuse if it
            // is production after all (seventy-first review BL10).
            let sent = agree(false, args, None).expect("goes on");
            assert_eq!(sent[0], "--unless-production=there");
            assert_eq!(sent[1..], owned(args));
            let named = [args, &["--yes=there"]].concat();
            let sent = agree(false, &named, None).expect("goes on");
            assert!(
                !sent.iter().any(|arg| arg.contains("production")),
                "{sent:?}"
            );
        }
        for args in [
            ["status"].as_slice(),
            &["user", "list"],
            &["user", "delete", "bob", "--dry-run"],
            &["personal", "erase", "a@example.org"],
            &["config", "export", "c"],
            &["backup", "create", "f"],
            &["user", "delete", "--help"],
        ] {
            assert_eq!(agree(true, args, None).expect("no harm"), owned(args));
            assert_eq!(agree(false, args, None).expect("no harm"), owned(args));
        }
    }

    #[test]
    fn the_name_given_reaches_the_site_as_a_plain_yes() {
        for (args, sent) in [
            (
                ["user", "delete", "bob", "--yes=there"].as_slice(),
                ["user", "delete", "bob", "--yes"].as_slice(),
            ),
            (
                &["--yes=@there", "user", "delete", "--yes", "bob"],
                &["user", "delete", "--yes", "bob"],
            ),
            // It has no word for it.
            (&["migrate", "--yes=there"], &["migrate"]),
            (
                &["erase", "--yes=there", "--", "a"],
                &["erase", "--yes", "--", "a"],
            ),
            // Behind `--` it is not ours.
            (
                &["user", "delete", "--yes=there", "--", "--yes=x"],
                &["user", "delete", "--yes", "--", "--yes=x"],
            ),
        ] {
            assert_eq!(agree(true, args, None).expect("named"), owned(sent));
        }
        let typed = agree(true, &["user", "delete", "bob"], Some("there\n")).expect("typed");
        assert_eq!(typed, owned(&["user", "delete", "bob", "--yes"]));
        for args in [
            ["user", "delete", "bob", "--yes=other"].as_slice(),
            &["user", "delete", "bob", "--yes="],
            &["user", "delete", "bob", "--", "--yes=there"],
            &[],
            &["@other", "status"],
        ] {
            agree(true, args, None).expect_err("not agreed to");
        }
    }
}
