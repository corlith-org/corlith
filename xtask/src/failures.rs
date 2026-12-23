//! **What failed, where a reader without a sign-in can see it.** On GitHub Actions the log of a
//! public repository's job needs a sign-in, but error annotations do not. So there every cargo
//! step's output is read while it is passed on, the names in it that say what went wrong are
//! kept (failed tests and where they panicked, compiler errors, files that are not formatted),
//! and the task's failure is printed as one error annotation holding them.
//!
//! Annotations are public, so only names and places in the source are kept, never the text of a
//! panic or of a test's output: a value in one could be something that must not be shown to
//! everybody. Nothing inside a test's output block is kept (but where the failed test itself
//! panicked), and once a test program runs, no other line it could have written past the
//! capture is taken for an error. What remains: the names of tests, which are public in the
//! source, and a test that deliberately prints a line in one of the kept shapes, each of which
//! holds names and numbers only.
//!
//! **What the output cannot do.** GitHub's runner obeys commands in a step's output
//! (`::error::`, `::add-mask::`, …), whoever printed them, so a watched command's output is
//! written between `::stop-commands::<token>` and `::<token>::`, the token made at random for
//! each command and never given to it (fiftieth review AQ10). The runner reads the two streams
//! of a step apart, so both of the command's go to the one the fence is in. What a command
//! printed and this program prints again is fenced in the same way ([`show`], [`print_to`]).
//!
//! **What is not fenced.** Of the steps this program runs, every one that is not cargo, since only
//! cargo's output is watched: `npm` (the frontend's checks, builds and tests, the browser tests
//! among them, whose reporter speaks to the runner in workflow commands) and `docker`. Nor a nested
//! `cargo xtask`, which fences its own steps. Of the workflows, the steps that run neither cargo
//! nor this program: the actions, and `npm ci` with the download of the browsers.
//!
//! The fence stops commands, not *problem matchers*: the runner compares every line it did not
//! obey with the patterns an action registered, and makes an annotation of one that fits. So the
//! workflows remove those `actions/setup-node` registers, in every job that uses it (fifty-second
//! review AS1).
//!
//! It holds against what a command prints, not against code that means to break it: that runs as
//! the runner's own user and could write to the step's log itself. The runner reads commands
//! again with the next step, also when one is killed inside a fence.

use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

/// Findings of one kind named in an annotation; the rest are counted.
const MAX_NAMED: usize = 40;

/// How long the output may stay open after the command itself ended (a process it left behind
/// may hold it).
const OUTPUT_GRACE: Duration = Duration::from_secs(5);

/// Whether this runs as a GitHub Actions job.
pub fn on_github() -> bool {
    std::env::var_os("GITHUB_ACTIONS").is_some_and(|value| value == "true")
}

/// `text` without terminal colour sequences (`ESC [ … letter`).
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            let _ = chars.by_ref().find(char::is_ascii_alphabetic);
        }
    }
    out
}

/// The longest name or path taken from a line of output.
const MAX_WORD: usize = 200;

/// Whether `text` can be a name or a path: one word, not too long.
fn word(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_WORD && !text.contains(char::is_whitespace)
}

/// The thread and the place (`path:line:col`, nothing after it) a panic's line names. The
/// thread's name is not checked here.
fn panic_of(line: &str) -> Option<(&str, String)> {
    let (thread, rest) = line.strip_prefix("thread '")?.split_once("' ")?;
    let place = rest.split_once("panicked at ")?.1;
    let (path, numbers) = place.split_once(".rs:")?;
    let mut numbers = numbers.split(':');
    let mut number = || {
        numbers
            .next()
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let (row, column) = (number()?, number()?);
    word(path).then(|| (thread, format!("{path}.rs:{row}:{column}")))
}

/// Whether `text` is a test's name as the test program prints it: a path of identifiers, or for a
/// documentation test its file, what it documents and its line; then what is said of how it runs.
fn test_name(text: &str) -> bool {
    let name = |text: &str| {
        word(text)
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_:<>&".contains(c))
    };
    let mut text = text;
    for how in [" - should panic", " - compile fail", " - compile"] {
        text = text.strip_suffix(how).unwrap_or(text);
    }
    let Some((file, rest)) = text.split_once(" - ") else {
        return name(text);
    };
    let Some((item, line)) = rest
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once("(line "))
    else {
        return false;
    };
    let item = item.trim_end();
    word(file)
        && file.ends_with(".rs")
        && file
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./\\".contains(c))
        && (item.is_empty() || name(item))
        && number(line)
}

