//! `corlith sync @FROM @TO`, and `corlith transfer`, which the sites at both ends run for it.
//!
//! The sites do the work with what `backup create`, `backup sanitise` and `restore` do; this
//! machine asks who they are, asks the operator, and passes the archive on without keeping it.
//! Personal data is taken out where it is, before anything leaves the source.

use std::fmt;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::thread::JoinHandle;

use corlith_backup::Archive;
use corlith_core::{Error, Result};
use corlith_kernel::tools::OperatorKey;
use corlith_tools::render;
use serde::{Deserialize, Serialize};

use crate::remote::{Invocation, Talk, confirm_by_name};
use crate::targets::{Place, Target, Targets};
use crate::{BackupCommand, BackupKey, Environment, Io, RestoreCommand, backup, serve};

/// What a line of `corlith transfer` begins with that is for the program at the other end. A
/// server may greet whoever logs in, so such a line need not be the first.
const MARK: &str = "corlith-transfer 1 ";
/// The most that is read while looking for one.
const MAX_GREETING: u64 = 64 * 1024;
/// Sent after an archive once its source ended well. Without it nothing is changed.
const GO: u8 = b'+';
/// The longest line of the other side shown as one.
const MAX_LINE: u64 = 8 * 1024;
/// How many lines of the other side are shown.
const MAX_LINES: usize = 1_000;
/// The most bytes a source may say it sends without `--any-size`.
const MOST_SENT: u64 = 64 * GIB;
/// What stays free on the destination's disk once they are there, without `--any-size`.
const SPARE: u64 = GIB;
const GIB: u64 = 1024 * 1024 * 1024;
/// How many of the backups `sync` made of a destination are kept there.
const KEPT: usize = 3;

/// `corlith sync`.
#[derive(Debug, clap::Args)]
pub struct SyncCommand {
    /// The target to copy, such as `@production`. It is not changed.
    #[arg(value_name = "FROM")]
    from: String,
    /// The target whose site is replaced, such as `@local` (the site here).
    #[arg(value_name = "TO")]
    to: String,
    /// Take personal data out of the copy also when FROM is not production.
    #[arg(long, conflicts_with = "with_personal_data")]
    sanitise: bool,
    /// Copy a production site as it is, with everybody's data. Asks for its name.
    #[arg(long)]
    with_personal_data: bool,
    /// Let TO be a production site. Asks for its name.
    #[arg(long)]
    into_production: bool,
    #[command(flatten)]
    how: Receiving,
    /// Do not ask. `--yes` alone covers replacing a site that is not production; for a production
    /// site, and for --with-personal-data, name the target: `--yes=production`. Repeatable.
    #[arg(long, value_name = "TARGET", num_args = 0..=1, require_equals = true, default_missing_value = "")]
    yes: Vec<String>,
}

/// How the destination takes a copy.
#[derive(Debug, Clone, clap::Args)]
pub struct Receiving {
    /// Also while the destination's server runs, as in a container. Restart it afterwards: until
    /// then it answers from what it remembers.
    #[arg(long)]
    while_running: bool,
    /// Also a copy of more than 64 GiB, one that leaves less than 1 GiB of the destination's disk
    /// free, and one that says it becomes more than a hundred times as large as it is.
    #[arg(long)]
    any_size: bool,
    /// Keep every backup `sync` makes of the destination. Without it, once a copy is in place, only
    /// the newest three of them stay.
    #[arg(long)]
    keep_backups: bool,
    /// Put every file into this storage of the destination (`local` or `s3`).
    #[arg(long, value_name = "STORAGE")]
    files_to: Option<String>,
}

/// `corlith transfer`: what `sync` runs at a target.
#[derive(Debug, clap::Subcommand)]
pub enum TransferCommand {
    /// Say who this site is.
    About,
    /// Write a copy of this site to standard output.
    Send {
        /// With everybody's data. Otherwise personal data is taken out.
        #[arg(long)]
        whole: bool,
    },
    /// Read a copy from standard input and put it in place of this site, which is backed up first.
    Receive {
        /// The length of the copy.
        #[arg(long)]
        bytes: u64,
        /// Refuse one that has personal data in it.
        #[arg(long)]
        sanitised: bool,
        /// Also when this site is production (`app.environment`).
        #[arg(long)]
        into_production: bool,
        #[command(flatten)]
        how: Receiving,
    },
}

impl TransferCommand {
    /// Whether the site is another one afterwards.
    pub(crate) fn changes(&self) -> bool {
        matches!(self, Self::Receive { .. })
    }
}

/// What a site says of itself.
#[derive(Debug, Serialize, Deserialize)]
pub struct About {
    corlith: String,
    pub production: bool,
    address: String,
    running: bool,
}

impl fmt::Display for About {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = format!(
            "{}, Corlith {}, {}, its server {}",
            self.address,
            self.corlith,
            if self.production {
                "production"
            } else {
                "not production"
            },
            if self.running { "runs" } else { "is stopped" },
        );
        f.write_str(&render::printable(&text))
    }
}

/// What stands before an archive.
#[derive(Debug, Serialize, Deserialize)]
struct Header {
    bytes: u64,
    sanitised: bool,
}

