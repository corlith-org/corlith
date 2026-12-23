//! `cargo xtask package <folder>`: everything that must hold of one plugin, wherever its folder is,
//! and `results.json` in that folder, written from what these runs said and never by hand.
//!
//! Every check runs, also after one failed, so that one run shows all there is to do. A tool that
//! is missing is a failed check, never a skipped one; tests a plugin does not have are "none" in
//! its results. The keys, the archive, the site and its password are made for the run in
//! `target/packages/<id>/`.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Least part of a package's lines its unit tests run.
const COVERAGE: f64 = 90.0;
const WASM: &str = "wasm32-wasip2";

/// What the checks found: tests that passed and failed, by kind, and whatever else is wrong.
#[derive(Debug, Default)]
struct Found {
    passed: u64,
    failed: u64,
    checks: serde_json::Map<String, Value>,
    problems: Vec<String>,
    coverage: Option<f64>,
}

impl Found {
    fn note(&mut self, check: &str, outcome: Result<(u64, u64), String>) {
        let shown = match outcome {
            Ok((passed, failed)) => {
                self.passed += passed;
                self.failed += failed;
                if failed > 0 {
                    self.problems
                        .push(format!("{check}: {failed} tests failed"));
                }
                json!({ "passed": passed, "failed": failed })
            }
            Err(problem) => {
                // A check that could not say how many counts as one.
                self.failed += 1;
                self.problems.push(format!("{check}: {problem}"));
                json!({ "passed": 0, "failed": 1 })
            }
        };
        self.checks.insert(check.to_owned(), shown);
    }

    /// The plugin has no such tests: its results say so.
    fn none(&mut self, check: &str) {
        self.checks.insert(check.to_owned(), json!("none"));
    }

    /// For a check that is no test: right, or one failure.
    fn hold(&mut self, check: &str, outcome: Result<(), String>) {
        match outcome {
            Ok(()) => {
                self.checks.insert(check.to_owned(), json!("ok"));
            }
            Err(problem) => self.note(check, Err(problem)),
        }
    }

    fn results(&self, id: &str, version: &str, digest: &str) -> Value {
        let mut results = json!({
            "package": id,
            "version": version,
            "digest": digest,
            "passed": self.passed,
            "failed": self.failed,
            "checks": self.checks,
        });
        if let Some(coverage) = self.coverage {
            results["coverage"] = json!(coverage);
        }
        results
    }
}

/// How many tests passed and failed, from what cargo's test programs print.
fn rust_tests(output: &str) -> (u64, u64) {
    let number = |line: &str, word: &str| -> u64 {
        let before = line.split(word).next().unwrap_or_default();
        let last = before.split_whitespace().last();
        last.and_then(|n| n.parse().ok()).unwrap_or_default()
    };
    output
        .lines()
        .filter(|line| line.starts_with("test result:"))
        .fold((0, 0), |(passed, failed), line| {
            (
                passed + number(line, " passed"),
                failed + number(line, " failed"),
            )
        })
}

/// The same from Playwright's list: `  6 passed (28.7s)`, `  1 failed`, `  5 did not run`.
fn browser_tests(output: &str) -> (u64, u64) {
    let (mut passed, mut failed) = (0, 0);
    for line in output.lines() {
        let mut words = line.split_whitespace();
        let Some(number) = words.next().and_then(|word| word.parse::<u64>().ok()) else {
            continue;
        };
        match words.next() {
            Some("passed") => passed += number,
            Some("failed" | "flaky" | "did" | "skipped" | "interrupted") => failed += number,
            _ => {}
        }
    }
    (passed, failed)
}

