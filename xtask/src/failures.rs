//! **What failed, where a reader without a sign-in can see it.** On GitHub Actions the log of a
//! public repository's job needs a sign-in, but error annotations do not. So there every cargo
//! step's output is read while it is passed on, the names in it that say what went wrong are
//! kept (failed tests and where they panicked, compiler errors, files that are not formatted),
//! and the task's failure is printed as one error annotation holding them.
//!
//! Only names and places in the source are kept, never the text of a panic or of a test's
//! output: a value in one could be something that must not be shown to everybody.

use std::collections::BTreeMap;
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

/// What the output of a cargo command says went wrong.
#[derive(Debug, Default)]
struct Findings {
    /// Failed tests, in the order they were reported.
    tests: Vec<String>,
    /// Where each thread that panicked did so; a test's thread has the test's name.
    panics: BTreeMap<String, String>,
    /// Everything else: compiler errors with their place, test programs that ended early,
    /// files that are not formatted, a sanitiser's summary.
    errors: Vec<String>,
    /// The last error still waits for the line that names its place.
    place_wanted: bool,
}

impl Findings {
    fn read(&mut self, line: &str) {
        let line = plain(line);
        let line = line.trim_end();
        let trimmed = line.trim_start();
        if let Some(test) = line
            .strip_prefix("test ")
            .and_then(|rest| rest.strip_suffix(" ... FAILED"))
        {
            self.tests.push(test.to_owned());
        } else if let Some((thread, place)) = trimmed
            .strip_prefix("thread '")
            .and_then(|rest| rest.split_once("' "))
            .and_then(|(name, rest)| Some((name, rest.split_once("panicked at ")?.1)))
        {
            self.panics
                .entry(thread.to_owned())
                .or_insert_with(|| place.trim_end_matches(':').to_owned());
        } else if self.place_wanted && trimmed.starts_with("--> ") {
            self.place_wanted = false;
            if let Some(error) = self.errors.last_mut() {
                error.push_str(" at ");
                error.push_str(trimmed.trim_start_matches("--> "));
            }
        } else if line.ends_with(" failed:") {
            // The heading of cargo's list of failed programs, each named already.
            self.place_wanted = false;
        } else if line.starts_with("error: ") || line.starts_with("error[") {
            self.errors.push(line.to_owned());
            self.place_wanted = true;
        } else if line.starts_with("Diff in ") || line.starts_with("SUMMARY: ") {
            self.errors.push(line.trim_end_matches(':').to_owned());
            self.place_wanted = false;
        } else if let Some((_, how)) = trimmed
            .strip_prefix("process didn't exit successfully: `")
            .and_then(|rest| rest.rsplit_once("` "))
            && how.contains("signal")
        {
            self.errors.push(format!("a program was ended {how}"));
            self.place_wanted = false;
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

/// Pass `from` on to `to` line by line, reading each into `findings`; tells `done` at the end.
fn pass_on(
    from: impl Read + Send + 'static,
    mut to: impl Write + Send + 'static,
    findings: Arc<Mutex<Findings>>,
    done: mpsc::Sender<()>,
) {
    std::thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        while from.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
            // Nothing to be done about a log that cannot be written; keep the command running.
            let _ = to.write_all(&line).and_then(|()| to.flush());
            findings
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .read(&String::from_utf8_lossy(&line));
            line.clear();
        }
        let _ = done.send(());
    });
}

/// Run `command`, passing its output on, and return how it ended with what its output says went
/// wrong.
pub fn watch(command: &mut Command) -> std::io::Result<(ExitStatus, Vec<String>)> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let findings = Arc::new(Mutex::new(Findings::default()));
    let (done, ended) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        pass_on(stdout, std::io::stdout(), findings.clone(), done.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        pass_on(stderr, std::io::stderr(), findings.clone(), done.clone());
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
        .replace(':', "%3A")
        .replace(',', "%2C");
    format!("::error title={title}::{data}")
}

/// Print the failure of a task: to the log, and on GitHub Actions as an error annotation.
pub fn report(message: &str) {
    eprintln!("xtask: {message}");
    if on_github() {
        println!("{}", annotation(message));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_of(output: &str) -> Vec<String> {
        let mut findings = Findings::default();
        output.lines().for_each(|line| findings.read(line));
        findings.lines()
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