/// Whether `text` is a number.
fn number(text: &str) -> bool {
    !text.is_empty() && text.len() <= 10 && text.bytes().all(|b| b.is_ascii_digit())
}

/// How cargo describes the signals it knows (`cargo_util::process_error`).
const SIGNALS: [&str; 14] = [
    "SIGABRT: process abort signal",
    "SIGALRM: alarm clock",
    "SIGBUS: access to undefined memory",
    "SIGFPE: erroneous arithmetic operation",
    "SIGHUP: hangup",
    "SIGILL: illegal instruction",
    "SIGINT: terminal interrupt signal",
    "SIGKILL: kill",
    "SIGPIPE: write on a pipe with no one to read",
    "SIGQUIT: terminal quit signal",
    "SIGSEGV: invalid memory reference",
    "SIGSYS: bad system call",
    "SIGTERM: termination signal",
    "SIGTRAP: trace/breakpoint trap",
];

/// Whether `how` is `(signal: <number>)` or that with one of [`SIGNALS`], as cargo says it.
fn signal(how: &str) -> bool {
    how.strip_prefix("(signal: ")
        .and_then(|rest| rest.strip_suffix(')'))
        .is_some_and(|signal| match signal.split_once(", ") {
            Some((at, described)) => number(at) && SIGNALS.contains(&described),
            None => number(signal),
        })
}

/// Whether `line` is cargo's own "a test program failed" error, in exactly its shape.
fn rerun_hint(line: &str) -> bool {
    line.strip_prefix("error: test failed, to rerun pass `")
        .or_else(|| line.strip_prefix("error: doctest failed, to rerun pass `"))
        .and_then(|rest| rest.strip_suffix('`'))
        .is_some_and(|args| {
            args.starts_with('-')
                && args
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || " -_.".contains(c))
        })
}

/// Whether `line` says a test program starts: from here on the stream may hold anything.
fn starts_tests(line: &str) -> bool {
    let line = line.trim_start();
    // cargo names a test program bare; what it merely runs, in backticks.
    (line.starts_with("Running ") && !line.starts_with("Running `"))
        || line.starts_with("Doc-tests ")
        || line
            .strip_prefix("running ")
            .and_then(|rest| {
                rest.strip_suffix(" tests")
                    .or_else(|| rest.strip_suffix(" test"))
            })
            .is_some_and(|count| count.bytes().all(|b| b.is_ascii_digit()))
}

/// A test's output, printed back between its heading and the list of failed tests.
#[derive(Debug)]
struct Block {
    /// The test of the first heading, which the closing list must hold.
    first: String,
    /// Inside what may be the closing list: whether it has named `first`.
    closing: Option<bool>,
}

impl Block {
    /// Whether `line` is the result line that ends the blocks: the one after a list of
    /// failures naming the first block's test, which a test's own output does not hold.
    fn ends_at(&mut self, line: &str) -> bool {
        if line == "failures:" {
            self.closing = Some(false);
        } else if let Some(listed) = self.closing {
            if let Some(name) = line.strip_prefix("    ") {
                self.closing = Some(listed || name == self.first);
            } else if listed && line.starts_with("test result: ") {
                return true;
            } else if !line.is_empty() {
                self.closing = None;
            }
        }
        false
    }
}