/// The part of the plugin's `src/` that ran, in percent, from `cargo llvm-cov --json`. `folder` is
/// the end of its path, such as `plugins/hours`. Files that hold nothing but tests do not count.
fn covered(report: &Value, folder: &str) -> Option<f64> {
    let part = format!("/{folder}/src/");
    let (mut lines, mut ran) = (0, 0);
    for file in report["data"][0]["files"].as_array()? {
        let name = file["filename"].as_str()?.replace('\\', "/");
        if name.contains(&part) && !name.ends_with("/tests.rs") {
            lines += file["summary"]["lines"]["count"].as_u64()?;
            ran += file["summary"]["lines"]["covered"].as_u64()?;
        }
    }
    (lines > 0).then(|| (ran as f64 * 1_000.0 / lines as f64).floor() / 10.0)
}

/// What of a package its results do not depend on: the results, and texts for people.
const NOT_TESTED: [&str; 3] = ["results.json", "README.md", "page"];

/// The files of `folder` below `root`, by their names from there with `/` between.
fn files(root: &Path, folder: &Path, found: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let below = path.strip_prefix(root).unwrap_or(&path);
        let name = below.to_string_lossy().replace('\\', "/");
        let last = name.rsplit('/').next().unwrap_or_default();
        if last.starts_with('.') || NOT_TESTED.contains(&name.as_str()) {
            continue;
        }
        if path.is_dir() {
            files(root, &path, found)?;
        } else {
            found.push((name, path));
        }
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Of the sources, manifest and tests of the plugin in `folder`, and of what it is built with: the
/// interface, and the crate `kit/` beside it, where its author keeps what several plugins share.
/// The parts have fixed names in it, so results stay good when the folders move.
fn digest(root: &Path, folder: &Path, id: &str) -> Result<String, String> {
    let mut parts = vec![(format!("plugins/{id}"), folder.to_owned())];
    let kit = folder.with_file_name(KIT);
    if kit.is_dir() {
        parts.push((format!("plugins/{KIT}"), kit));
    }
    let interface = "sdk/corlith-plugin-sdk/wit";
    parts.push((interface.to_owned(), root.join(interface)));
    let mut all = Sha256::new();
    for (part, folder) in parts {
        let mut found = Vec::new();
        files(&folder, &folder, &mut found).map_err(|error| format!("{part}: {error}"))?;
        found.sort();
        for (name, path) in found {
            let bytes = fs::read(&path).map_err(|error| format!("{part}/{name}: {error}"))?;
            all.update(format!("{part}/{name}\0{}\n", hex(&Sha256::digest(bytes))));
        }
    }
    Ok(hex(&all.finalize()))
}

/// What is wrong with `results` for a plugin whose digest is `now`.
fn refused(results: &Value, now: &str) -> Option<&'static str> {
    let number = |name: &str| results[name].as_f64();
    if results["digest"] != now {
        Some("its results are of other sources")
    } else if number("failed") != Some(0.0) || number("passed").is_none_or(|n| n < 1.0) {
        Some("not every check passed")
    } else if number("coverage").is_none_or(|percent| percent < COVERAGE) {
        Some("too little of it is covered")
    } else {
        None
    }
}

/// Whether the results of the plugin in `folder` are good and of its sources as they are now.
pub fn still_holds(root: &Path, folder: &Path) -> Result<(), String> {
    let (folder, id, _) = plugin(folder)?;
    let again = |why: &str| {
        let folder = folder.display();
        format!("{id}: {why}. Run `cargo xtask package {folder}`")
    };
    let results: Value = fs::read(folder.join("results.json"))
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .ok_or_else(|| again("there are no results"))?;
    match refused(&results, &digest(root, &folder, &id)?) {
        Some(why) => Err(again(why)),
        None => Ok(()),
    }
}

/// `name = "…"` of a manifest, as far as this needs it.
fn value_of(manifest: &str, name: &str) -> Option<String> {
    manifest.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == name).then(|| value.trim().trim_matches('"').to_owned())
    })
}