/// What stands after a restore that ended well.
#[derive(Debug, Serialize, Deserialize)]
struct Done {
    done: bool,
}

fn output(error: std::io::Error) -> Error {
    Error::internal(format!("output: {error}"))
}

fn marked(io: &mut Io<'_>, what: &impl Serialize) -> Result<()> {
    let text = serde_json::to_string(what).map_err(Error::internal)?;
    io.line(format!("{MARK}{text}"))?;
    io.out.flush().map_err(output)
}

/// The first marked line of `from`, a site at a target; what stands before it is dropped.
fn read_marked<T: for<'de> Deserialize<'de>>(from: &mut impl BufRead) -> Option<T> {
    let mut left = MAX_GREETING;
    let mut line = Vec::new();
    while left > 0 {
        line.clear();
        let read = from.by_ref().take(left).read_until(b'\n', &mut line).ok()?;
        if read == 0 {
            return None;
        }
        left = left.saturating_sub(read as u64);
        if let Some(text) = line.strip_prefix(MARK.as_bytes()) {
            return serde_json::from_slice(text).ok();
        }
    }
    None
}

/// Each line of `from`, made safe to print, given to `each` until that has no use for more.
fn lines(from: impl Read, mut each: impl FnMut(String) -> bool) {
    let mut from = BufReader::new(from);
    let mut line = Vec::new();
    loop {
        line.clear();
        match from.by_ref().take(MAX_LINE).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                let text = String::from_utf8_lossy(&line);
                if !each(text.trim_end_matches(['\r', '\n']).to_owned()) {
                    return;
                }
            }
        }
    }
}

/// What the other side says, as far as it is shown: safe to print, and no more than [`MAX_LINES`]
/// lines, however much it says (seventy-first review BL6).
struct Shown(usize);

impl Shown {
    /// `line` as it is to be printed, if it is.
    fn line(&mut self, line: &str) -> Option<String> {
        self.0 = self.0.saturating_add(1);
        match self.0.cmp(&(MAX_LINES + 1)) {
            std::cmp::Ordering::Less => Some(render::printable(line)),
            std::cmp::Ordering::Equal => Some("(it says more, which is not shown)".to_owned()),
            std::cmp::Ordering::Greater => None,
        }
    }
}

/// `corlith transfer …` at a target. Ended with this value, if it has not ended by itself.
struct Running {
    name: String,
    child: Child,
    messages: Option<JoinHandle<()>>,
}

impl Running {
    /// Start it. What it has to say to a person is printed with the target's name before it, and
    /// nothing in it reaches the terminal as a control character.
    fn start(target: &Target, settings: &Path, args: &[String], input: Stdio) -> Result<Self> {
        let mut all = vec!["transfer".to_owned()];
        all.extend_from_slice(args);
        let invocation = Invocation::new(target, settings, &all, Talk::Bytes)?;
        let mut child = invocation
            .process()
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| invocation.failed(&error))?;
        let name = target.name.clone();
        let messages = child.stderr.take().map(|stderr| {
            let name = name.clone();
            std::thread::spawn(move || {
                let mut shown = Shown(0);
                lines(stderr, |line| {
                    shown
                        .line(&line)
                        .is_none_or(|line| writeln!(std::io::stderr(), "[@{name}] {line}").is_ok())
                });
            })
        });
        Ok(Self {
            name,
            child,
            messages,
        })
    }

    fn output(&mut self) -> Result<ChildStdout> {
        self.child
            .stdout
            .take()
            .ok_or_else(|| Error::internal("no output"))
    }

    fn input(&mut self) -> Result<ChildStdin> {
        self.child
            .stdin
            .take()
            .ok_or_else(|| Error::internal("no input"))
    }

    /// Wait for its end, and for the last of what it said.
    fn end(&mut self) -> Result<ExitStatus> {
        let status = self
            .child
            .wait()
            .map_err(|error| Error::internal(format!("@{}: {error}", self.name)))?;
        if let Some(messages) = self.messages.take() {
            let _ = messages.join();
        }
        Ok(status)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Fails when it has ended, which is as good.
        let _ = self.child.kill();
        let _ = self.end();
    }
}

/// Ask the site at `target` who it is.
pub(crate) fn about(target: &Target, settings: &Path) -> Result<About> {
    let mut site = Running::start(target, settings, &["about".to_owned()], Stdio::null())?;
    let said = read_marked(&mut BufReader::new(site.output()?));
    let status = site.end()?;
    said.filter(|_| status.success()).ok_or_else(|| {
        Error::conflict(format!(
            "@{} did not answer as a site of this release: is the connection right, is the path \
             the site's, and is the `corlith` found there this version?",
            target.name
        ))
    })
}

/// Whether two targets are plainly the same site. Two names for one server are not noticed.
fn same(one: &Target, other: &Target) -> bool {
    let dir = |place: &Place| match place {
        Place::Here => Path::new(".").canonicalize().ok(),
        Place::Directory(dir) => dir.canonicalize().ok(),
        _ => None,
    };
    let (first, second) = (dir(&one.place), dir(&other.place));
    one.place == other.place || (first.is_some() && first == second)
}