/// Where the reading of one stream of output stands.
#[derive(Debug, Default)]
struct Stream {
    /// A test program has started.
    testing: bool,
    block: Option<Block>,
    /// The error that still waits for the line that names its place.
    place_wanted: Option<usize>,
}

/// What the output of a cargo command says went wrong.
#[derive(Debug, Default)]
struct Findings {
    /// Failed tests, in the order they were reported.
    tests: Vec<String>,
    /// The names of their threads.
    failed: HashSet<String>,
    /// Where each thread that panicked did so; a test's thread has the test's name.
    panics: BTreeMap<String, String>,
    /// Everything else: compiler errors with their place, test programs that ended early,
    /// files that are not formatted, a sanitiser's summary.
    errors: Vec<String>,
}

impl Findings {
    /// Whether `thread` is the thread of a test already reported as failed.
    fn failed(&self, thread: &str) -> bool {
        self.failed.contains(thread)
    }

    fn read(&mut self, stream: &mut Stream, line: &str) {
        let line = plain(line);
        let line = line.trim_end();
        let trimmed = line.trim_start();
        if let Some(block) = &mut stream.block {
            if block.ends_at(line) {
                stream.block = None;
            } else if let Some((thread, place)) = panic_of(trimmed)
                && self.failed(thread)
            {
                self.panics.insert(thread.to_owned(), place);
            }
            return;
        }
        stream.testing |= starts_tests(line);
        if let Some(name) = line.strip_prefix("---- ").and_then(|rest| {
            rest.strip_suffix(" stdout ----")
                .or_else(|| rest.strip_suffix(" stderr ----"))
        }) {
            stream.block = Some(Block {
                first: name.to_owned(),
                closing: None,
            });
        } else if let Some(test) = line
            .strip_prefix("test ")
            .and_then(|rest| rest.strip_suffix(" ... FAILED"))
            .filter(|test| test_name(test))
        {
            let thread = test.split(" - should panic").next().unwrap_or(test);
            self.failed.insert(thread.to_owned());
            self.tests.push(test.to_owned());
        } else if let Some((thread, place)) = panic_of(trimmed) {
            if self.failed(thread) || (!stream.testing && word(thread)) {
                self.panics.insert(thread.to_owned(), place);
            }
        } else if let Some((_, how)) = trimmed
            .strip_prefix("process didn't exit successfully: `")
            .and_then(|rest| rest.rsplit_once("` "))
            && signal(how)
        {
            self.errors.push(format!("a program was ended {how}"));
            stream.place_wanted = None;
        } else if stream.testing {
            if rerun_hint(line) {
                self.errors.push(line.to_owned());
            }
        } else if let Some(at) = stream.place_wanted
            && trimmed.starts_with("--> ")
        {
            stream.place_wanted = None;
            if let Some(error) = self.errors.get_mut(at) {
                error.push_str(" at ");
                error.push_str(trimmed.trim_start_matches("--> "));
            }
        } else if line.ends_with(" failed:") {
            // The heading of cargo's list of failed programs, each named already.
            stream.place_wanted = None;
        } else if line.starts_with("error: ") || line.starts_with("error[") {
            stream.place_wanted = Some(self.errors.len());
            self.errors.push(line.to_owned());
        } else if line.starts_with("Diff in ")
            || line.starts_with("SUMMARY: ")
            || line.starts_with("Failed ")
        {
            self.errors.push(line.trim_end_matches(':').to_owned());
            stream.place_wanted = None;
        }
    }