/// The plugin in `folder`: the folder's full path, its id and its version.
fn plugin(folder: &Path) -> Result<(PathBuf, String, String), String> {
    let none = || {
        let folder = folder.display();
        format!("there is no plugin in {folder}: a folder with a plugin.toml and a Cargo.toml")
    };
    let folder = std::path::absolute(folder).map_err(|_| none())?;
    let manifest = fs::read_to_string(folder.join("plugin.toml")).map_err(|_| none())?;
    let id = value_of(&manifest, "id").ok_or_else(none)?;
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
    let crate_there = folder.file_name().is_some() && folder.join("Cargo.toml").is_file();
    if id.is_empty() || !id.bytes().all(plain) || !crate_there {
        return Err(none());
    }
    let version = value_of(&manifest, "version").unwrap_or_default();
    Ok((folder, id, version))
}

/// The crate beside a plugin with what several plugins of one author share, if there is one.
const KIT: &str = "kit";

/// What cargo says of a plugin's crate.
#[derive(Debug, PartialEq, Eq)]
struct Guest {
    /// Its workspace, or its own folder without one.
    workspace: PathBuf,
    package: String,
    /// The name of the component's file, without `.wasm`.
    component: String,
    kit: Option<String>,
}

impl Guest {
    /// From `cargo metadata --no-deps`, for the plugin in `folder`.
    fn of(metadata: &Value, folder: &Path) -> Option<Self> {
        let packages = metadata["packages"].as_array()?;
        let at = |folder: &Path| {
            let own = folder.join("Cargo.toml").canonicalize().ok()?;
            packages.iter().find(|package| {
                let path = package["manifest_path"].as_str().map(Path::new);
                path.and_then(|path| path.canonicalize().ok()).as_ref() == Some(&own)
            })
        };
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let package = at(folder)?;
        let library = package["targets"].as_array()?.iter().find(|target| {
            let kinds = target["crate_types"].as_array();
            kinds.is_some_and(|kinds| kinds.iter().any(|kind| kind == "cdylib"))
        })?;
        Some(Self {
            workspace: text(&metadata["workspace_root"])?.into(),
            package: text(&package["name"])?,
            component: text(&library["name"])?.replace('-', "_"),
            kit: at(&folder.with_file_name(KIT)).and_then(|kit| text(&kit["name"])),
        })
    }
}

struct Check<'a> {
    root: &'a Path,
    folder: PathBuf,
    id: String,
    host_tests: Option<PathBuf>,
    guest: Guest,
    scratch: PathBuf,
}

/// A command without what `cargo run` says of xtask itself: with it, build scripts see another
/// surrounding each time and build half the dependencies again.
fn command(program: &str, args: &[&str], dir: &Path) -> Command {
    let mut command = Command::new(super::resolve_program(program, cfg!(windows)));
    command.args(args).current_dir(dir);
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        if name.starts_with("CARGO_PKG_") || name.starts_with("CARGO_MANIFEST_") {
            command.env_remove(name.as_ref());
        }
    }
    command
}