/// `corlith sync`.
pub fn sync(command: &SyncCommand, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    let settings = env.settings_file();
    let targets = Targets::beside(settings)?;
    let from = targets.get(&command.from)?;
    let to = targets.get(&command.to)?;
    if same(from, to) {
        return Err(Error::invalid("to", "is the site to copy itself"));
    }
    let bare = |name: &String| name.strip_prefix('@').unwrap_or(name).to_owned();
    let agreed: Vec<String> = command.yes.iter().map(bare).collect();
    if let Some(other) = agreed
        .iter()
        .find(|name| !name.is_empty() && **name != from.name && **name != to.name)
    {
        return Err(Error::invalid(
            "yes",
            format!("`{other}` is neither of the two targets"),
        ));
    }

    let source = about(from, settings)?;
    let destination = about(to, settings)?;
    // Either is enough: the file may be wrong, and somebody else may have written it.
    let from_production = from.production || source.production;
    let into_production = to.production || destination.production;
    io.line(format!("From @{}: {source}", from.name))?;
    io.line(format!("To @{}: {destination}", to.name))?;
    if into_production && !command.into_production {
        return Err(Error::conflict(format!(
            "@{} is a production site ({}). Nothing was changed. --into-production lets it be \
             replaced all the same",
            to.name,
            if to.production {
                "the file of targets says so"
            } else {
                "its own app.environment says so"
            }
        )));
    }
    if destination.running && !command.how.while_running {
        return Err(running(&format!("@{}", to.name)));
    }

    let sanitise = !command.with_personal_data && (command.sanitise || from_production);
    let named = |name: &String| agreed.contains(name);
    if from_production && !sanitise && !named(&from.name) {
        let question = format!(
            "This copies the data of everybody who has to do with @{} ({}) to @{} as it is: \
             names, addresses, password hashes, private files.",
            from.name, from.place, to.name
        );
        confirm_by_name(&question, &from.name, env.terminal, io.input, io.out)?;
    }
    let question = format!(
        "This replaces everything the site at @{} ({}, {}) has with a copy of @{}{}. What it has is \
         backed up there first.",
        to.name,
        to.place,
        destination.address,
        from.name,
        if sanitise {
            " without personal data"
        } else {
            ", personal data included"
        }
    );
    if !named(&to.name) && (into_production || !agreed.contains(&String::new())) {
        if into_production {
            confirm_by_name(&question, &to.name, env.terminal, io.input, io.out)?;
        } else {
            confirm(&question, "add --yes", env.terminal, io)?;
        }
    }

    let how = (sanitise, into_production, &command.how);
    pass_on(from, to, settings, how, io)
}

/// Ask at a terminal whether to go on; `instead` is what to do where nobody can be asked.
pub(crate) fn confirm(
    question: &str,
    instead: &str,
    terminal: bool,
    io: &mut Io<'_>,
) -> Result<()> {
    let question = render::printable(question);
    let unconfirmed = |why: String| Error::invalid(corlith_tools::CONFIRM_FIELD, why);
    if !terminal {
        return Err(unconfirmed(format!(
            "{question} Nothing was done. Nobody is there to ask: {instead}"
        )));
    }
    io.line(format!("{question} Type `yes` to go on:"))?;
    let mut answer = String::new();
    io.input
        .read_line(&mut answer)
        .map_err(|error| Error::internal(format!("asking: {error}")))?;
    if matches!(answer.trim(), "yes" | "y") {
        Ok(())
    } else {
        Err(unconfirmed("nothing was done".to_owned()))
    }
}

fn running(whose: &str) -> Error {
    Error::conflict(format!(
        "the server of {whose} runs (something listens on its http.bind). Nothing was changed. \
         Stop it and its workers first, or add --while-running and restart it afterwards"
    ))
}