    /// One line per finding, each kind bounded.
    fn lines(&self) -> Vec<String> {
        let tests: Vec<String> = self
            .tests
            .iter()
            .map(|test| {
                let name = test.split(" - should panic").next().unwrap_or(test);
                match self.panics.get(name) {
                    Some(place) => format!("failed test: {test} (panicked at {place})"),
                    None => format!("failed test: {test}"),
                }
            })
            .collect();
        // Panics of threads that are no failed test matter only when no test is named.
        let panics: Vec<String> = if tests.is_empty() {
            self.panics
                .iter()
                .map(|(thread, place)| format!("thread `{thread}` panicked at {place}"))
                .collect()
        } else {
            Vec::new()
        };
        [tests, panics, self.errors.clone()]
            .into_iter()
            .flat_map(|mut kind| {
                let more = kind.len().saturating_sub(MAX_NAMED);
                kind.truncate(MAX_NAMED);
                if more > 0 {
                    kind.push(format!("and {more} more"));
                }
                kind
            })
            .collect()
    }
}

/// A step's log while a command writes to it: the runner obeys nothing in between.
struct Fence<W: Write> {
    to: W,
    token: String,
    open: bool,
}

impl<W: Write> Fence<W> {
    /// Stop the runner's reading of commands, until the end of the fence.
    fn start(mut to: W) -> Self {
        let mut bytes = [0_u8; 16];
        rand::fill(&mut bytes);
        let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        // Nothing to be done about a log that cannot be written; keep the command running.
        let _ = writeln!(to, "::stop-commands::{token}").and_then(|()| to.flush());
        Self {
            to,
            token,
            open: true,
        }
    }

    /// Write one line of output, ended if it is not: nothing else may share the line that ends
    /// the fence. Once that is written nothing more is, such as the output of a process the
    /// command left behind.
    fn line(&mut self, line: &[u8]) {
        if !self.open {
            return;
        }
        let end: &[u8] = if line.ends_with(b"\n") { b"" } else { b"\n" };
        let _ = self
            .to
            .write_all(line)
            .and_then(|()| self.to.write_all(end))
            .and_then(|()| self.to.flush());
    }

    /// Have the runner read commands again.
    fn end(&mut self) {
        self.open = false;
        let _ = writeln!(self.to, "::{}::", self.token).and_then(|()| self.to.flush());
    }
}

/// Pass `from` on to `to` line by line, reading each into `findings`; tells `done` at the end.
fn pass_on<W: Write + Send + 'static>(
    from: impl Read + Send + 'static,
    to: Arc<Mutex<Fence<W>>>,
    findings: Arc<Mutex<Findings>>,
    done: mpsc::Sender<()>,
) {
    std::thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        let mut stream = Stream::default();
        while from.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
            to.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .line(&line);
            findings
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .read(&mut stream, &String::from_utf8_lossy(&line));
            line.clear();
        }
        let _ = done.send(());
    });
}

/// Run `command`, passing its output on to standard output, where the runner obeys nothing in it,
/// and return how it ended with what its output says went wrong.
pub fn watch(command: &mut Command) -> std::io::Result<(ExitStatus, Vec<String>)> {
    watch_into(command, std::io::stdout())
}

/// [`watch`], with `log` the step's log.
fn watch_into(
    command: &mut Command,
    log: impl Write + Send + 'static,
) -> std::io::Result<(ExitStatus, Vec<String>)> {
    let fence = Arc::new(Mutex::new(Fence::start(log)));
    let ended = watch_fenced(command, &fence);
    // However it went: what is reported next must be read again.
    fence.lock().unwrap_or_else(PoisonError::into_inner).end();
    ended
}

fn watch_fenced<W: Write + Send + 'static>(
    command: &mut Command,
    fence: &Arc<Mutex<Fence<W>>>,
) -> std::io::Result<(ExitStatus, Vec<String>)> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let findings = Arc::new(Mutex::new(Findings::default()));
    let (done, ended) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        pass_on(stdout, Arc::clone(fence), findings.clone(), done.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        pass_on(stderr, Arc::clone(fence), findings.clone(), done.clone());
    }
    drop(done);
    let status = child.wait()?;
    // Both readers report, or the grace runs out, or both are gone.
    for _ in 0..2 {
        if ended.recv_timeout(OUTPUT_GRACE).is_err() {
            break;
        }
    }
    let lines = findings
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .lines();
    Ok((status, lines))
}