impl Check<'_> {
    /// Cargo in the plugin's own workspace, which builds into its own `target/`.
    fn guest(&self, args: &[&str]) -> Command {
        let mut command = command("cargo", args, &self.guest.workspace);
        command.env("CARGO_TARGET_DIR", self.guest.workspace.join("target"));
        command
    }

    /// The folder the plugin's folder is in, with the settings of its browser tests.
    fn beside(&self) -> &Path {
        self.folder.parent().unwrap_or(&self.folder)
    }

    fn corlith(&self) -> PathBuf {
        let set = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
        let target = self.root.join(set.unwrap_or_else(|| "target".into()));
        let name = format!("corlith{}", std::env::consts::EXE_SUFFIX);
        target.join("debug").join(name)
    }

    /// The first six checks need no browser.
    fn all(&self, found: &mut Found) {
        let package = self.guest.package.as_str();
        let mut fmt = vec!["fmt", "--check", "-p", package];
        if let Some(kit) = &self.guest.kit {
            fmt.extend(["-p", kit]);
        }
        let fmt = self.guest(&fmt);
        found.hold("format", quiet(fmt));
        for target in [&[][..], &["--release", "--target", WASM]] {
            let mut args = vec!["clippy", "-p", package];
            args.extend_from_slice(target);
            args.extend(["--", "-D", "warnings", "-A", "deprecated"]);
            let check = if target.is_empty() {
                "lint"
            } else {
                "lint_wasm"
            };
            found.hold(check, quiet(self.guest(&args)));
        }
        let build = ["build", "--release", "--target", WASM, "-p", package];
        found.hold("build", quiet(self.guest(&build)));
        self.unit_tests(found);
        self.host(found);
        let cli = ["build", "-p", "corlith-cli"];
        let packed = quiet(command("cargo", &cli, self.root)).and_then(|()| self.pack());
        let ready = packed.is_ok();
        found.hold("verify", packed);
        if !self.folder.join("journey.spec.ts").is_file() {
            found.none("journey");
            return;
        }
        found.note(
            "journey",
            if ready {
                self.journey()
            } else {
                Err("needs the package, which could not be made".to_owned())
            },
        );
    }

    /// The plugin's tests in the real host, which a crate that knows Corlith's own crates runs.
    fn host(&self, found: &mut Found) {
        let run = match &self.host_tests {
            Some(folder) => {
                let test = ["test", "--test", &self.id];
                counted(command("cargo", &test, folder), rust_tests)
            }
            None if self.folder.join("tests/host.rs").is_file() => {
                Err("name the crate that runs tests/host.rs: `--host-tests <folder>`".to_owned())
            }
            None => return found.none("host_tests"),
        };
        found.note("host_tests", run);
    }

    /// The plugin's unit tests, and how much of it they run.
    fn unit_tests(&self, found: &mut Found) {
        let there = self.guest(&["llvm-cov", "--version"]).output();
        if !there.is_ok_and(|output| output.status.success()) {
            found.note(
                "unit_tests",
                counted(self.guest(&["test", "-p", &self.guest.package]), rust_tests),
            );
            found.hold(
                "coverage",
                Err(
                    "cargo-llvm-cov is missing, so nothing was measured: `cargo install \
                     cargo-llvm-cov` and `rustup component add llvm-tools`"
                        .to_owned(),
                ),
            );
            return;
        }
        let report = self.scratch.join("coverage.json");
        let _ = fs::remove_file(&report);
        let path = report.to_string_lossy().into_owned();
        let args = [
            "llvm-cov",
            "-p",
            &self.guest.package,
            "--json",
            "--summary-only",
            "--output-path",
            &path,
        ];
        found.note("unit_tests", counted(self.guest(&args), rust_tests));
        let name = |path: &Path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        };
        let folder = [name(self.beside()), name(&self.folder)];
        let folder = folder.into_iter().flatten().collect::<Vec<_>>().join("/");
        let measured = fs::read(&report)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .and_then(|report| covered(&report, &folder));
        found.coverage = measured;
        found.hold(
            "coverage",
            match measured {
                Some(percent) if percent >= COVERAGE => Ok(()),
                Some(percent) => Err(format!("{percent}% of the lines; {COVERAGE}% are needed")),
                None => Err("nothing was measured".to_owned()),
            },
        );
    }

    fn archive(&self) -> PathBuf {
        self.scratch.join(format!("{}.tar.gz", self.id))
    }

    fn cli(&self, args: &[&str]) -> Command {
        let mut command = Command::new(self.corlith());
        command.args(args).current_dir(self.root);
        command
    }

    /// Sign the package with a key of this run and have it verified.
    fn pack(&self) -> Result<(), String> {
        let text = |path: PathBuf| path.to_string_lossy().into_owned();
        let (keys, archive) = (text(self.scratch.join("keys")), text(self.archive()));
        let source = text(self.folder.clone());
        let wasm = format!("target/{WASM}/release/{}.wasm", self.guest.component);
        let component = text(self.guest.workspace.join(wasm));
        let (key, public) = (
            format!("{keys}/signing.key"),
            format!("@{keys}/signing.pub"),
        );
        quiet(self.cli(&["plugin", "keygen", "--out", &keys, "--keep-existing"]))?;
        quiet(self.cli(&[
            "plugin",
            "pack",
            &source,
            "--component",
            &component,
            "--key",
            &key,
            "--out",
            &archive,
        ]))?;
        quiet(self.cli(&["plugin", "verify", &archive, "--trust", &public]))
    }

    /// The journey in a browser, on a new site with nothing but this plugin. Its Playwright is the
    /// one of `frontend/`, for which a link is made beside the plugin.
    fn journey(&self) -> Result<(u64, u64), String> {
        let frontend = self.root.join("frontend");
        if !frontend.join("node_modules").is_dir() {
            return Err("run `npm ci` in frontend/ first".to_owned());
        }
        let beside = self.beside();
        if !beside.join("playwright.config.ts").is_file() {
            let beside = beside.display();
            return Err(format!("needs a playwright.config.ts in {beside}"));
        }
        link(&frontend.join("node_modules"), &beside.join("node_modules"))?;
        quiet(command("npm", &["run", "build"], &frontend))?;
        let site = Site::start(self)?;
        let journey = self.folder.join("journey.spec.ts");
        let journey = journey.strip_prefix(beside).unwrap_or(&journey);
        let mut run = command(
            "node",
            &["node_modules/@playwright/test/cli.js", "test"],
            beside,
        );
        run.arg(journey.to_string_lossy().replace('\\', "/"))
            .env("E2E_BASE_URL", &site.address)
            .env("E2E_ADMIN_PASSWORD", &site.password);
        counted(run, browser_tests)
    }
}