/// Let `from` write a copy, and `to` read it.
fn pass_on(
    from: &Target,
    to: &Target,
    settings: &Path,
    (sanitise, into_production, how): (bool, bool, &Receiving),
    io: &mut Io<'_>,
) -> Result<()> {
    io.line(format!("@{} makes the copy.", from.name))?;
    let mut args = vec!["send".to_owned()];
    if !sanitise {
        args.push("--whole".to_owned());
    }
    let mut source = Running::start(from, settings, &args, Stdio::null())?;
    let mut archive = BufReader::new(source.output()?);
    let nothing = |why: &str| {
        Error::conflict(format!(
            "@{} {why}. Nothing was changed at @{}",
            from.name, to.name
        ))
    };
    let Some(header) = read_marked::<Header>(&mut archive) else {
        source.end()?;
        return Err(nothing("made no copy; what it said is above"));
    };
    if sanitise && !header.sanitised {
        return Err(nothing(
            "was asked for a copy without personal data and sends another",
        ));
    }

    io.line(format!(
        "Copying {} bytes from @{} to @{}.",
        header.bytes, from.name, to.name
    ))?;
    let mut args = vec!["receive".to_owned(), format!("--bytes={}", header.bytes)];
    for (asked, flag) in [
        (sanitise, "--sanitised"),
        (into_production, "--into-production"),
        (how.while_running, "--while-running"),
        (how.any_size, "--any-size"),
        (how.keep_backups, "--keep-backups"),
    ] {
        if asked {
            args.push(flag.to_owned());
        }
    }
    if let Some(storage) = &how.files_to {
        args.push(format!("--files-to={storage}"));
    }
    let mut destination = Running::start(to, settings, &args, Stdio::piped())?;
    let mut input = destination.input()?;
    let said = destination.output()?;
    let mut done = false;
    let sent = std::thread::scope(|scope| {
        let source = &mut source;
        // What goes wrong here ends the destination's input before the word it waits for.
        let sending = scope.spawn(move || {
            copy(&mut archive, &mut input, header.bytes)?;
            drop(archive);
            if source.end()?.success() {
                input
                    .write_all(&[GO])
                    .and_then(|()| input.flush())
                    .map_err(|error| Error::conflict(format!("the connection broke: {error}")))
            } else {
                Err(Error::conflict("it did not end well"))
            }
        });
        // Printed as it is said: nothing of it is kept.
        let mut shown = Shown(0);
        lines(said, |line| {
            if let Some(text) = line.strip_prefix(MARK) {
                done |= serde_json::from_str::<Done>(text).is_ok_and(|done| done.done);
            } else if let Some(line) = shown.line(&line) {
                // Whether or not this can be printed, the other side is not to be ended half way.
                drop(io.line(format!("[@{}] {line}", to.name)));
            }
            true
        });
        sending
            .join()
            .unwrap_or_else(|_| Err(Error::internal("sending the copy failed")))
    });
    let status = destination.end()?;
    match sent {
        Ok(()) if done && status.success() => {
            io.line(format!("@{} is a copy of @{} now.", to.name, from.name))
        }
        Ok(()) => Err(Error::conflict(format!(
            "@{0} did not say that it finished. If it gave a reason above, that says what state it \
             is in. If the connection broke, it goes on by itself: wait, and look with `corlith \
             @{0} doctor`. The `corlith restore` it printed above, run there, puts back what it had",
            to.name
        ))),
        Err(error) => Err(nothing(&format!(
            "could not be copied ({error}); what the sites said is above"
        ))),
    }
}

/// Exactly `bytes` bytes.
fn copy(from: impl Read, mut to: impl Write, bytes: u64) -> Result<()> {
    let copied = std::io::copy(&mut from.take(bytes), &mut to)
        .and_then(|copied| to.flush().map(|()| copied))
        .map_err(|error| Error::conflict(format!("the connection broke: {error}")))?;
    if copied == bytes {
        Ok(())
    } else {
        Err(Error::conflict(format!(
            "{copied} of {bytes} bytes came, then no more"
        )))
    }
}

/// `corlith transfer`.
pub async fn transfer(
    command: TransferCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    match command {
        TransferCommand::About => {
            let about = About {
                corlith: env!("CARGO_PKG_VERSION").to_owned(),
                production: env.settings.app.environment.is_production(),
                address: env.settings.app.base_url.clone(),
                running: serve::listens(env).await?,
            };
            marked(io, &about)
        }
        TransferCommand::Send { whole } => {
            let mut work = Work::begin(env)?;
            let sent = send(whole, &work, env, io, operator).await;
            work.end();
            sent
        }
        TransferCommand::Receive {
            bytes,
            sanitised,
            into_production,
            how,
        } => {
            env.settings.validate()?;
            if env.settings.app.environment.is_production() && !into_production {
                return Err(Error::conflict(
                    "this is a production site (app.environment). Nothing was changed",
                ));
            }
            if !how.while_running && serve::listens(env).await? {
                return Err(running("this site"));
            }
            let mut work = Work::begin(env)?;
            let received = receive(bytes, sanitised, &how, &work, env, io, operator).await;
            work.end();
            received
        }
    }
}

async fn send(
    whole: bool,
    work: &Work,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    // Standard output is the archive's.
    let mut beside = std::io::stderr();
    let mut said = Io {
        out: &mut beside,
        input: &mut *io.input,
    };
    let file = copy_here(whole, work, env, &mut said, operator).await?;
    let mut archive = File::open(&file).map_err(Error::storage)?;
    let header = Header {
        bytes: archive.metadata().map_err(Error::storage)?.len(),
        sanitised: !whole,
    };
    marked(io, &header)?;
    copy(&mut archive, &mut *io.out, header.bytes)
}