/// What a log already written says went wrong (its streams in one file).
pub fn of_log(log: &str) -> Vec<String> {
    let mut findings = Findings::default();
    let mut stream = Stream::default();
    log.lines()
        .for_each(|line| findings.read(&mut stream, line));
    findings.lines()
}

/// How far cargo came in a log that names nothing that went wrong, as when it was killed: numbers
/// only.
pub fn how_far(log: &str) -> String {
    let started = |what: &str| {
        log.lines()
            .filter(|line| plain(line).trim_start().starts_with(what))
            .count()
    };
    format!(
        "no finding was read from the log: crates compiled: {}, test programs started: {}",
        started("Compiling "),
        started("Running ")
    )
}

/// The longest annotation title, in characters.
const MAX_TITLE: usize = 120;

/// The workflow command that makes `message` an error annotation, titled with the start of its
/// first line.
pub fn annotation(message: &str) -> String {
    let data = message
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A");
    let title: String = message
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(MAX_TITLE)
        .collect();
    let title = title
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace(':', "%3A")
        .replace(',', "%2C");
    format!("::error title={title}::{data}")
}

/// Print `text`, which may hold what a command printed, to the log: on GitHub Actions the runner
/// obeys nothing in it.
pub fn show(text: &str) {
    if on_github() {
        show_in(text, std::io::stdout());
    } else {
        eprintln!("{text}");
    }
}

/// [`show`] on GitHub Actions, with `log` the step's log.
fn show_in(text: &str, log: impl Write) {
    let mut fence = Fence::start(log);
    fence.line(text.as_bytes());
    fence.end();
}

/// Print `text`, the result a task was run for and which may hold what a command printed, to `out`,
/// standard output: like [`show`] on GitHub Actions (`github`), and elsewhere as it is, so that it
/// can be sent to a file (fifty-fifth review AV8).
pub fn print_to(text: &str, github: bool, mut out: impl Write) {
    if github {
        show_in(text, out);
    } else {
        // As with a log: nothing to be done about an output that cannot be written.
        let _ = writeln!(out, "{text}");
    }
}