/// Make `there` lead to `here`, unless it is there already.
fn link(here: &Path, there: &Path) -> Result<(), String> {
    if there.exists() {
        return Ok(());
    }
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(here, there);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_dir(here, there);
    made.map_err(|error| format!("{}: {error}", there.display()))
}

/// Run `command` to its end with its output shown.
fn quiet(mut command: Command) -> Result<(), String> {
    eprintln!("\n==> {}", rendered(&command));
    let status = command.status().map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`{}` failed with {status}", rendered(&command)))
    }
}

fn rendered(command: &Command) -> String {
    let words = std::iter::once(command.get_program()).chain(command.get_args());
    words
        .map(|word| word.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Run tests and count them from what they print, which is shown as it comes.
fn counted(mut command: Command, count: fn(&str) -> (u64, u64)) -> Result<(u64, u64), String> {
    let shown = rendered(&command);
    eprintln!("\n==> {shown}");
    let mut child = command
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut said = String::new();
    if let Some(output) = child.stdout.take() {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            println!("{line}");
            said.push_str(&line);
            said.push('\n');
        }
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    match count(&said) {
        (_, 0) if !status.success() => Err(format!("`{shown}` failed with {status}")),
        (0, 0) => Err(format!("`{shown}` ran no tests")),
        numbers => Ok(numbers),
    }
}

/// A site of this run: its own database, folders and ports. It ends with the value.
struct Site {
    address: String,
    password: String,
    running: Vec<Child>,
}

impl Drop for Site {
    fn drop(&mut self) {
        for child in &mut self.running {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// A port nobody listens on now.
fn free_port() -> Result<u16, String> {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .map_err(|error| error.to_string())
}

impl Site {
    fn start(check: &Check<'_>) -> Result<Self, String> {
        let folder = check.scratch.join("site");
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        let (web, render) = (free_port()?, free_port()?);
        let address = format!("http://127.0.0.1:{web}");
        let password = super::e2e_ledger_key().to_owned();
        let trusted = fs::read_to_string(check.scratch.join("keys/trusted-keys.env"))
            .map_err(|error| error.to_string())?;
        let trusted = value_of(&trusted, "CORLITH_PLUGINS__TRUSTED_KEYS")
            .ok_or("the key of this run is not there")?;
        let path = |name: &str| folder.join(name).to_string_lossy().into_owned();
        let settings = [
            (
                "CORLITH_DATABASE__URL",
                format!("sqlite://{}", path("corlith.db")),
            ),
            ("CORLITH_PLUGINS__DIR", path("plugins")),
            ("CORLITH_PLUGINS__TRUSTED_KEYS", trusted),
            ("CORLITH_STORAGE__FILES_DIR", path("files")),
            ("CORLITH_HTTP__BIND", format!("127.0.0.1:{web}")),
            ("CORLITH_APP__BASE_URL", address.clone()),
            ("CORLITH_SSR__ENABLED", "true".to_owned()),
            ("CORLITH_SSR__URL", format!("http://127.0.0.1:{render}")),
            // A debug build needs more than the usual stack.
            ("RUST_MIN_STACK", "33554432".to_owned()),
        ];
        let cli = |args: &[&str]| {
            let mut command = check.cli(args);
            command.envs(settings.iter().map(|(name, value)| (*name, value)));
            command
        };
        quiet(cli(&["migrate"]))?;
        let user = [
            "user",
            "create",
            "admin",
            "admin@example.org",
            "--role",
            "administrator",
            "--password-stdin",
        ];
        let mut user = cli(&user)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|error| error.to_string())?;
        if let Some(mut input) = user.stdin.take() {
            writeln!(input, "{password}").map_err(|error| error.to_string())?;
        }
        if !user.wait().is_ok_and(|status| status.success()) {
            return Err("the account could not be made".to_owned());
        }
        let archive = check.archive().to_string_lossy().into_owned();
        quiet(cli(&["plugin", "install", &archive]))?;
        let review = cli(&["plugin", "review", &check.id])
            .output()
            .map_err(|error| error.to_string())?;
        let review = String::from_utf8_lossy(&review.stdout).into_owned();
        let reviewed = review
            .split("--reviewed ")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .ok_or("`plugin review` named no digest")?;
        quiet(cli(&[
            "plugin",
            "enable",
            &check.id,
            "--grant-all-requested",
            "--reviewed",
            reviewed,
        ]))?;

        let mut site = Self {
            address,
            password,
            running: Vec::new(),
        };
        let log =
            |name: &str| fs::File::create(folder.join(name)).map_err(|error| error.to_string());
        let mut renderer = command(
            "node",
            &["../public/ssr/ssr.js"],
            &check.root.join("frontend"),
        );
        renderer.env("SSR_PORT", render.to_string());
        for (mut command, name) in [(renderer, "render.log"), (cli(&["serve"]), "site.log")] {
            command
                .stdout(log(name)?)
                .stderr(log(&format!("errors-{name}"))?);
            site.running
                .push(command.spawn().map_err(|error| error.to_string())?);
        }
        let begun = Instant::now();
        while std::net::TcpStream::connect(("127.0.0.1", web)).is_err() {
            if begun.elapsed() > Duration::from_secs(120) {
                return Err(format!("the site did not start: see {}", folder.display()));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Ok(site)
    }
}

pub fn package(root: &Path, folder: &Path, host_tests: Option<&Path>) -> Result<(), String> {
    let (folder, id, version) = plugin(folder)?;
    let host_tests = host_tests
        .map(std::path::absolute)
        .transpose()
        .map_err(|error| format!("--host-tests: {error}"))?;
    let metadata = command(
        "cargo",
        &["metadata", "--no-deps", "--format-version", "1"],
        &folder,
    )
    .stderr(Stdio::inherit())
    .output()
    .map_err(|error| error.to_string())?;
    let guest = serde_json::from_slice(&metadata.stdout)
        .ok()
        .and_then(|metadata| Guest::of(&metadata, &folder))
        .ok_or("its Cargo.toml has no library of the crate type `cdylib`")?;
    let scratch = root.join("target/packages").join(&id);
    fs::create_dir_all(&scratch).map_err(|error| error.to_string())?;
    let mut found = Found::default();
    let before = digest(root, &folder, &id)?;
    let check = Check {
        root,
        folder: folder.clone(),
        id: id.clone(),
        host_tests,
        guest,
        scratch,
    };
    check.all(&mut found);
    let digest = digest(root, &folder, &id)?;
    // Otherwise some checks saw other sources than the results name.
    found.hold(
        "unchanged",
        if before == digest {
            Ok(())
        } else {
            Err("the sources were changed while the checks ran: run them again".to_owned())
        },
    );
    let results = folder.join("results.json");
    let text = serde_json::to_string_pretty(&found.results(&id, &version, &digest))
        .map_err(|error| error.to_string())?;
    fs::write(&results, text + "\n").map_err(|error| error.to_string())?;
    eprintln!(
        "\n{id}: {} passed, {} failed, coverage {}; written to {}",
        found.passed,
        found.failed,
        found
            .coverage
            .map_or("not measured".to_owned(), |percent| format!("{percent}%")),
        results.display(),
    );
    if found.problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{id} is not done:\n  {}",
            found.problems.join("\n  ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_are_counted_from_what_the_programs_print() {
        let cargo = "running 2 tests\ntest a ... ok\ntest result: ok. 97 passed; 0 failed; 0 ignored\n\
                     test result: FAILED. 10 passed; 1 failed; 0 ignored\n";
        assert_eq!(rust_tests(cargo), (107, 1));
        assert_eq!(rust_tests("error: could not compile"), (0, 0));
        let browser = "  ✓  1 [chromium] › a (2s)\n  1 failed\n    [chromium] › b\n  4 did not run\n  6 passed (28.7s)\n";
        assert_eq!(browser_tests(browser), (6, 5));
    }

    #[test]
    fn coverage_is_of_the_packages_own_lines() {
        let file = |name: &str, count: u64, covered: u64| json!({ "filename": name, "summary": { "lines": { "count": count, "covered": covered } } });
        let report = json!({ "data": [{ "files": [
            file("/x/plugins/forms/src/lib.rs", 100, 90),
            file("/x/plugins/forms/src/work/tests.rs", 1000, 1000),
            file("/x/plugins/kit/src/csv.rs", 100, 0),
            file("C:\\x\\plugins\\forms\\src\\mails.rs", 100, 89),
        ]}]});
        assert_eq!(covered(&report, "plugins/forms"), Some(89.5));
        assert_eq!(covered(&report, "plugins/other"), None);
        assert_eq!(covered(&json!({}), "plugins/forms"), None);
    }

    /// Nothing that went wrong, or was not there to run, looks like success.
    #[test]
    fn whatever_is_wrong_is_in_the_results() {
        let mut found = Found::default();
        found.note("unit_tests", Ok((5, 0)));
        found.hold("format", Ok(()));
        let good = found.results("forms", "1.0.0", "d");
        assert_eq!((&good["passed"], &good["failed"]), (&json!(5), &json!(0)));
        assert!(good.get("coverage").is_none(), "not measured, not said");
        found.hold("coverage", Err("missing".into()));
        found.note("journey", Err("no browser".into()));
        found.note("host_tests", Ok((3, 2)));
        let bad = found.results("forms", "1.0.0", "d");
        assert_eq!((&bad["passed"], &bad["failed"]), (&json!(8), &json!(4)));
        assert_eq!(found.problems.len(), 3);
        found.none("journey");
        assert_eq!(
            found.results("forms", "1.0.0", "d")["checks"]["journey"],
            "none"
        );
    }

    #[test]
    fn results_hold_for_the_sources_they_name_and_no_others() {
        let root = std::env::temp_dir().join(format!("corlith-digest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in ["a/src", "a/page", "kit", "../sdk/corlith-plugin-sdk/wit"] {
            fs::create_dir_all(root.join("plugins").join(folder)).expect("a folder");
        }
        let a = root.join("plugins/a");
        let write = |name: &str, text: &str| {
            fs::write(root.join("plugins/a").join(name), text).expect("written");
        };
        let interface = "../../sdk/corlith-plugin-sdk/wit/plugin.wit";
        write("../kit/lib.rs", "");
        write(interface, "");
        write("plugin.toml", "id = \"a\"\n");
        write("src/lib.rs", "é\n");
        let first = digest(&root, &a, "a").expect("a digest");
        // Kept as it is: results that plugins have already name such digests.
        assert_eq!(
            first,
            "0c449f725e8971bd1b1fd494312a03c25b7eea4c32d2ec15c446406c2337c14b"
        );
        for name in ["results.json", "README.md", "page/a.md", ".DS_Store"] {
            write(name, "x");
            assert_eq!(digest(&root, &a, "a").expect("a digest"), first, "{name}");
        }
        let good = json!({ "digest": first, "passed": 3, "failed": 0, "coverage": 90.0 });
        assert_eq!(refused(&good, &first), None);
        for (name, value) in [
            ("digest", Value::Null),
            ("passed", json!(0)),
            ("failed", json!(1)),
            ("failed", Value::Null),
            ("coverage", json!(89.9)),
            ("coverage", Value::Null),
        ] {
            let mut bad = good.clone();
            bad[name] = value;
            assert!(refused(&bad, &first).is_some(), "{bad}");
        }
        for (name, text) in [
            ("src/lib.rs", "e\n"),
            ("tests.rs", ""),
            ("plugin.toml", ""),
            ("../kit/lib.rs", "x"),
            (interface, "x"),
        ] {
            let before = digest(&root, &a, "a").expect("a digest");
            write(name, text);
            let now = digest(&root, &a, "a").expect("a digest");
            assert_ne!(now, before, "{name}");
            assert!(refused(&good, &now).is_some());
        }
        // Without a kit, and wherever the folder is.
        let before = digest(&root, &a, "a").expect("a digest");
        fs::create_dir_all(root.join("elsewhere")).expect("a folder");
        fs::rename(&a, root.join("elsewhere/b")).expect("moved");
        let moved = digest(&root, &root.join("elsewhere/b"), "a").expect("a digest");
        assert_ne!(moved, before, "the kit is not beside it");
        fs::rename(root.join("plugins/kit"), root.join("elsewhere/kit")).expect("moved");
        let moved = digest(&root, &root.join("elsewhere/b"), "a").expect("a digest");
        assert_eq!(moved, before);
        fs::remove_dir_all(&root).expect("removed");
    }

    #[test]
    fn a_plugin_is_a_folder_with_a_manifest_and_a_crate_anywhere() {
        let root = super::super::repo_root();
        for folder in ["", "nobody", "examples/plugins", "crates/corlith-core"] {
            let folder = root.join(folder);
            assert!(package(&root, &folder, None).is_err(), "{folder:?}");
            assert!(still_holds(&root, &folder).is_err(), "{folder:?}");
        }
        let folder = root.join("examples/plugins/hello");
        let (folder, id, version) = plugin(&folder).expect("a plugin");
        assert_eq!(id, "hello");
        assert!(!version.is_empty());

        let shown = |folder: &Path| folder.join("Cargo.toml").to_string_lossy().into_owned();
        let library = json!([{ "name": "say-hello", "crate_types": ["cdylib", "rlib"] }]);
        let mut metadata = json!({ "workspace_root": "/w", "packages": [
            { "name": "xtask", "manifest_path": shown(&root.join("xtask")), "targets": [] },
            { "name": "say-hello", "manifest_path": shown(&folder), "targets": library },
        ]});
        let expected = Guest {
            workspace: "/w".into(),
            package: "say-hello".into(),
            component: "say_hello".into(),
            kit: None,
        };
        assert_eq!(Guest::of(&metadata, &folder), Some(expected));
        metadata["packages"][1]["targets"][0]["crate_types"] = json!(["lib"]);
        assert_eq!(Guest::of(&metadata, &folder), None);
    }

    #[test]
    fn a_manifest_is_read_as_far_as_needed() {
        assert_eq!(
            value_of("id = \"a\"\nversion = \"1.2.0\"\n", "version").as_deref(),
            Some("1.2.0")
        );
    }
}