/// Write a copy of the site here into `work`, without personal data unless it is to be `whole`.
pub(crate) async fn copy_here(
    whole: bool,
    work: &Work,
    env: &Environment,
    said: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<PathBuf> {
    let file = work.dir().join("copy.corlith");
    if whole {
        // Not encrypted: the destination need not have this site's key, and the key would vouch
        // for more than that the copy is one.
        backup::create(env, said, operator, (&file, &file), None).await?;
    } else {
        let first = work.dir().join("whole.corlith");
        let create = BackupCommand::Create {
            file: first.clone(),
            key_file: None,
        };
        backup::run(create, env, said, operator).await?;
        let sanitise = BackupCommand::Sanitise {
            file: first.clone(),
            out: file.clone(),
            key: BackupKey::default(),
            out_key_file: None,
        };
        backup::run(sanitise, env, said, operator).await?;
        // At once: sending may take long.
        std::fs::remove_file(&first).map_err(Error::storage)?;
    }
    Ok(file)
}

/// Refuse to take `bytes` bytes, which is only what their source says, where `free` are free:
/// asked before the first of them is written (seventy-first review BL5).
fn has_room(bytes: u64, free: Option<u64>) -> Result<()> {
    let why = if bytes > MOST_SENT {
        "more than the 64 GiB taken unasked".to_owned()
    } else if let Some(free) = free
        && bytes.saturating_add(SPARE) > free
    {
        format!("and {free} are free on the disk it would go to, of which 1 GiB is to stay free")
    } else {
        return Ok(());
    };
    Err(Error::conflict(format!(
        "the copy is said to have {bytes} bytes, {why}. Nothing was changed. Add --any-size if that \
         is right"
    )))
}

async fn receive(
    bytes: u64,
    sanitised: bool,
    how: &Receiving,
    work: &Work,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let unchanged = |error: Error| Error::conflict(format!("{error}. Nothing was changed"));
    if !how.any_size {
        has_room(bytes, fs4::available_space(work.dir()).ok())?;
    }
    let mut spool = tempfile::NamedTempFile::new_in(work.dir()).map_err(Error::storage)?;
    copy(&mut *io.input, &mut spool, bytes).map_err(unchanged)?;
    let file = spool.into_temp_path();
    let mut word = [0];
    if io.input.read_exact(&mut word).is_err() || word != [GO] {
        return Err(Error::conflict(
            "the copy came, but not the word that its source ended well. Nothing was changed",
        ));
    }
    {
        // Without this site's own key, so that one it opens is refused: nothing that was sent
        // vouches for itself.
        let mut archive = Archive::open(&file, None, true).map_err(unchanged)?;
        if sanitised && !archive.manifest().sanitised {
            return Err(Error::conflict(
                "the copy says that it has personal data in it. Nothing was changed",
            ));
        }
        if !how.any_size {
            corlith_backup::check_size(&archive)?;
        }
        corlith_backup::verify(&mut archive).map_err(unchanged)?;
    }

    let backups = Backups(&work.place);
    let before = backups.free_name();
    // Under its name only when it is whole, and the site is about to be replaced.
    let made = work.dir().join("before.corlith");
    let there = backup::create_if_there(env, io, operator, (&made, &before))
        .await
        .map_err(unchanged)?;
    if !work.point.claim(Point::REPLACING) {
        // Told to stop in this very moment: that removes the work, and ends this process.
        std::future::pending::<()>().await;
    }
    let again = once_more(there.is_some());
    if let Some(there) = there {
        std::fs::rename(&made, &before).map_err(|error| unchanged(Error::storage(error)))?;
        let said = crate::remote::quote(&before.display().to_string())
            .and_then(|file| io.line(way_back(&file, &there)))
            .and_then(|()| io.out.flush().map_err(output));
        if let Err(error) = said {
            // Nobody knows of it, and nothing was changed.
            let _ = std::fs::remove_file(&before);
            return Err(unchanged(error));
        }
        if let Err(error) = backups.remember(&before) {
            io.line(format!(
                "That backup will never be removed for you: {error}"
            ))?;
        }
    }
    let restore = RestoreCommand {
        file: file.to_path_buf(),
        key: BackupKey {
            key_file: None,
            unencrypted: true,
        },
        replace: true,
        keep_api_tokens: false,
        keep_jobs: false,
        sanitised: true,
        any_size: how.any_size,
        files_to: how.files_to.clone(),
    };
    let mut steady = Steady(Some(&mut *io.out));
    let mut said = Io {
        out: &mut steady,
        input: &mut *io.input,
    };
    backup::restore_passing(restore, again, env, &mut said, operator).await?;
    if !how.keep_backups {
        backups.keep_the_newest("sync", &mut said)?;
    }
    said.line(if how.while_running {
        "Restart the server now: it still answers from what it remembers of the old site."
    } else {
        "The server can be started again."
    })?;
    marked(&mut said, &Done { done: true })
}

/// What to do when the restore of the copy went wrong half way: the copy is gone when this ends, so
/// it is not that restore again (seventy-fourth review BO1).
fn once_more(backed_up: bool) -> String {
    let mut text = "run the sync again".to_owned();
    if backed_up {
        text.push_str(", or go back to the backup made of this site, with the command given above");
    }
    text
}

/// How to put `file`, the backup of what was here, back.
pub(crate) fn way_back(file: &str, there: &backup::Before) -> String {
    let mut text = format!(
        "Backed up what is here. To go back to it, whatever happens from now on, run here: corlith \
         restore {file} --replace --keep-api-tokens"
    );
    if there.has_plugins && !there.encrypted {
        let _ = write!(
            text,
            "\nThis site has no backup.key, so nothing vouches for the plugins in that backup: once \
             it is put back they are held until you run corlith plugin ledger-adopt."
        );
    }
    text
}

/// The backups a command made of the site here before it changed it, in a directory of its own:
/// `sync`'s, and those of what `corlith preview promote` brings. Which they are is in a list
/// beside them, with the size and the time each had: a file of another name, one put there under
/// such a name, and one changed since are somebody's own, and are never removed.
pub(crate) struct Backups<'a>(pub(crate) &'a Path);