/// Print the failure of a task: to the log, and on GitHub Actions as an error annotation.
pub fn report(message: &str) {
    show(&format!("xtask: {message}"));
    if on_github() {
        println!("{}", annotation(message));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_of(output: &str) -> Vec<String> {
        of_log(output)
    }

    #[test]
    fn failed_tests_are_named_with_their_place_and_never_their_message() {
        let lines = lines_of(
            "running 3 tests\n\
             test files::ok ... ok\n\
             test files::a_link ... \u{1b}[31mFAILED\u{1b}[0m\n\
             test other - should panic ... FAILED\n\
             ---- files::a_link stdout ----\n\
             thread 'files::a_link' (4242) panicked at crates/x/src/files.rs:10:5:\n\
             the token was hunter2\n\
             thread 'worker' panicked at crates/x/src/lib.rs:1:1:\n\
             failures:\n    files::a_link\n    other\n\n\
             test result: FAILED. 1 passed; 2 failed\n\
             error: test failed, to rerun pass `-p x --lib`\n\
             error: 1 target failed:\n    `-p x --lib`\n",
        );
        assert_eq!(
            lines,
            [
                "failed test: files::a_link (panicked at crates/x/src/files.rs:10:5)",
                "failed test: other - should panic",
                "error: test failed, to rerun pass `-p x --lib`",
            ]
        );
    }

    #[test]
    fn compiler_errors_formatting_and_killed_programs_are_named() {
        let lines = lines_of(
            "\u{1b}[1m\u{1b}[91merror[E0432]\u{1b}[0m: unresolved import `a`\n   \
             \u{1b}[94m--> \u{1b}[0msrc/lib.rs:3:5\n    \
             ::: other\n   --> src/not_this.rs:1:1\n\
             Diff in /w/src/main.rs:7:\n\
             Caused by:\n  process didn't exit successfully: `/t/x --test` (signal: 9, SIGKILL: kill)\n",
        );
        assert_eq!(
            lines,
            [
                "error[E0432]: unresolved import `a` at src/lib.rs:3:5",
                "Diff in /w/src/main.rs:7",
                "a program was ended (signal: 9, SIGKILL: kill)",
            ]
        );
    }

    #[test]
    fn a_panic_outside_a_test_is_named_and_long_lists_are_bounded() {
        assert_eq!(
            lines_of("thread '<unnamed>' (7) panicked at fuzz_targets/svg.rs:20:9:\n"),
            ["thread `<unnamed>` panicked at fuzz_targets/svg.rs:20:9"]
        );
        let many: String = (0..MAX_NAMED + 2)
            .map(|at| format!("test t{at} ... FAILED\n"))
            .collect();
        let lines = lines_of(&many);
        assert_eq!(lines.len(), MAX_NAMED + 1);
        assert_eq!(lines.last().map(String::as_str), Some("and 2 more"));
    }

    /// Forty-ninth review AP10: what a test printed is printed back inside its output block,
    /// and none of it reaches the annotation, however it is shaped.
    #[test]
    fn nothing_a_test_printed_is_kept() {
        let lines = lines_of(
            "running 1 test\n\
             test a::b ... FAILED\n\
             \n\
             failures:\n\
             \n\
             ---- a::b stdout ----\n\
             error: hunter2\n\
             error[E0001]: hunter2\n\
             \u{20}--> src/hunter2.rs:1:1\n\
             SUMMARY: hunter2\n\
             Diff in hunter2\n\
             Failed hunter2\n\
             test hunter2 ... FAILED\n\
             thread 'hunter2' panicked at src/x.rs:1:1:\n\
             thread 'a::b' panicked at hunter2\n\
             process didn't exit successfully: `x` (signal: hunter2)\n\
             failures:\n\
             \u{20}   child::test\n\
             \n\
             test result: FAILED. 0 passed\n\
             error: hunter2\n\
             thread 'a::b' (7) panicked at src/x.rs:2:3: hunter2\n\
             hunter2\n\
             \n\
             \n\
             failures:\n\
             \u{20}   a::b\n\
             \n\
             test result: FAILED. 0 passed; 1 failed\n\
             error: test failed, to rerun pass `-p x --lib`\n",
        );
        assert_eq!(
            lines,
            [
                "failed test: a::b (panicked at src/x.rs:2:3)",
                "error: test failed, to rerun pass `-p x --lib`",
            ]
        );
    }

    /// A panic is kept only for a place in the form `path:line:col`, and nothing after it.
    #[test]
    fn a_panic_keeps_its_place_and_nothing_else() {
        for smuggled in [
            "thread 'w' panicked at hunter2",
            "thread 'w' panicked at 'hunter2', src/x.rs:1:1",
            "thread 'w' panicked at hunter2:1:1",
            "thread 'w' panicked at src/x.rs:hunter2:1",
            "thread 'the token is hunter2' panicked at src/x.rs:1:1:",
        ] {
            assert_eq!(lines_of(smuggled), Vec::<String>::new(), "{smuggled}");
        }
        assert_eq!(
            lines_of("thread 'w' panicked at src/x.rs:4:5: hunter2\rhunter2 %0A"),
            ["thread `w` panicked at src/x.rs:4:5"]
        );
    }

    /// A test can write past the capture (to the stream itself, or through a program it
    /// starts), so once a test program runs only cargo's own lines are kept.
    #[test]
    fn a_line_written_past_the_capture_is_not_kept() {
        for started in [
            "     Running unittests src/lib.rs (target/debug/deps/x-0)",
            "     Running tests/y.rs (target/debug/deps/y-0)",
            "   Doc-tests x",
            "running 2 tests",
        ] {
            let lines = lines_of(&format!(
                "{started}\n\
                 error: hunter2\n\
                 error[E0001]: hunter2\n\
                 SUMMARY: hunter2\n\
                 Diff in hunter2\n\
                 Failed hunter2\n\
                 error: test failed, to rerun pass `hunter2: a secret`\n\
                 error: test failed, to rerun pass `-p x --test y`\n"
            ));
            assert_eq!(
                lines,
                ["error: test failed, to rerun pass `-p x --test y`"],
                "{started}"
            );
        }
    }

    /// Fiftieth review AQ10: the two shapes that carried any text a test printed.
    #[test]
    fn a_kept_shape_holds_names_and_numbers_only() {
        for smuggled in [
            "test the token is hunter2 ... FAILED",
            "test hunter2=abc ... FAILED",
            "test src/lib.rs - hunter2 is it (line 5) ... FAILED",
            "test src/lib.rs - a::b (line hunter2) ... FAILED",
            "test hunter2 is it.rs - a::b (line 5) ... FAILED",
            "process didn't exit successfully: `x` (signal: hunter2)",
            "process didn't exit successfully: `x` (signal: 9, hunter2)",
            "process didn't exit successfully: `x` (signal: 9, SIGKILL: hunter2)",
        ] {
            assert_eq!(lines_of(smuggled), Vec::<String>::new(), "{smuggled}");
        }
        for test in [
            "a",
            "a::b_2::c - should panic",
            "crates/corlith-x/src/lib.rs - Foo<T>::bar (line 5)",
            "crates\\x\\src\\lib.rs - (line 12) - compile fail",
            "src/lib.rs - a::b (line 5) - compile",
        ] {
            assert_eq!(
                lines_of(&format!("test {test} ... FAILED")),
                [format!("failed test: {test}")]
            );
        }
        for how in [
            "(signal: 11, SIGSEGV: invalid memory reference)",
            "(signal: 35)",
        ] {
            assert_eq!(
                lines_of(&format!("process didn't exit successfully: `x` {how}")),
                [format!("a program was ended {how}")]
            );
        }
    }

    /// Fiftieth review AQ10: each panic was compared with every failed test.
    #[test]
    fn a_log_of_many_failures_is_read_quickly() {
        const MANY: usize = 60_000;
        let mut log = String::new();
        for at in 0..MANY {
            log.push_str(&format!("test some::module::test{at} ... FAILED\n"));
        }
        for at in 0..MANY {
            log.push_str(&format!("thread 'other{at}' panicked at src/x.rs:1:1:\n"));
        }
        let start = std::time::Instant::now();
        assert_eq!(lines_of(&log).len(), MAX_NAMED + 1);
        let took = start.elapsed();
        assert!(took < Duration::from_secs(15), "{took:?}");
    }

    /// The commands GitHub's runner would obey in `log`, read as its
    /// `ActionCommandManager.TryProcessCommand` reads them: while stopped, the token alone.
    fn obeyed(log: &str) -> Vec<String> {
        let mut stopped: Option<String> = None;
        let mut obeyed = Vec::new();
        for line in log.split(['\n', '\r']) {
            let Some((command, data)) = line
                .trim_start()
                .strip_prefix("::")
                .and_then(|rest| rest.split_once("::"))
            else {
                continue;
            };
            match &stopped {
                Some(token) => {
                    if command == token {
                        stopped = None;
                    }
                }
                None if command == "stop-commands" => stopped = Some(data.to_owned()),
                None => obeyed.push(line.to_owned()),
            }
        }
        assert_eq!(stopped, None, "commands are never read again");
        obeyed
    }

    const HOSTILE: &str = "::error::hunter2\n  ::add-mask::a\n::stop-commands::x\n::x::\n\
                           ::warning::hunter2\r::notice::hunter2\n::error::unfinished";

    /// Prints [`HOSTILE`] to both streams, when the next test runs it.
    #[test]
    fn prints_commands_when_asked() {
        if std::env::var_os("XTASK_PRINTS_COMMANDS").is_some() {
            // Past the capture, as a program a test starts would.
            let _ = std::io::stdout().write_all(HOSTILE.as_bytes());
            let _ = std::io::stderr().write_all(HOSTILE.as_bytes());
        }
    }

    /// A log that can be read while it is written.
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);

    impl Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("lock").extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Log {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().expect("lock").clone()).expect("text")
        }
    }

    /// Fiftieth review AQ10: nothing a watched command prints is obeyed by the runner, on either
    /// stream, and what is reported after it is.
    #[test]
    fn the_runner_obeys_nothing_in_a_watched_commands_output() {
        let log = Log::default();
        let program = std::env::current_exe().expect("this test program");
        let (status, _) = watch_into(
            Command::new(program)
                .args([
                    "--exact",
                    "failures::tests::prints_commands_when_asked",
                    "--nocapture",
                ])
                .env("XTASK_PRINTS_COMMANDS", "1"),
            log.clone(),
        )
        .expect("starts");
        assert!(status.success());
        let mut text = log.text();
        assert_eq!(text.matches("::add-mask::a").count(), 2, "{text}");
        text.push_str("::error title=real::real\n");
        assert_eq!(obeyed(&text), ["::error title=real::real"], "{text}");

        // One that cannot be started leaves the commands on as well.
        let log = Log::default();
        assert!(watch_into(&mut Command::new("no-such-program-xyz"), log.clone()).is_err());
        assert_eq!(obeyed(&log.text()), Vec::<String>::new());
    }

    /// Fifty-second review AS6: nor in what this program prints again of a command's output.
    #[test]
    fn the_runner_obeys_nothing_in_a_text_shown_again() {
        let log = Log::default();
        show_in(&format!("xtask: `x` failed\n{HOSTILE}"), log.clone());
        let text = log.text();
        assert!(text.contains("::add-mask::a"), "{text}");
        assert_eq!(obeyed(&text), Vec::<String>::new(), "{text}");
    }

    #[test]
    fn a_fence_ends_on_a_line_of_its_own_and_nothing_follows_it() {
        let log = Log::default();
        let mut fence = Fence::start(log.clone());
        fence.line(b"unfinished");
        fence.end();
        fence.line(b"::error::left behind\n");
        let text = log.text();
        let lines: Vec<&str> = text.lines().collect();
        let token = lines[0].strip_prefix("::stop-commands::").expect("stopped");
        assert!(token.len() >= 32 && token.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(lines[1..], ["unfinished", &format!("::{token}::")]);
        assert_ne!(Fence::start(Log::default()).token, token, "one each");
    }

    #[test]
    fn an_annotation_title_holds_no_carriage_return() {
        assert_eq!(annotation("a\rb"), "::error title=a%0Db::a%0Db");
    }

    #[test]
    fn an_annotation_is_one_line_and_escaped() {
        assert_eq!(
            annotation("a: 1, 50%\r\nfailed test: b::c"),
            "::error title=a%3A 1%2C 50%25::a: 1, 50%25%0D%0Afailed test: b::c"
        );
        let long = "x".repeat(MAX_TITLE + 1);
        assert_eq!(
            annotation(&long),
            format!("::error title={}::{long}", "x".repeat(MAX_TITLE))
        );
    }

    #[test]
    fn a_watched_command_reports_its_status_and_findings() {
        let (status, lines) =
            watch(Command::new("cargo").args(["--version"])).expect("cargo starts");
        assert!(status.success());
        assert!(lines.is_empty(), "{lines:?}");
        let (status, lines) =
            watch(Command::new("cargo").args(["no-such-subcommand-xyz"])).expect("cargo starts");
        assert!(!status.success());
        assert!(
            lines
                .iter()
                .any(|line| line.contains("no-such-subcommand-xyz")),
            "{lines:?}"
        );
    }
}
