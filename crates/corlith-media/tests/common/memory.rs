//! Measuring memory at the allocator, not by trusting the decoders' own limits.
//!
//! A test binary that uses this declares the counting allocator itself:
//!
//! ```ignore
//! #[global_allocator]
//! static ALLOCATOR: Cap<System> = Cap::new(System, usize::MAX);
//! ```
//!
//! The allocator's peak is process-wide, so every measured case runs alone in a child
//! process: the parent test re-runs its own binary with one test selected (`--exact`) and
//! [`CASE`] set, the child runs the case under a hard allocation ceiling and prints its
//! peak, and the parent asserts on that peak and on the wall-clock time it took. A case
//! that exceeds the ceiling aborts the child (an allocation failure), which the parent
//! reports as a failure too.

use std::alloc::System;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cap::Cap;

/// Set in a child process to the case it must run.
pub const CASE: &str = "CORLITH_MEMORY_CASE";

/// Hard ceiling in a child: far above every budget the tests assert, far below what would
/// trouble the machine.
pub const CEILING: usize = 1536 * 1024 * 1024;

/// The case this process must run, if it is a measuring child.
pub fn child_case() -> Option<String> {
    std::env::var(CASE).ok()
}

/// Start measuring in a child: arm the ceiling, return the bytes allocated so far.
pub fn start(allocator: &Cap<System>) -> usize {
    // The message catalogue loads on its first use (a refusal says why in words): a one-time
    // cost of the process, not of the case measured.
    drop(corlith_core::Text::from(corlith_core::msg!(
        "media-too-slow"
    )));
    let base = allocator.allocated();
    allocator
        .set_limit(base + CEILING)
        .expect("the ceiling is above what is allocated");
    base
}

/// The peak allocated since [`start`] returned `base`.
pub fn peak_since(allocator: &Cap<System>, base: usize) -> usize {
    allocator.max_allocated().saturating_sub(base)
}

/// Print the measurement for the parent.
pub fn report(peak: usize, outcome: &str) {
    println!("@@memory peak={peak} outcome={outcome}@@");
}

/// What a child reported.
#[derive(Debug)]
pub struct Measured {
    /// Peak bytes allocated above the starting point.
    pub peak: usize,
    /// The case's own summary (e.g. `accepted:1` or `refused:<message>`).
    pub outcome: String,
    pub elapsed: Duration,
}

/// Run test `test` of this binary in a child process with [`CASE`] = `case`; fail if it
/// crashes, reports nothing, or runs longer than `timeout` (then it is killed).
pub fn measure(test: &str, case: &str, timeout: Duration) -> Measured {
    let exe = std::env::current_exe().expect("the test binary");
    let started = Instant::now();
    let mut child = Command::new(exe)
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(CASE, case)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the child starts");
    loop {
        if child.try_wait().expect("child status").is_some() {
            break;
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            panic!("case {case}: still running after {timeout:?} (killed): unbounded CPU");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let elapsed = started.elapsed();
    let mut stdout = String::new();
    let mut stderr = String::new();
    child
        .stdout
        .take()
        .expect("piped")
        .read_to_string(&mut stdout)
        .expect("child output");
    child
        .stderr
        .take()
        .expect("piped")
        .read_to_string(&mut stderr)
        .expect("child errors");
    let line = stdout
        .lines()
        .find_map(|line| {
            line.split_once("@@memory ")
                .and_then(|(_, rest)| rest.strip_suffix("@@"))
        })
        .unwrap_or_else(|| {
            panic!(
                "case {case}: the child reported nothing (crashed or exceeded the \
                 {CEILING}-byte ceiling)\nstdout:\n{stdout}\nstderr:\n{stderr}"
            )
        });
    let (peak, outcome) = line
        .strip_prefix("peak=")
        .and_then(|rest| rest.split_once(" outcome="))
        .expect("a measurement line");
    Measured {
        peak: peak.parse().expect("a byte count"),
        outcome: outcome.to_owned(),
        elapsed,
    }
}

pub const MIB: usize = 1024 * 1024;