/// One of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Made {
    file: String,
    bytes: u64,
    /// Nanoseconds since 1970, as text: more than a JSON number holds everywhere.
    modified: String,
}

/// The list of [`Backups`].
const LIST: &str = "made.json";

impl Backups<'_> {
    /// `before-<time>.corlith`, a name nothing has yet: one transfer at a time asks. To the
    /// millisecond, so that the names of two made in one second stand in the order of their making.
    pub(crate) fn free_name(&self) -> PathBuf {
        let time = chrono::Utc::now().format("%Y%m%dT%H%M%S%3fZ");
        let mut name = self.0.join(format!("before-{time}.corlith"));
        let mut number = 2;
        while name.symlink_metadata().is_ok() {
            name = self.0.join(format!("before-{time}-{number}.corlith"));
            number += 1;
        }
        name
    }

    /// Whether `file` is a name [`Self::free_name`] gives: the list names no other place.
    fn is_ours(file: &str) -> bool {
        file.strip_prefix("before-")
            .and_then(|rest| rest.strip_suffix(".corlith"))
            .is_some_and(|time| {
                let plain = |c: char| c.is_ascii_digit() || matches!(c, 'T' | 'Z' | '-');
                !time.is_empty() && time.chars().all(plain)
            })
    }

    /// `file` as it is now, if it is a file.
    fn look(&self, file: &str) -> Option<Made> {
        let there = self.0.join(file).symlink_metadata().ok()?;
        let modified = there.modified().ok()?;
        let since = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
        there.is_file().then(|| Made {
            file: file.to_owned(),
            bytes: there.len(),
            modified: since.as_nanos().to_string(),
        })
    }

    /// Those in the list that are there still as they were made, oldest first.
    fn list(&self) -> Vec<Made> {
        let text = std::fs::read(self.0.join(LIST)).unwrap_or_default();
        let listed: Vec<Made> = serde_json::from_slice(&text).unwrap_or_default();
        listed
            .into_iter()
            .filter(|made| {
                Self::is_ours(&made.file) && self.look(&made.file).as_ref() == Some(made)
            })
            .collect()
    }

    fn write(&self, list: &[Made]) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(self.0).map_err(Error::storage)?;
        serde_json::to_writer(&mut file, list).map_err(Error::internal)?;
        file.persist(self.0.join(LIST))
            .map(drop)
            .map_err(|error| Error::storage(error.error))
    }

    /// Note `file`, made just now.
    pub(crate) fn remember(&self, file: &Path) -> Result<()> {
        let name = file.file_name().and_then(|name| name.to_str());
        let made = name
            .and_then(|name| self.look(name))
            .ok_or_else(|| Error::storage(format!("{} is not there", file.display())))?;
        let mut list = self.list();
        list.push(made);
        self.write(&list)
    }

    /// Remove all but the newest [`KEPT`], and say which of those `whose` made here went.
    pub(crate) fn keep_the_newest(&self, whose: &str, io: &mut Io<'_>) -> Result<()> {
        let mut list = self.list();
        let newest = list.split_off(list.len().saturating_sub(KEPT));
        if list.is_empty() {
            return Ok(());
        }
        let (mut removed, mut left) = (Vec::new(), Vec::new());
        for made in list {
            match std::fs::remove_file(self.0.join(&made.file)) {
                Ok(()) => removed.push(made.file),
                Err(error) => {
                    io.line(format!("{} could not be removed: {error}", made.file))?;
                    left.push(made);
                }
            }
        }
        left.extend(newest);
        if let Err(error) = self.write(&left) {
            io.line(format!("The list of backups was not written: {error}"))?;
        }
        if removed.is_empty() {
            return Ok(());
        }
        io.line(format!(
            "Of the backups {whose} made here, the newest {KEPT} are kept. Removed: {}. \
             --keep-backups keeps all.",
            removed.join(", ")
        ))
    }
}

/// An output that may go away: a restore that began is finished whether or not anybody still
/// listens.
struct Steady<'a>(Option<&'a mut dyn Write>);

impl Write for Steady<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if let Some(out) = &mut self.0
            && out.write_all(bytes).is_err()
        {
            self.0 = None;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(out) = &mut self.0
            && out.flush().is_err()
        {
            self.0 = None;
        }
        Ok(())
    }
}

/// The directory a transfer has its archives in, beside the site's files: as private as they are,
/// and on a disk that has room for a site. One transfer at a time.
pub(crate) struct Work {
    place: PathBuf,
    dir: Option<tempfile::TempDir>,
    /// Given back by the system when this process ends, however that happens.
    _lock: File,
    point: Point,
}

/// Which came first: that the replacing of the site began, after which nothing stops it, or that
/// somebody stopped the transfer. Only one of them does (seventy-first review BL7).
#[derive(Clone, Default)]
struct Point(Arc<AtomicU8>);

impl Point {
    const NEITHER: u8 = 0;
    const REPLACING: u8 = 1;
    const STOPPED: u8 = 2;

    /// Whether `what` came first.
    fn claim(&self, what: u8) -> bool {
        self.0
            .compare_exchange(Self::NEITHER, what, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

const WORK: &str = "work-";

impl Work {
    pub(crate) fn begin(env: &Environment) -> Result<Self> {
        let beside = env.settings.storage.files_dir.parent();
        let place = std::path::absolute(beside.unwrap_or(Path::new("")).join("sync"))
            .map_err(Error::storage)?;
        let failed =
            |error: std::io::Error| Error::storage(format!("{}: {error}", place.display()));
        std::fs::create_dir_all(&place).map_err(failed)?;
        private(&place).map_err(failed)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(place.join("lock"))
            .map_err(failed)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(Error::conflict(
                    "another sync is at work at this site. Nothing was changed",
                ));
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(failed(error)),
        }
        // Nobody else has the lock, so these are of transfers that were killed.
        for entry in std::fs::read_dir(&place).map_err(failed)?.flatten() {
            let ours = entry.file_name().to_string_lossy().starts_with(WORK);
            if ours && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                std::fs::remove_dir_all(entry.path()).map_err(failed)?;
            }
        }
        let dir = tempfile::Builder::new()
            .prefix(WORK)
            .tempdir_in(&place)
            .map_err(failed)?;
        private(dir.path()).map_err(failed)?;
        let point = Point::default();
        tokio::spawn(stop(dir.path().to_owned(), point.clone()));
        Ok(Self {
            place,
            dir: Some(dir),
            _lock: lock,
            point,
        })
    }

    pub(crate) fn dir(&self) -> &Path {
        self.dir.as_ref().map_or(&self.place, |dir| dir.path())
    }

    /// Remove what was made, and say so when that fails.
    pub(crate) fn end(&mut self) {
        if let Some(dir) = self.dir.take() {
            let path = dir.path().to_owned();
            if let Err(error) = dir.close() {
                let path = path.display();
                let _ = writeln!(
                    std::io::stderr(),
                    "Remove {path} by hand: it has a copy of the site in it, and could not be \
                     removed ({error})."
                );
            }
        }
    }
}

/// Let only the owner into `dir`.
#[cfg(unix)]
pub(crate) fn private(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// On Windows it has the permissions of the directory it is in: those of the site's own data.
#[cfg(not(unix))]
#[expect(clippy::unnecessary_wraps, reason = "the other one fails")]
pub(crate) fn private(_: &Path) -> std::io::Result<()> {
    Ok(())
}

/// When this process is told to stop: remove `dir` and stop, unless the site is being replaced.
async fn stop(dir: PathBuf, point: Point) {
    loop {
        if !told_to_stop().await {
            return;
        }
        let mut out = std::io::stderr();
        if !point.claim(Point::STOPPED) {
            let _ = writeln!(
                out,
                "The site is being replaced, which is not stopped half way. Wait for its end."
            );
            continue;
        }
        let _ = std::fs::remove_dir_all(&dir);
        let _ = writeln!(out, "Stopped. Nothing was changed.");
        std::process::exit(130);
    }
}

/// Completes on Ctrl-C and, where there are such, on the signals of a system that stops and of a
/// terminal that is closed. `false`: nothing can be waited for.
#[cfg(unix)]
async fn told_to_stop() -> bool {
    use tokio::signal::unix::{SignalKind, signal};
    let (Ok(mut terminate), Ok(mut hangup)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::hangup()),
    ) else {
        return false;
    };
    tokio::select! {
        done = tokio::signal::ctrl_c() => done.is_ok(),
        _ = terminate.recv() => true,
        _ = hangup.recv() => true,
    }
}

#[cfg(not(unix))]
async fn told_to_stop() -> bool {
    tokio::signal::ctrl_c().await.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_greeting_before_the_line_is_passed_over_and_not_without_end() {
        let read = |text: &str| read_marked::<Header>(&mut text.as_bytes()).map(|h| h.bytes);
        let line = format!("{MARK}{{\"bytes\":7,\"sanitised\":true}}\n");
        assert_eq!(read(&line), Some(7));
        assert_eq!(read(&format!("Welcome!\r\n\n{line}rest")), Some(7));
        assert_eq!(read(&format!("{}\n{line}", "a".repeat(70_000))), None);
        assert_eq!(read(""), None);
        assert_eq!(read(&format!("{MARK}{{}}\n")), None);
    }

    #[test]
    fn a_short_copy_is_an_error() {
        let mut out = Vec::new();
        copy(&mut "abcdef".as_bytes(), &mut out, 4).expect("enough");
        assert_eq!(out, b"abcd");
        copy(&mut "ab".as_bytes(), &mut out, 4).expect_err("too little");
    }

    #[test]
    fn what_a_source_says_it_sends_is_held_against_a_ceiling_and_the_disk() {
        has_room(5 * GIB, Some(6 * GIB)).expect("fits");
        has_room(5 * GIB, None).expect("nobody knows");
        for (bytes, free) in [
            (5 * GIB, Some(6 * GIB - 1)),
            (MOST_SENT + 1, None),
            (MOST_SENT + 1, Some(u64::MAX)),
            (u64::MAX, Some(u64::MAX)),
        ] {
            let error = has_room(bytes, free).expect_err("too much").to_string();
            assert!(error.contains("--any-size"), "{error}");
        }
    }

    #[test]
    fn what_the_other_side_says_is_shown_up_to_a_bound() {
        let mut shown = Shown(0);
        assert_eq!(
            shown.line("a\u{1b}[2J").as_deref(),
            Some(render::printable("a\u{1b}[2J").as_str())
        );
        let printed = (1..5 * MAX_LINES).filter_map(|_| shown.line("x")).count();
        assert_eq!(printed, MAX_LINES);
    }

    /// Seventy-first review BL7: of a stop and the start of the replacing, one wins.
    #[test]
    fn a_stop_and_the_replacing_never_both_go_on() {
        for _ in 0..200 {
            let point = Point::default();
            let won = std::thread::scope(|scope| {
                [Point::REPLACING, Point::STOPPED]
                    .map(|what| {
                        scope.spawn({
                            let point = point.clone();
                            move || point.claim(what)
                        })
                    })
                    .map(|claim| claim.join().expect("ends"))
            });
            assert!(won[0] != won[1], "{won:?}");
        }
        // And whichever did stays.
        let point = Point::default();
        assert!(point.claim(Point::REPLACING));
        assert!(!point.claim(Point::STOPPED) && !point.claim(Point::REPLACING));
    }

    #[test]
    fn a_way_back_says_when_the_plugins_will_be_held() {
        let said = |encrypted, has_plugins| {
            way_back(
                "f",
                &backup::Before {
                    encrypted,
                    has_plugins,
                },
            )
            .contains("ledger-adopt")
        };
        assert_eq!(
            [said(false, true), said(true, true), said(false, false)],
            [true, false, false]
        );
    }

    /// Seventy-fourth review BO1: the copy is gone, so nobody is told to restore it again; the
    /// backup is spoken of only where one was made.
    #[test]
    fn a_sync_that_went_wrong_is_run_again_and_not_its_restore() {
        assert_eq!(once_more(false), "run the sync again");
        let with = once_more(true);
        assert!(with.starts_with("run the sync again, or go back"), "{with}");
        // What it points to is printed before, whatever follows.
        let before = backup::Before {
            encrypted: true,
            has_plugins: false,
        };
        assert!(way_back("f", &before).contains("run here: corlith restore f"));
    }

    #[test]
    fn only_backups_that_sync_made_are_removed() {
        let dir = tempfile::tempdir().expect("dir");
        let backups = Backups(dir.path());
        let names = || {
            let mut names: Vec<String> = std::fs::read_dir(dir.path())
                .expect("reads")
                .map(|entry| {
                    entry
                        .expect("reads")
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .filter(|name| name != LIST)
                .collect();
            names.sort();
            names
        };
        let mut said = Vec::new();
        let mut keep = || {
            said.clear();
            let mut io = Io {
                out: &mut said,
                input: &mut std::io::empty(),
            };
            backups.keep_the_newest("sync", &mut io).expect("keeps");
            String::from_utf8(said.clone()).expect("text")
        };
        let make = |name: &str, text: &str| {
            let file = dir.path().join(name);
            std::fs::write(&file, text).expect("writes");
            file
        };
        // A person's, by such a name and by another.
        make("before-20200101T000000Z.corlith", "mine");
        make("mine.corlith", "mine");
        let ours: Vec<String> = (1..=6)
            .map(|day| format!("before-2026010{day}T000000Z.corlith"))
            .collect();
        for name in &ours {
            backups.remember(&make(name, "ours")).expect("noted");
        }
        // Somebody put another in the place of the second.
        make(&ours[1], "somebody else's");
        let text = keep();
        assert!(
            text.contains(&ours[0]) && text.contains(&ours[2]) && !text.contains(&ours[1]),
            "{text}"
        );
        let mut left = vec![
            "before-20200101T000000Z.corlith".to_owned(),
            ours[1].clone(),
        ];
        left.extend_from_slice(&ours[3..]);
        left.push("mine.corlith".to_owned());
        assert_eq!(names(), left);
        assert_eq!(keep(), "");

        // A list that somebody wrote names no other place.
        let outside = dir.path().join("sub");
        std::fs::create_dir(&outside).expect("dir");
        std::fs::write(outside.join("x.corlith"), "x").expect("writes");
        let mut list: Vec<Made> = ["sub/x.corlith", "mine.corlith"]
            .into_iter()
            .map(|name| backups.look(name).expect("there"))
            .collect();
        list.extend(backups.list());
        backups.write(&list).expect("writes");
        assert_eq!(keep(), "");
        assert!(outside.join("x.corlith").exists() && dir.path().join("mine.corlith").exists());
        std::fs::write(dir.path().join(LIST), "no list").expect("writes");
        assert_eq!(keep(), "");
        assert!(backups.free_name().symlink_metadata().is_err());
    }

    #[test]
    fn an_output_that_is_gone_stops_nothing() {
        struct Gone;
        impl Write for Gone {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
        }
        let mut gone = Gone;
        let mut out = Steady(Some(&mut gone));
        writeln!(out, "a line").expect("goes on");
        out.flush().expect("goes on");
    }
}
