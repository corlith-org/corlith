//! Developer automation, run as `cargo xtask <command>`.
//!
//! Every command is a list of [`Step`]s executed in order, so adding a check to `test` or
//! `ci` is a one-line change and each tool invocation is spelled exactly once.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use clap::{Parser, Subcommand, ValueEnum};

mod bench;
mod failures;
mod package;
mod release;

#[derive(Debug, Parser)]
#[command(about = "Corlith developer tasks")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Debug, Subcommand)]
enum Task {
    /// Start the development services (Postgres).
    Up,
    /// Stop the development services.
    Down,
    /// Build the example guest plugins for wasm32-wasip2.
    Plugins,
    /// Build the guests and package `hello` as target/plugins/hello.tar.gz, signed with the
    /// dev key in target/plugins/dev-key/ (generated if absent), using the `corlith` CLI.
    PackagePlugins,
    /// Run the application image with the development database (http://localhost:8000).
    Dev,
    /// Format check and lints for Rust and the frontend.
    Lint,
    /// Run every Rust test suite.
    TestRust,
    /// Run the multi-database suites (db, auth, http) against one database backend, or
    /// against all four in turn (compiled once). CI runs one job per backend.
    TestDb {
        /// The backend; all four when omitted.
        backend: Option<DbBackend>,
    },
    /// Run the frontend unit tests (after writing the English catalogues they use).
    TestFrontend,
    /// Write the browser's English catalogues the frontend's unit tests format with
    /// (`frontend/src/test/catalogues/`), compiled from `crates/corlith-i18n/catalogues`.
    /// The `corlith-i18n` tests fail while the written files are stale.
    Catalogues,
    /// Run the browser end-to-end tests against the full Docker stack, which is torn down
    /// afterwards even when a step fails: Postgres (compose.e2e.yaml) or the single-container
    /// SQLite install (compose.e2e.sqlite.yaml).
    E2e {
        /// The database the stack runs on.
        #[arg(long, value_enum, default_value_t = E2eDb::Postgres)]
        db: E2eDb,
    },
    /// Run everything CI runs, in CI order: `checks`, then the browser tests.
    Ci,
    /// Everything of `ci` but the browser tests, which CI runs in jobs of their own.
    Checks,
    /// Say what a test run's log reports as failed, as `cargo xtask` steps do (on GitHub
    /// Actions, as an error annotation), for a step that runs cargo itself.
    AnnotateLog {
        /// The annotation's title.
        title: String,
        /// The log: the run's output, both streams.
        log: PathBuf,
    },
    /// Check that the release binary's dependency graph enables no test-only feature of any
    /// workspace crate (`testing`, `observe`, `statement-count`): the operator's testing key and
    /// the other test constructors cannot be in a binary built as the release builds it
    /// (`cargo build --release -p corlith-cli`; thirty-eighth review AE9). Build release
    /// artifacts with that invocation alone: one that also builds test targets unifies their
    /// features into the binary.
    ReleaseFeatures,
    /// Check that the public keys a release needs are filled in
    /// (`crates/corlith-core/src/official.rs`): the catalogue's key in use, its reserve and the
    /// publisher's. Compiles that crate as a release is compiled (`CORLITH_RELEASE=1`), which
    /// fails and says what is missing. Not a part of `ci`: a build that is no release needs none.
    ReleaseKeys,
    /// Whether a version may be released (docs/RELEASING.md): it, the workspace's version and
    /// a dated entry in CHANGELOG.md agree.
    ReleaseCheck {
        /// The version, or its tag (`v1.2.3`).
        version: String,
        /// Write the changelog's entry to this file, for the text of the release.
        #[arg(long, value_name = "FILE")]
        notes: Option<PathBuf>,
    },
    /// Build the release archive for the system this runs on, with its licence list and
    /// software bill of materials, into `<target>/dist/`, as the release workflow does: the
    /// frontend (`npm ci`, `npm run build`), then the program, which needs the release keys
    /// (`release-keys`).
    Dist,
    /// Rust coverage report (requires `cargo install cargo-llvm-cov`).
    Coverage,
    /// Dependency audits: `cargo deny check` on every Rust workspace (requires
    /// `cargo install cargo-deny --locked`) and `npm audit` of the frontend's production
    /// dependencies (high severity fails); the full npm tree is reported, not enforced.
    Audit,
    /// Whether every `Cargo.lock` outside the main workspace (the fuzz targets, the example
    /// plugins) is up to date with its manifests. cargo goes to the network only for crates this
    /// machine has not got; nothing is written.
    Locks,
    /// What a first visit downloads, and the server-side render time, of the default theme's home
    /// and item pages and of pages of the administration: builds the frontend, runs
    /// `xtask/perf/measure.mjs` against the built render service and fails when a page is larger
    /// than `xtask/perf/budget.toml` allows. Needs Node and the frontend's `node_modules`
    /// (`npm ci`).
    Perf,
    /// What each kind of request costs on a site of fixed size: statements sent to the database,
    /// bytes, time. Fails when statements or bytes are more than `xtask/perf/budget.toml` allows;
    /// a time never fails.
    Bench {
        /// The database the site is on.
        #[arg(default_value = "sqlite")]
        database: DbBackend,
    },
    /// Check and pack one plugin, wherever its folder is (docs/plugins/authoring.md, "Checking a
    /// plugin"): format, lints, unit tests with coverage, the component, its signature and, where
    /// it has them, its tests in the real host and its journey in a browser. Writes
    /// `results.json` into the folder.
    Package {
        /// The plugin's folder, with its `plugin.toml` and `Cargo.toml`.
        folder: PathBuf,
        /// The folder of the crate that runs the plugin's `tests/host.rs` in the real host, as
        /// its test named like the plugin.
        #[arg(long, value_name = "FOLDER")]
        host_tests: Option<PathBuf>,
        /// Run nothing: only say whether results.json is good and of the sources as they are.
        #[arg(long)]
        results: bool,
    },
    /// Fuzz the untrusted-input parsers of the plugin, media, text, design and import crates with cargo-fuzz
    /// (nightly toolchain, `cargo install cargo-fuzz`). libFuzzer runs on Linux and macOS
    /// only; elsewhere this explains why and only checks that the targets compile.
    Fuzz {
        /// One target (plugin: `manifest`, `unpack`, `signature`, `archive`; media: `sniff`,
        /// `svg`, `image_metadata`; text: `render`, `sanitise`; design: `design_document`;
        /// import: `wordpress_export`); all when omitted.
        target: Option<String>,
        /// Seconds per target.
        #[arg(long, default_value_t = 60)]
        seconds: u64,
    },
}

/// The databases the browser end-to-end suite runs against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum E2eDb {
    /// compose.e2e.yaml: the application with a Postgres service.
    Postgres,
    /// compose.e2e.sqlite.yaml: one application container, its SQLite file on a volume.
    Sqlite,
}

/// The database backends the db crate is tested against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum DbBackend {
    Postgres,
    Mysql,
    Mariadb,
    Sqlite,
}

/// One external command, relative to the repository root, with extra environment.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Step {
    dir: &'static str,
    program: &'static str,
    args: &'static [&'static str],
    env: &'static [(&'static str, &'static str)],
}

const fn step(dir: &'static str, program: &'static str, args: &'static [&'static str]) -> Step {
    Step {
        dir,
        program,
        args,
        env: &[],
    }
}

const FRONTEND: &str = "frontend";

/// Writes the frontend's test catalogues (`cargo xtask catalogues`).
const CATALOGUES: Step = Step {
    dir: ".",
    program: "cargo",
    args: &["test", "-p", "corlith-i18n", "--test", "client_catalogues"],
    env: &[("CORLITH_WRITE_CATALOGUES", "1")],
};
/// Fails while a release has no keys to come with (`cargo xtask release-keys`).
const RELEASE_KEYS: Step = Step {
    dir: ".",
    program: "cargo",
    args: &["check", "-p", "corlith-core"],
    env: &[("CORLITH_RELEASE", "1")],
};
/// The program of a release: [`RELEASE_BUILD`], with the release keys required and, where each
/// setting applies, a program that needs no C runtime installed on Windows and runs on macOS 13
/// and later.
const DIST_BUILD: Step = Step {
    env: &[
        ("CORLITH_RELEASE", "1"),
        (
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS",
            "-Ctarget-feature=+crt-static",
        ),
        ("MACOSX_DEPLOYMENT_TARGET", "13.0"),
    ],
    ..RELEASE_BUILD
};
const GUESTS: &str = "examples/plugins";

// `objectstore` serves the media crate's S3 tests and `mail` the mail crate's SMTP tests
// ([`TEST_SMTP`]); every Rust test run starts them with the database.
const UP: Step = step(
    ".",
    "docker",
    &["compose", "up", "-d", "--wait", "db", "objectstore", "mail"],
);
// The db crate's legacy Postgres tests always need `db`, whatever the backend under test.
const UP_MYSQL: Step = step(
    ".",
    "docker",
    &[
        "compose",
        "up",
        "-d",
        "--wait",
        "db",
        "objectstore",
        "mysql",
    ],
);
const UP_MARIADB: Step = step(
    ".",
    "docker",
    &[
        "compose",
        "up",
        "-d",
        "--wait",
        "db",
        "objectstore",
        "mariadb",
    ],
);
const UP_ALL_DATABASES: Step = step(
    ".",
    "docker",
    &[
        "compose",
        "up",
        "-d",
        "--wait",
        "db",
        "objectstore",
        "mysql",
        "mariadb",
    ],
);
/// The image drafts of the assistant are compiled in (`corlith_kernel::assistant::DEFAULT_IMAGE`,
/// from docker/dev.Dockerfile). The kernel's and the command line's tests build in it and
/// refuse a stale one, so every run of them builds it first (from Docker's cache when nothing
/// it is made of changed).
const SANDBOX_IMAGE: Step = step(
    ".",
    "docker",
    &["compose", "--profile", "tools", "build", "workspace"],
);
/// An image with a shell that is *not* the build sandbox, which the command line's tests show is
/// refused: a pinned base (docker/shell.Dockerfile) under the name the tests use, which is a name
/// of this project's own. The base's public name would be bound to this copy of it on the
/// machine, and a plain `cargo test` would fetch whatever that name stands for (fiftieth review
/// AQ11); no registry serves this one, so there a test that needs it fails. Building it
/// fetches the base only where it is missing.
const OTHER_IMAGE: Step = step(
    ".",
    "docker",
    &[
        "build",
        "--tag",
        "corlith-test-shell:latest",
        "--file",
        "docker/shell.Dockerfile",
        "docker",
    ],
);
/// `TEST_DATABASE_URL` per backend: the compose services (see compose.yaml).
const POSTGRES_URL: &str = "postgres://corlith:corlith@127.0.0.1:54329/corlith";
const MYSQL_URL: &str = "mysql://root:corlith@127.0.0.1:33069/corlith";
const MARIADB_URL: &str = "mysql://root:corlith@127.0.0.1:33079/corlith";
const SQLITE_URL: &str = "sqlite:";
/// Crates without database tests, left out of the per-backend runs (they run once, in
/// `cargo xtask ci`). `every_database_test_runs_on_every_backend` fails if one of them
/// gains a database test (the `corlith_db::test` attribute); every other workspace crate
/// runs on every backend.
#[cfg(test)]
const NO_DATABASE_TESTS: &[&str] = &[
    "corlith-core",
    "corlith-i18n",
    "corlith-plugin",
    "corlith-ai",
    "xtask",
];
/// Every crate's database tests (the whole workspace but [`NO_DATABASE_TESTS`]), against
/// the backend `$url` names. A failing test program does not keep the others from running, so
/// one run names every failure.
macro_rules! test_db {
    ($url:expr) => {
        Step {
            dir: ".",
            program: "cargo",
            args: &[
                "test",
                "--workspace",
                "--all-features",
                "--no-fail-fast",
                "--exclude",
                "corlith-core",
                "--exclude",
                "corlith-i18n",
                "--exclude",
                "corlith-plugin",
                "--exclude",
                "corlith-ai",
                "--exclude",
                "xtask",
            ],
            env: &[("TEST_DATABASE_URL", $url)],
        }
    };
}
const TEST_DB_POSTGRES: Step = test_db!(POSTGRES_URL);
const TEST_DB_MYSQL: Step = test_db!(MYSQL_URL);
const TEST_DB_MARIADB: Step = test_db!(MARIADB_URL);
const TEST_DB_SQLITE: Step = test_db!(SQLITE_URL);
const DOWN: Step = step(".", "docker", &["compose", "--profile", "app", "down"]);
const DEV: Step = step(
    ".",
    "docker",
    &[
        "compose",
        "--profile",
        "app",
        "up",
        "-d",
        "--build",
        "--wait",
        "app",
    ],
);
const PLUGINS: Step = step(
    GUESTS,
    "cargo",
    &["build", "--release", "--target", "wasm32-wasip2"],
);
/// Run the `corlith` CLI from this workspace.
macro_rules! corlith {
    ($($arg:literal),* $(,)?) => {
        step(".", "cargo", &["run", "--quiet", "--package", "corlith-cli", "--", $($arg),*])
    };
}
const KEYGEN: Step = corlith!(
    "plugin",
    "keygen",
    "--out",
    "target/plugins/dev-key",
    "--keep-existing"
);
const PACK_HELLO: Step = corlith!(
    "plugin",
    "pack",
    "examples/plugins/hello",
    "--component",
    "examples/plugins/target/wasm32-wasip2/release/hello.wasm",
    "--key",
    "target/plugins/dev-key/signing.key",
    "--out",
    "target/plugins/hello.tar.gz",
);
/// The security-critical end-to-end fixture (`examples/plugins/guard`: a restriction
/// manifest over the `hostile` test component), signed with the dev key.
const PACK_GUARD: Step = corlith!(
    "plugin",
    "pack",
    "examples/plugins/guard",
    "--component",
    "examples/plugins/target/wasm32-wasip2/release/hostile.wasm",
    "--key",
    "target/plugins/dev-key/signing.key",
    "--out",
    "target/plugins/guard.tar.gz",
);
/// What plugins show to visitors (`examples/plugins/fairs`, `frontend/e2e/plugin-public.spec.ts`).
const PACK_FAIRS: Step = corlith!(
    "plugin",
    "pack",
    "examples/plugins/fairs",
    "--component",
    "examples/plugins/target/wasm32-wasip2/release/fairs.wasm",
    "--key",
    "target/plugins/dev-key/signing.key",
    "--out",
    "target/plugins/fairs.tar.gz",
);
/// The key of the end-to-end stacks' catalogue of plugins, and its folder: made anew in each run
/// ([`main`] deletes it first, since a version once listed may not change).
const KEYGEN_LIST: Step = corlith!(
    "plugin",
    "keygen",
    "--out",
    "target/plugins/list-key",
    "--keep-existing"
);
const E2E_LIST: &str = "target/plugins/catalogue";
const PACK_LISTED: Step = corlith!(
    "plugin",
    "pack",
    "examples/plugins/hello",
    "--component",
    "examples/plugins/target/wasm32-wasip2/release/hello.wasm",
    "--key",
    "target/plugins/dev-key/signing.key",
    "--out",
    "target/plugins/listed/hello.tar.gz",
);
const BUILD_LIST: Step = corlith!(
    "plugin",
    "catalogue",
    "build",
    "frontend/e2e/catalogue",
    "--packages",
    "target/plugins/listed",
    "--out",
    "target/plugins/catalogue",
    "--key",
    "target/plugins/list-key/signing.key",
);
/// The default theme (`themes/harbour`), a package of kind `theme`, signed with the dev key.
const PACK_THEME: Step = corlith!(
    "plugin",
    "pack",
    "themes/harbour",
    "--key",
    "target/plugins/dev-key/signing.key",
    "--out",
    "target/plugins/harbour.tar.gz",
);
const VERIFY_HELLO: Step = corlith!(
    "plugin",
    "verify",
    "target/plugins/hello.tar.gz",
    "--trust",
    "@target/plugins/dev-key/signing.pub",
);
const E2E_COMPOSE: &str = "compose.e2e.yaml";
const E2E_UP: Step = step(
    ".",
    "docker",
    &[
        "compose",
        "-f",
        E2E_COMPOSE,
        "up",
        "-d",
        "--build",
        "--wait",
        "app",
        "app-closed",
        "setup",
    ],
);
const E2E_SQLITE_COMPOSE: &str = "compose.e2e.sqlite.yaml";
const E2E_SQLITE_UP: Step = step(
    ".",
    "docker",
    &[
        "compose",
        "-f",
        E2E_SQLITE_COMPOSE,
        "up",
        "-d",
        "--build",
        "--wait",
        "app",
        "app-closed",
        "setup",
    ],
);
const E2E_SQLITE_DOWN: Step = step(
    ".",
    "docker",
    &[
        "compose",
        "-f",
        E2E_SQLITE_COMPOSE,
        "down",
        "--volumes",
        "--remove-orphans",
    ],
);
const E2E_DOWN: Step = step(
    ".",
    "docker",
    &[
        "compose",
        "-f",
        E2E_COMPOSE,
        "down",
        "--volumes",
        "--remove-orphans",
    ],
);
const PLAYWRIGHT_BROWSERS: Step = step(
    FRONTEND,
    "npm",
    &[
        "exec",
        "--",
        "playwright",
        "install",
        "chromium",
        "webkit",
        "firefox",
    ],
);
const FMT: Step = step(".", "cargo", &["fmt", "--all", "--check"]);
const CLIPPY: Step = step(
    ".",
    "cargo",
    &[
        "clippy",
        "--workspace",
        "--all-targets",
        "--all-features",
        "--",
        "-D",
        "warnings",
    ],
);
/// Every Rust test. One run names every failure, not only the first failing program's.
const TEST_RUST: Step = step(
    ".",
    "cargo",
    &["test", "--workspace", "--all-features", "--no-fail-fast"],
);
/// The release build of the server binary, exactly as the Dockerfile runs it: optimised
/// builds compute deeper layouts (async state machines nested past the compiler's query
/// depth fail only there), so CI builds it early instead of first meeting it inside the
/// end-to-end image build.
const RELEASE_BUILD: Step = step(
    ".",
    "cargo",
    &[
        "build",
        "--release",
        "--locked",
        "--package",
        "corlith-cli",
        "--bin",
        "corlith",
    ],
);
/// `cargo xtask release-features` as a step of `ci` (and so of the workflow that runs it):
/// the release binary's graph is checked on every run, beside its build.
const RELEASE_FEATURES: Step = step(".", "cargo", &["xtask", "release-features"]);
/// `cargo xtask locks` as a step of `checks`.
const LOCKS: Step = step(".", "cargo", &["xtask", "locks"]);
/// The mail crate's SMTP tests against the compose `mail` service (`#[ignore]`d in a plain
/// `cargo test`, which has no relay); no database, so they run once, not per backend.
const TEST_SMTP: Step = step(
    ".",
    "cargo",
    &[
        "test",
        "--package",
        "corlith-mail",
        "--all-features",
        "--test",
        "smtp",
        "--",
        "--include-ignored",
    ],
);
const NPM_CI: Step = step(FRONTEND, "npm", &["ci"]);
const FRONTEND_LINT: Step = step(FRONTEND, "npm", &["run", "lint"]);
const FRONTEND_TYPES: Step = step(FRONTEND, "npm", &["run", "typecheck"]);
const FRONTEND_TEST: Step = step(FRONTEND, "npm", &["run", "test:coverage"]);
const FRONTEND_BUILD: Step = step(FRONTEND, "npm", &["run", "build"]);
/// The frontend modules the server names are in the build, with their styles.
const BUILT_FRONTEND: Step = step(
    ".",
    "cargo",
    &[
        "test",
        "-p",
        "corlith-http",
        "--test",
        "built_frontend",
        "--",
        "--include-ignored",
    ],
);
const E2E: Step = step(FRONTEND, "npm", &["run", "e2e"]);
/// The same suite against the SQLite stack: the SSR spec stops and restarts that stack's
/// render service.
const E2E_ON_SQLITE: Step = Step {
    dir: FRONTEND,
    program: "npm",
    args: &["run", "e2e"],
    env: &[("E2E_COMPOSE_FILE", "../compose.e2e.sqlite.yaml")],
};
const COVERAGE: Step = step(
    ".",
    "cargo",
    &[
        "llvm-cov",
        "--workspace",
        "--all-features",
        "--fail-under-lines",
        "90",
        "--html",
    ],
);

/// One cargo-fuzz crate: its directory and its targets (its Cargo.toml `[[bin]]`s). Target
/// names are unique across crates.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FuzzCrate {
    dir: &'static str,
    targets: &'static [&'static str],
    check: Step,
    deny: Step,
}

/// `cargo deny check` of one fuzz crate's own workspace.
macro_rules! deny_fuzz {
    ($dir:literal) => {
        step(
            ".",
            "cargo",
            &[
                "deny",
                "--manifest-path",
                concat!($dir, "/Cargo.toml"),
                "--config",
                "deny.toml",
                "check",
            ],
        )
    };
}

/// Every fuzz crate: the plugin crate's package and manifest parsers, the media crate's
/// sniffing, SVG check and image metadata walk, the text crate's renderer and sanitiser, the
/// Page Designer's compiler, the import crate's reader of export files.
const FUZZ_CRATES: &[FuzzCrate] = &[
    FuzzCrate {
        dir: "crates/corlith-plugin/fuzz",
        targets: &["manifest", "unpack", "signature", "archive"],
        check: step("crates/corlith-plugin/fuzz", "cargo", &["check", "--bins"]),
        deny: deny_fuzz!("crates/corlith-plugin/fuzz"),
    },
    FuzzCrate {
        dir: "crates/corlith-media/fuzz",
        targets: &["sniff", "svg", "image_metadata"],
        check: step("crates/corlith-media/fuzz", "cargo", &["check", "--bins"]),
        deny: deny_fuzz!("crates/corlith-media/fuzz"),
    },
    FuzzCrate {
        dir: "crates/corlith-text/fuzz",
        targets: &["render", "sanitise"],
        check: step("crates/corlith-text/fuzz", "cargo", &["check", "--bins"]),
        deny: deny_fuzz!("crates/corlith-text/fuzz"),
    },
    FuzzCrate {
        dir: "crates/corlith-design/fuzz",
        targets: &["design_document"],
        check: step("crates/corlith-design/fuzz", "cargo", &["check", "--bins"]),
        deny: deny_fuzz!("crates/corlith-design/fuzz"),
    },
    FuzzCrate {
        dir: "crates/corlith-import/fuzz",
        targets: &["wordpress_export"],
        check: step("crates/corlith-import/fuzz", "cargo", &["check", "--bins"]),
        deny: deny_fuzz!("crates/corlith-import/fuzz"),
    },
];

/// Every fuzz target's name.
fn fuzz_targets() -> Vec<&'static str> {
    FUZZ_CRATES
        .iter()
        .flat_map(|krate| krate.targets.iter().copied())
        .collect()
}

/// The fuzz crate a target belongs to.
fn fuzz_crate_of(target: &str) -> Option<&'static FuzzCrate> {
    FUZZ_CRATES
        .iter()
        .find(|krate| krate.targets.contains(&target))
}
const DENY: Step = step(".", "cargo", &["deny", "check"]);
const DENY_GUESTS: Step = step(
    ".",
    "cargo",
    &[
        "deny",
        "--manifest-path",
        "examples/plugins/Cargo.toml",
        "--config",
        "deny.toml",
        "check",
    ],
);
const NPM_AUDIT: Step = step(
    FRONTEND,
    "npm",
    &["audit", "--omit=dev", "--audit-level=high"],
);
/// The whole tree, development tools included: reported, never failing the task.
const NPM_AUDIT_FULL: Step = step(FRONTEND, "npm", &["audit"]);

/// The platform the nightly toolchain itself runs on, from `rustc -vV` output.
fn host_platform(version: &str) -> Option<&str> {
    version
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::trim)
}

/// The `cargo fuzz run` arguments for one target and time box, built for `platform`. It is
/// always named: left out, cargo-fuzz builds for the platform *it* was built for, and the
/// published Linux binary is a musl one, a platform whose standard library is not installed and
/// which the address sanitiser cannot use.
fn fuzz_args(target: &str, platform: &str, seconds: u64) -> Vec<String> {
    [
        "+nightly",
        "fuzz",
        "run",
        "--target",
        platform,
        target,
        "--",
        &format!("-max_total_time={seconds}"),
        "-rss_limit_mb=2048",
        "-max_len=262144",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Run the fuzz targets where libFuzzer works; elsewhere say why and check they compile.
fn fuzz(root: &Path, target: Option<&str>, seconds: u64, supported: bool) -> Result<(), String> {
    let targets: Vec<&str> = match target {
        Some(target) if fuzz_crate_of(target).is_some() => vec![target],
        Some(target) => {
            return Err(format!(
                "unknown fuzz target `{target}` (known: {})",
                fuzz_targets().join(", ")
            ));
        }
        None => fuzz_targets(),
    };
    if !supported {
        eprintln!(
            "xtask: libFuzzer (cargo-fuzz) runs on Linux and macOS only, so nothing is fuzzed \
             here; CI fuzzes every target on Linux (.github/workflows/fuzz.yml). Checking that \
             the targets compile instead."
        );
        let mut checked: Vec<&str> = Vec::new();
        for target in targets {
            let Some(krate) = fuzz_crate_of(target) else {
                continue;
            };
            if !checked.contains(&krate.dir) {
                checked.push(krate.dir);
                run(root, &krate.check)?;
            }
        }
        return Ok(());
    }
    let version = Command::new("rustc")
        .args(["+nightly", "-vV"])
        .output()
        .map_err(|error| format!("could not run the nightly rustc: {error}"))?;
    let version = String::from_utf8_lossy(&version.stdout).into_owned();
    let platform = host_platform(&version)
        .ok_or("no nightly toolchain (`rustup toolchain install nightly`)")?;
    for target in targets {
        let Some(krate) = fuzz_crate_of(target) else {
            continue;
        };
        let args = fuzz_args(target, platform, seconds);
        eprintln!("\n==> [{}] cargo {}", krate.dir, args.join(" "));
        let mut command = Command::new("cargo");
        if let Some(dir) = target_dir_for(root, krate.dir, std::env::var_os("CARGO_TARGET_DIR")) {
            command.env("CARGO_TARGET_DIR", dir);
        }
        command.args(&args).current_dir(root.join(krate.dir));
        finish(&mut command, &format!("cargo {}", args.join(" "))).map_err(|error| {
            format!(
                "fuzz target `{target}`: {error}\nan input that made it fail, if it ran, is in \
                 {}/artifacts/{target}/",
                krate.dir
            )
        })?;
    }
    Ok(())
}

impl Task {
    /// Steps whose failure is reported but does not fail the task.
    fn advisory(&self) -> Vec<Step> {
        match self {
            Self::Audit => vec![NPM_AUDIT_FULL],
            _ => Vec::new(),
        }
    }

    fn steps(&self) -> Vec<Step> {
        match self {
            Self::Audit => [DENY, DENY_GUESTS]
                .into_iter()
                .chain(FUZZ_CRATES.iter().map(|krate| krate.deny.clone()))
                .chain([NPM_AUDIT])
                .collect(),
            // Not a fixed list of steps: see `fuzz`, `package`, `release_features`,
            // `locks`, `release::check` and `annotate_log`.
            Self::Fuzz { .. }
            | Self::Package { .. }
            | Self::ReleaseFeatures
            | Self::Locks
            | Self::ReleaseCheck { .. }
            | Self::AnnotateLog { .. } => Vec::new(),
            Self::ReleaseKeys => vec![RELEASE_KEYS],
            Self::Up => vec![UP],
            Self::Down => vec![DOWN],
            Self::Plugins => vec![PLUGINS],
            Self::PackagePlugins => vec![PLUGINS, KEYGEN, PACK_HELLO, VERIFY_HELLO, PACK_THEME],
            Self::Perf => vec![FRONTEND_BUILD, BUILT_FRONTEND],
            Self::Bench { database } => bench::steps(*database),
            Self::Dev => vec![UP, DEV],
            Self::Lint => vec![FMT, CLIPPY, FRONTEND_LINT, FRONTEND_TYPES],
            Self::TestRust => vec![
                UP,
                PLUGINS,
                SANDBOX_IMAGE,
                OTHER_IMAGE,
                TEST_RUST,
                TEST_SMTP,
            ],
            // The kernel, admin and CLI suites load the example plugin: build it first.
            Self::TestDb { backend: None } => vec![
                UP_ALL_DATABASES,
                PLUGINS,
                SANDBOX_IMAGE,
                OTHER_IMAGE,
                TEST_DB_POSTGRES,
                TEST_DB_MYSQL,
                TEST_DB_MARIADB,
                TEST_DB_SQLITE,
            ],
            Self::TestDb {
                backend: Some(DbBackend::Postgres),
            } => vec![UP, PLUGINS, SANDBOX_IMAGE, OTHER_IMAGE, TEST_DB_POSTGRES],
            Self::TestDb {
                backend: Some(DbBackend::Mysql),
            } => vec![UP_MYSQL, PLUGINS, SANDBOX_IMAGE, OTHER_IMAGE, TEST_DB_MYSQL],
            Self::TestDb {
                backend: Some(DbBackend::Mariadb),
            } => vec![
                UP_MARIADB,
                PLUGINS,
                SANDBOX_IMAGE,
                OTHER_IMAGE,
                TEST_DB_MARIADB,
            ],
            Self::TestDb {
                backend: Some(DbBackend::Sqlite),
            } => vec![UP, PLUGINS, SANDBOX_IMAGE, OTHER_IMAGE, TEST_DB_SQLITE],
            Self::TestFrontend => vec![CATALOGUES, FRONTEND_TEST],
            Self::Catalogues => vec![CATALOGUES],
            Self::E2e {
                db: E2eDb::Postgres,
            } => vec![
                PLUGINS,
                KEYGEN,
                PACK_HELLO,
                VERIFY_HELLO,
                PACK_GUARD,
                PACK_FAIRS,
                PACK_THEME,
                KEYGEN_LIST,
                PACK_LISTED,
                BUILD_LIST,
                PLAYWRIGHT_BROWSERS,
                E2E_DOWN,
                E2E_UP,
                E2E,
            ],
            Self::E2e { db: E2eDb::Sqlite } => vec![
                PLUGINS,
                KEYGEN,
                PACK_HELLO,
                VERIFY_HELLO,
                PACK_GUARD,
                PACK_FAIRS,
                PACK_THEME,
                KEYGEN_LIST,
                PACK_LISTED,
                BUILD_LIST,
                PLAYWRIGHT_BROWSERS,
                E2E_SQLITE_DOWN,
                E2E_SQLITE_UP,
                E2E_ON_SQLITE,
            ],
            Self::Checks => vec![
                UP,
                NPM_CI,
                FMT,
                CLIPPY,
                LOCKS,
                RELEASE_BUILD,
                RELEASE_FEATURES,
                FRONTEND_LINT,
                FRONTEND_TYPES,
                PLUGINS,
                SANDBOX_IMAGE,
                OTHER_IMAGE,
                TEST_RUST,
                TEST_SMTP,
                CATALOGUES,
                FRONTEND_TEST,
                FRONTEND_BUILD,
                BUILT_FRONTEND,
            ],
            Self::Ci => {
                let mut steps = Self::Checks.steps();
                steps.extend([
                    KEYGEN,
                    PACK_HELLO,
                    VERIFY_HELLO,
                    PACK_GUARD,
                    PACK_FAIRS,
                    PACK_THEME,
                    KEYGEN_LIST,
                    PACK_LISTED,
                    BUILD_LIST,
                    PLAYWRIGHT_BROWSERS,
                    E2E_DOWN,
                    E2E_UP,
                    E2E,
                ]);
                steps
            }
            Self::Dist => vec![NPM_CI, FRONTEND_BUILD, RELEASE_FEATURES, DIST_BUILD],
            Self::Coverage => vec![UP, PLUGINS, SANDBOX_IMAGE, OTHER_IMAGE, COVERAGE],
        }
    }

    /// Steps that run after [`steps`](Self::steps) whether they succeeded or not.
    fn cleanup(&self) -> Vec<Step> {
        match self {
            Self::E2e {
                db: E2eDb::Postgres,
            }
            | Self::Ci => vec![E2E_DOWN],
            Self::E2e { db: E2eDb::Sqlite } => vec![E2E_SQLITE_DOWN],
            _ => Vec::new(),
        }
    }
}

/// The repository root: the parent of this crate's manifest directory.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// `npm` and friends are `.cmd` shims on Windows, which `Command` does not resolve itself.
fn resolve_program(program: &str, windows: bool) -> String {
    if windows && program == "npm" {
        format!("{program}.cmd")
    } else {
        program.to_owned()
    }
}

/// The variable the end-to-end compose files read their throwaway ledger key from (they refuse
/// to start without it, so no fixed key is ever published).
const E2E_LEDGER_KEY_VAR: &str = "CORLITH_E2E_LEDGER_KEY";

/// The variable they read the public key of their catalogue from ([`KEYGEN_LIST`]).
const E2E_LIST_KEY_VAR: &str = "CORLITH_E2E_LIST_KEY";

/// That key; empty before it was made, which the compose files refuse.
fn e2e_list_key(root: &Path) -> String {
    let key = std::fs::read_to_string(root.join("target/plugins/list-key/signing.pub"));
    key.map(|key| key.trim().to_owned()).unwrap_or_default()
}

/// A throwaway ledger key for the end-to-end stacks, made once per `cargo xtask` run: 64 hex
/// digits from the standard library's per-process random hasher keys (not a cryptographic
/// generator, and it need not be: it guards a test stack that lives for one run).
fn e2e_ledger_key() -> &'static str {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        use std::hash::{BuildHasher, Hasher};
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        (0..4_u64)
            .map(|part| {
                let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
                hasher.write_u64(part);
                hasher.write_u128(nanos);
                hasher.write_u32(std::process::id());
                format!("{:016x}", hasher.finish())
            })
            .collect()
    })
}

fn run(root: &Path, step: &Step) -> Result<(), String> {
    let env: String = step
        .env
        .iter()
        .map(|(name, value)| format!("{name}={value} "))
        .collect();
    let rendered = format!("{env}{} {}", step.program, step.args.join(" "));
    eprintln!("\n==> [{}] {rendered}", step.dir);
    let mut command = Command::new(resolve_program(step.program, cfg!(windows)));
    if step.program == "cargo"
        && let Some(dir) = target_dir_for(root, step.dir, std::env::var_os("CARGO_TARGET_DIR"))
    {
        command.env("CARGO_TARGET_DIR", dir);
    }
    command
        .args(step.args)
        .envs(step.env.iter().copied())
        // The e2e stacks (and the specs that restart their services) read it; harmless elsewhere.
        .env(E2E_LEDGER_KEY_VAR, e2e_ledger_key())
        .env(E2E_LIST_KEY_VAR, e2e_list_key(root))
        .current_dir(root.join(step.dir));
    finish(&mut command, &rendered)
}

/// Whether `command` is one whose output [`failures::watch`] reads: cargo, but not `cargo xtask`,
/// which watches its own steps and reports for itself, in annotations the runner must read.
fn is_watched(command: &Command) -> bool {
    command.get_program() == "cargo" && command.get_args().next().is_none_or(|arg| arg != "xtask")
}

/// Run `command` (shown as `rendered`) to its end. On GitHub Actions a failed cargo command's
/// error names what its output says went wrong ([`failures`]); elsewhere the output goes
/// straight to the terminal.
fn finish(command: &mut Command, rendered: &str) -> Result<(), String> {
    let watched = failures::on_github() && is_watched(command);
    let ended = if watched {
        failures::watch(command)
    } else {
        command.status().map(|status| (status, Vec::new()))
    };
    let (status, found) =
        ended.map_err(|error| format!("could not start `{rendered}`: {error}"))?;
    if status.success() {
        return Ok(());
    }
    let failed = format!("`{rendered}` failed with {status}");
    Err([vec![failed], found].concat().join("\n"))
}

/// Where a cargo step run in `step_dir` builds (`None`: cargo's own default). A relative
/// `CARGO_TARGET_DIR` (`set`) means the repository root's, also for steps run elsewhere;
/// an absolute one is passed on. The guests' own workspace (`examples/plugins`) builds into its
/// own `target/` whatever is set: the packaging steps and tests read the components there.
/// Unset, the workspace (`.`) and the guests use their default; every other crate run on its own (the fuzz crates) builds into the root
/// `target/`, so no nested `target/` directory ever appears
/// (`no_target_directories_outside_the_intended_ones`).
fn target_dir_for(root: &Path, step_dir: &str, set: Option<std::ffi::OsString>) -> Option<PathBuf> {
    match set.map(PathBuf::from) {
        Some(_) if step_dir == GUESTS => Some(root.join(GUESTS).join("target")),
        Some(dir) if dir.is_relative() => Some(root.join(dir)),
        Some(dir) => Some(dir),
        None if step_dir == "." || step_dir == GUESTS => None,
        None => Some(root.join("target")),
    }
}

/// Run `steps` in order, stopping at the first failure, then every `cleanup` step
/// regardless. The first failure is reported.
fn execute(
    steps: &[Step],
    cleanup: &[Step],
    mut run: impl FnMut(&Step) -> Result<(), String>,
) -> Result<(), String> {
    let outcome = steps.iter().try_for_each(&mut run);
    // Every cleanup step runs, even after one of them fails.
    let mut cleaned = Ok(());
    for step in cleanup {
        let result = run(step);
        if cleaned.is_ok() {
            cleaned = result;
        }
    }
    outcome.and(cleaned)
}

/// The features only tests may enable: each gives a test a way in (the operator's testing key,
/// the whole app on a test pool, a statement counter, cache observation).
const TEST_ONLY_FEATURES: [&str; 3] = ["testing", "observe", "statement-count"];

/// The workspace crates of `tree` (`cargo tree -e features` output) with a test-only feature
/// enabled, as `crate/feature`.
fn test_only_features(tree: &str) -> Vec<String> {
    let mut found: Vec<String> = tree
        .lines()
        .filter_map(|line| {
            let line = line.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
            let (krate, rest) = line.split_once(" feature \"")?;
            let feature = rest.split('"').next()?;
            (krate.starts_with("corlith") && TEST_ONLY_FEATURES.contains(&feature))
                .then(|| format!("{krate}/{feature}"))
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Show what a command that failed printed (`output`) in the log, and say that it `failed`, with
/// the findings read from it: the error becomes a public annotation, so it holds no more.
fn captured(failed: &str, output: &[u8]) -> String {
    let output = String::from_utf8_lossy(output);
    failures::show(&output);
    [vec![failed.to_owned()], failures::of_log(&output)]
        .concat()
        .join("\n")
}

/// `cargo xtask release-features`: the release binary's graph, without dev-dependencies,
/// enables no test-only feature.
fn release_features(root: &Path) -> Result<(), String> {
    let output = Command::new("cargo")
        .args([
            "tree",
            "-e",
            "features",
            "-p",
            "corlith-cli",
            "--no-dev-dependencies",
            "--prefix",
            "none",
        ])
        .current_dir(root)
        .output()
        .map_err(|error| format!("could not run cargo tree: {error}"))?;
    if !output.status.success() {
        return Err(captured("cargo tree failed", &output.stderr));
    }
    let found = test_only_features(&String::from_utf8_lossy(&output.stdout));
    if found.is_empty() {
        println!("The release binary's graph enables no test-only feature.");
        Ok(())
    } else {
        Err(format!(
            "the release binary's graph enables test-only features: {}",
            found.join(", ")
        ))
    }
}

/// The lock files outside the main workspace that [`locks`] leaves out, by folder. The one of the
/// assistant's builds belongs to the image those run in: its manifest is generated and names the
/// SDK where the image has it (`/opt/corlith/sdk`), so cargo cannot read it anywhere else, and the
/// build in the image is `--locked`.
const LOCKS_OF_IMAGES: [&str; 1] = ["crates/corlith-ai/plugin-build"];

/// The folders, below `root`, of every lock file git knows but the main workspace's.
fn lock_folders(root: &Path) -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .args(["ls-files", "--", "*/Cargo.lock"])
        .current_dir(root)
        .output()
        .map_err(|error| format!("could not run git: {error}"))?;
    if !output.status.success() {
        return Err(captured("git ls-files failed", &output.stderr));
    }
    let listed = String::from_utf8_lossy(&output.stdout);
    let folders = listed
        .lines()
        .filter_map(|path| path.strip_suffix("/Cargo.lock"));
    Ok(folders.map(str::to_owned).collect())
}

/// Whether the lock file in `folder` is up to date with its manifests.
fn lock_is_current(folder: &Path) -> Result<(), String> {
    let mut failed = String::new();
    // First with what the machine has. That fails for a crate it has not got, too, so only an
    // answer with the network open to cargo counts against the file.
    for offline in [true, false] {
        let mut command = Command::new("cargo");
        command.args(["metadata", "--locked", "--format-version", "1"]);
        if offline {
            command.arg("--offline");
        }
        let output = command
            .current_dir(folder)
            .output()
            .map_err(|error| format!("could not run cargo metadata: {error}"))?;
        if output.status.success() {
            return Ok(());
        }
        failed = captured("cargo metadata --locked failed", &output.stderr);
    }
    Err(failed)
}

/// `cargo xtask locks`: no lock file outside the main workspace is behind its manifests.
fn locks(root: &Path) -> Result<(), String> {
    let mut behind = Vec::new();
    for folder in lock_folders(root)? {
        if LOCKS_OF_IMAGES.contains(&folder.as_str()) {
            println!("{folder}: left out, it is of an image");
            continue;
        }
        match lock_is_current(&root.join(&folder)) {
            Ok(()) => println!("{folder}: up to date"),
            Err(failed) => behind.push(format!(
                "{folder}/Cargo.lock is not up to date with its manifests; `cargo metadata \
                 --manifest-path {folder}/Cargo.toml` writes it\n{failed}"
            )),
        }
    }
    if behind.is_empty() {
        Ok(())
    } else {
        Err(behind.join("\n"))
    }
}

/// `cargo xtask annotate-log`: report what `log` says went wrong.
fn annotate_log(title: &str, log: &Path) -> Result<(), String> {
    let bytes = std::fs::read(log).map_err(|error| format!("could not read the log: {error}"))?;
    let log = String::from_utf8_lossy(&bytes);
    let lines = failures::of_log(&log);
    let found = if lines.is_empty() {
        failures::how_far(&log)
    } else {
        lines.join("\n")
    };
    failures::report(&format!("{title}\n{found}"));
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let root = repo_root();
    if let Task::Perf | Task::Bench { .. } = &cli.task {
        let outcome = match &cli.task {
            Task::Bench { database } => bench::requests(&root, *database),
            _ => bench::pages(&root),
        };
        return match outcome {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                failures::report(&message);
                ExitCode::FAILURE
            }
        };
    }
    if let Task::Package {
        folder,
        host_tests,
        results,
    } = &cli.task
    {
        let outcome = if *results {
            package::still_holds(&root, folder)
        } else {
            package::package(&root, folder, host_tests.as_deref())
        };
        return match outcome {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                failures::report(&message);
                ExitCode::FAILURE
            }
        };
    }
    if let Task::AnnotateLog { title, log } = &cli.task {
        return match annotate_log(title, log) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                failures::report(&message);
                ExitCode::FAILURE
            }
        };
    }
    if let Task::ReleaseFeatures = &cli.task {
        return match release_features(&root) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                failures::report(&message);
                ExitCode::FAILURE
            }
        };
    }
    if let Task::Locks = &cli.task {
        return match locks(&root) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                failures::report(&message);
                ExitCode::FAILURE
            }
        };
    }
    if let Task::ReleaseCheck { version, notes } = &cli.task {
        return match release::check(&root, version, notes.as_deref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                failures::report(&message);
                ExitCode::FAILURE
            }
        };
    }
    if let Task::Fuzz { target, seconds } = &cli.task {
        let supported = cfg!(any(target_os = "linux", target_os = "macos"));
        return match fuzz(&root, target.as_deref(), *seconds, supported) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                failures::report(&message);
                ExitCode::FAILURE
            }
        };
    }
    for step in cli.task.advisory() {
        if let Err(message) = run(&root, &step) {
            failures::show(&format!("xtask: (advisory, not failing) {message}"));
        }
    }
    if cli.task.steps().contains(&BUILD_LIST) {
        // Absent on a first run.
        let _ = std::fs::remove_dir_all(root.join(E2E_LIST));
    }
    let outcome = execute(&cli.task.steps(), &cli.task.cleanup(), |step| {
        run(&root, step)
    })
    .and_then(|()| match &cli.task {
        Task::Dist => {
            let target = target_dir_for(&root, ".", std::env::var_os("CARGO_TARGET_DIR"))
                .unwrap_or_else(|| root.join("target"));
            release::assemble(&root, &target).map(|_| ())
        }
        _ => Ok(()),
    });
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            failures::report(&message);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use sha2::{Digest, Sha256};

    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    /// Thirty-eighth review AE9: the release check finds a workspace crate's test-only feature
    /// in `cargo tree -e features` output, and nothing else.
    #[test]
    fn the_release_check_finds_test_only_features() {
        let tree = "corlith-cli v0.1.0 (C:\\corlith\\crates\\corlith-cli)\n\
                    corlith-kernel feature \"default\"\n\
                    corlith-kernel feature \"testing\"\n\
                    corlith-tools feature \"testing\"\n\
                    corlith-db feature \"statement-count\"\n\
                    corlith-cache feature \"observe\"\n\
                    tokio feature \"testing\"\n\
                    sqlx feature \"sqlite\"\n";
        assert_eq!(
            test_only_features(tree),
            [
                "corlith-cache/observe",
                "corlith-db/statement-count",
                "corlith-kernel/testing",
                "corlith-tools/testing",
            ]
        );
        assert!(test_only_features("corlith-kernel feature \"default\"\n").is_empty());
    }

    #[test]
    fn the_default_theme_is_packaged_for_the_browser_suite() {
        assert!(Task::PackagePlugins.steps().contains(&PACK_THEME));
        for db in [E2eDb::Postgres, E2eDb::Sqlite] {
            let steps = Task::E2e { db }.steps();
            let packed = steps
                .iter()
                .position(|step| step == &PACK_THEME)
                .expect("packed");
            let keyed = steps.iter().position(|step| step == &KEYGEN).expect("key");
            assert!(keyed < packed);
        }
        assert!(PACK_THEME.args.contains(&"target/plugins/harbour.tar.gz"));
    }

    #[test]
    fn ci_runs_every_check_the_individual_tasks_run() {
        let ci = Task::Ci.steps();
        for task in [
            Task::Lint,
            Task::TestRust,
            Task::TestFrontend,
            Task::E2e {
                db: E2eDb::Postgres,
            },
        ] {
            for step in task.steps() {
                assert!(ci.contains(&step), "ci is missing {step:?} from {task:?}");
            }
        }
    }

    #[test]
    fn database_is_started_before_anything_that_needs_it() {
        // E2e brings up its own throwaway database (compose.e2e.yaml).
        for task in [Task::TestRust, Task::Dev, Task::Ci, Task::Coverage] {
            assert_eq!(task.steps().first(), Some(&UP), "{task:?}");
        }
        for task in db_tasks() {
            let up = task.steps().first().cloned().expect("has steps");
            assert_eq!(
                &up.args[..5],
                ["compose", "up", "-d", "--wait", "db"],
                "{task:?}"
            );
        }
    }

    fn db_tasks() -> Vec<Task> {
        [
            None,
            Some(DbBackend::Postgres),
            Some(DbBackend::Mysql),
            Some(DbBackend::Mariadb),
            Some(DbBackend::Sqlite),
        ]
        .into_iter()
        .map(|backend| Task::TestDb { backend })
        .collect()
    }

    #[test]
    fn test_db_runs_the_db_suite_against_each_backend() {
        let url = |step: &Step| {
            assert_eq!(step.args[..3], ["test", "--workspace", "--all-features"]);
            let excluded: Vec<&str> = step
                .args
                .windows(2)
                .filter(|pair| pair[0] == "--exclude")
                .map(|pair| pair[1])
                .collect();
            assert_eq!(excluded, NO_DATABASE_TESTS);
            assert_eq!(step.env.len(), 1);
            assert_eq!(step.env[0].0, "TEST_DATABASE_URL");
            step.env[0].1
        };
        let all = Task::TestDb { backend: None }.steps();
        assert_eq!(all[1..4], [PLUGINS, SANDBOX_IMAGE, OTHER_IMAGE]);
        let urls: Vec<&str> = all[4..].iter().map(url).collect();
        assert_eq!(urls, [POSTGRES_URL, MYSQL_URL, MARIADB_URL, SQLITE_URL]);
        // Each single-backend task starts the server its URL needs (plus `db`).
        for (backend, service, test) in [
            (DbBackend::Postgres, "db", TEST_DB_POSTGRES),
            (DbBackend::Mysql, "mysql", TEST_DB_MYSQL),
            (DbBackend::Mariadb, "mariadb", TEST_DB_MARIADB),
            (DbBackend::Sqlite, "db", TEST_DB_SQLITE),
        ] {
            let steps = Task::TestDb {
                backend: Some(backend),
            }
            .steps();
            assert_eq!(steps.len(), 5);
            assert!(steps[0].args.contains(&service), "{backend:?}");
            assert_eq!(steps[1..4], [PLUGINS, SANDBOX_IMAGE, OTHER_IMAGE]);
            assert_eq!(steps[4], test);
            assert!(all.contains(&steps[4]));
        }
    }

    /// A clean machine (every CI runner) has none of the images the assistant's tests run: each
    /// task that runs them makes the images first, under the names the tests use.
    #[test]
    fn the_images_the_tests_run_exist_before_them() {
        let mut tasks = db_tasks();
        tasks.extend([Task::TestRust, Task::Ci, Task::Coverage]);
        for task in tasks {
            let steps = task.steps();
            let first_test = steps
                .iter()
                .position(|step| {
                    step.args.contains(&"--workspace")
                        && ["test", "llvm-cov"].contains(&step.args[0])
                })
                .unwrap_or_else(|| panic!("{task:?} runs the tests"));
            for image in [SANDBOX_IMAGE, OTHER_IMAGE] {
                assert!(position(&steps, &image) < first_test, "{task:?}");
            }
        }
        let read = |path: &str| std::fs::read_to_string(repo_root().join(path)).unwrap_or_default();
        assert!(
            read("crates/corlith-kernel/src/assistant.rs")
                .contains("DEFAULT_IMAGE: &str = \"corlith-workspace:latest\"")
        );
        assert!(read("compose.yaml").contains("image: corlith-workspace:latest"));
        let name = OTHER_IMAGE.args[2];
        assert!(name.starts_with("corlith-"), "{name} is not our own");
        for file in [
            "crates/corlith-cli/src/ai.rs",
            "crates/corlith-cli/tests/cli.rs",
            "crates/corlith-kernel/tests/assistant_checks.rs",
        ] {
            let text = read(file);
            assert!(text.contains(&format!("\"{name}\"")), "{file}");
            assert!(!text.contains("\"debian:"), "{file} names a public image");
        }
    }

    /// Every crate with a database test runs in `test-db`: none is excluded.
    #[test]
    fn every_database_test_runs_on_every_backend() {
        fn mentions(dir: &std::path::Path, needle: &str) -> bool {
            std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .any(|entry| {
                    let path = entry.path();
                    if path.is_dir() {
                        mentions(&path, needle)
                    } else {
                        path.extension().is_some_and(|ext| ext == "rs")
                            && std::fs::read_to_string(&path)
                                .is_ok_and(|text| text.contains(needle))
                    }
                })
        }
        let root = repo_root();
        let mut checked = 0;
        for name in NO_DATABASE_TESTS {
            let dir = if *name == "xtask" {
                root.join("xtask")
            } else {
                root.join("crates").join(name)
            };
            assert!(dir.is_dir(), "{name} exists");
            assert!(
                // Built at run time, so this test's own source does not match.
                !mentions(&dir, &["#[corlith_db", "::test]"].concat()),
                "{name} has database tests but is excluded from test-db"
            );
            checked += 1;
        }
        assert_eq!(checked, NO_DATABASE_TESTS.len());
    }

    /// Tests that need a compose service other than a database run somewhere, with it
    /// started first: the media crate's S3 tests (`objectstore`, part of every Rust test
    /// run, so every run starts it) and the mail crate's `#[ignore]`d SMTP tests (`mail`,
    /// run with `--include-ignored` by `test-rust` and `ci`) — never silently ignored.
    #[test]
    fn service_backed_tests_run_with_their_services() {
        let smtp = std::fs::read_to_string(repo_root().join("crates/corlith-mail/tests/smtp.rs"))
            .expect("smtp tests");
        assert!(
            smtp.contains("#[ignore"),
            "the SMTP tests are ignored by default"
        );
        for task in [Task::TestRust, Task::Ci] {
            let steps = task.steps();
            assert!(steps.contains(&TEST_SMTP), "{task:?} runs the SMTP tests");
            assert!(TEST_SMTP.args.contains(&"--include-ignored"));
            let up = steps.first().expect("steps");
            assert!(
                up.args.contains(&"mail") && up.args.contains(&"objectstore"),
                "{task:?}"
            );
            let smtp_at = steps.iter().position(|s| s == &TEST_SMTP);
            assert!(smtp_at > Some(0));
        }
        for task in db_tasks() {
            let up = task.steps().first().cloned().expect("steps");
            assert!(
                up.args.contains(&"objectstore"),
                "{task:?} starts the object store"
            );
        }
        let compose = std::fs::read_to_string(repo_root().join("compose.yaml")).expect("compose");
        for service in ["  mail:", "  objectstore:"] {
            assert!(compose.contains(service), "{service}");
        }
    }

    /// Cargo runs started by xtask outside the workspace and the guests' workspace (the fuzz
    /// crates) build into the root `target/`; a relative `CARGO_TARGET_DIR` is the root's.
    #[test]
    fn nested_crates_build_into_the_root_target() {
        let root = Path::new("/repo");
        assert_eq!(target_dir_for(root, ".", None), None);
        assert_eq!(target_dir_for(root, GUESTS, None), None);
        assert_eq!(
            target_dir_for(root, FUZZ_CRATES[0].dir, None),
            Some(root.join("target"))
        );
        assert_eq!(
            target_dir_for(root, "crates/corlith-media/fuzz", None),
            Some(root.join("target"))
        );
        assert_eq!(
            target_dir_for(root, FUZZ_CRATES[0].dir, Some("mine".into())),
            Some(root.join("mine"))
        );
        let absolute = std::env::temp_dir().join("elsewhere");
        assert_eq!(
            target_dir_for(root, ".", Some(absolute.clone().into_os_string())),
            Some(absolute.clone())
        );
        // Packaging reads the guests' components there, wherever the rest is built.
        for set in ["mine".into(), absolute.into_os_string()] {
            assert_eq!(
                target_dir_for(root, GUESTS, Some(set)),
                Some(root.join(GUESTS).join("target"))
            );
        }
        for krate in FUZZ_CRATES {
            assert_eq!(
                krate.check.dir, krate.dir,
                "the fuzz check runs in the fuzz crate"
            );
        }
    }

    /// No build output lands anywhere but the root `target/` and that of the guests' workspace,
    /// `examples/plugins/target/`: a nested `target/` directory (a fuzz crate or a guest built with
    /// its own default) fails this check.
    #[test]
    fn no_target_directories_outside_the_intended_ones() {
        fn walk(dir: &Path, root: &Path, found: &mut Vec<String>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                let relative = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                if matches!(name.as_str(), ".git" | "node_modules") {
                    continue;
                }
                // Other agents' git worktrees live (ignored by git) under `.claude/worktrees/`;
                // each is a separate checkout whose own run of this check covers it.
                if relative == ".claude/worktrees" {
                    continue;
                }
                if name == "target" {
                    let meant = ["target", "examples/plugins/target"];
                    if !meant.contains(&relative.as_str()) {
                        found.push(relative);
                    }
                    continue;
                }
                walk(&path, root, found);
            }
        }
        let root = repo_root();
        let mut found = Vec::new();
        walk(&root, &root, &mut found);
        assert!(
            found.is_empty(),
            "build output outside the two intended folders: {found:?}"
        );
    }

    /// Every `crates/*/src/**/*.rs` file is reachable from its crate root through `mod`
    /// declarations (`mod name;` and `#[path = "…"]`): a source file nothing compiles is
    /// dead weight that hides what the crate does, so orphans cannot accumulate (18 once did).
    #[test]
    fn every_source_file_is_reachable_from_its_crate_root() {
        use std::collections::BTreeSet;

        /// The files `file` declares as modules: `(path)` of each `mod name;` / `#[path]`.
        fn declared(file: &Path) -> Vec<PathBuf> {
            let text = std::fs::read_to_string(file).unwrap_or_default();
            let stem = file
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let dir = file.parent().unwrap_or(file);
            // Where `mod name;` looks: beside a crate root or `mod.rs`, else in a directory of
            // the file's own name.
            let module_dir = if matches!(stem, "lib" | "main" | "mod") {
                dir.to_path_buf()
            } else {
                dir.join(stem)
            };
            let mut found = Vec::new();
            let mut path_attribute: Option<String> = None;
            for line in text.lines() {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("#[path") {
                    path_attribute = rest.split('"').nth(1).map(str::to_owned);
                    continue;
                }
                if line.starts_with("//") || line.starts_with("#[") {
                    continue;
                }
                let mut words = line.split_whitespace();
                let mut word = words.next();
                if word.is_some_and(|w| w == "pub" || w.starts_with("pub(")) {
                    word = words.next();
                }
                let Some(name) = (word == Some("mod"))
                    .then(|| words.next())
                    .flatten()
                    .and_then(|name| name.strip_suffix(';'))
                else {
                    path_attribute = None;
                    continue;
                };
                match path_attribute.take() {
                    Some(path) => found.push(dir.join(path)),
                    None => {
                        let flat = module_dir.join(format!("{name}.rs"));
                        found.push(if flat.is_file() {
                            flat
                        } else {
                            module_dir.join(name).join("mod.rs")
                        });
                    }
                }
            }
            found
        }
        fn reach(root: &Path, seen: &mut BTreeSet<PathBuf>) {
            let mut stack = vec![root.to_path_buf()];
            while let Some(file) = stack.pop() {
                let file = std::fs::canonicalize(&file).unwrap_or(file);
                if seen.insert(file.clone()) {
                    stack.extend(declared(&file));
                }
            }
        }
        fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    sources(&path, found);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    found.push(std::fs::canonicalize(&path).unwrap_or(path));
                }
            }
        }
        let crates = repo_root().join("crates");
        let mut orphans = Vec::new();
        for krate in std::fs::read_dir(&crates).expect("crates").flatten() {
            let src = krate.path().join("src");
            if !src.is_dir() {
                continue;
            }
            let mut seen = BTreeSet::new();
            let mut roots = vec![src.join("lib.rs"), src.join("main.rs")];
            if let Ok(bins) = std::fs::read_dir(src.join("bin")) {
                roots.extend(bins.flatten().map(|entry| entry.path()));
            }
            for root in roots.iter().filter(|root| root.is_file()) {
                reach(root, &mut seen);
            }
            let mut all = Vec::new();
            sources(&src, &mut all);
            orphans.extend(all.into_iter().filter(|file| !seen.contains(file)));
        }
        assert!(
            orphans.is_empty(),
            "source files no `mod` declaration reaches (delete them, or declare them): {orphans:?}"
        );
    }

    #[test]
    fn test_db_urls_match_the_compose_services() {
        let compose = std::fs::read_to_string(repo_root().join("compose.yaml")).unwrap_or_default();
        for (service, port) in [("db", "54329"), ("mysql", "33069"), ("mariadb", "33079")] {
            assert!(compose.contains(&format!("\n  {service}:\n")), "{service}");
            assert!(
                compose.contains(&format!("- \"127.0.0.1:{port}:")),
                "{service} publishes {port} on loopback"
            );
        }
        assert!(POSTGRES_URL.contains(":54329/"));
        assert!(MYSQL_URL.contains(":33069/"));
        assert!(MARIADB_URL.contains(":33079/"));
    }

    #[test]
    fn ci_runs_the_db_suite_once_per_backend() {
        let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml"))
            .unwrap_or_default();
        assert!(workflow.contains("cargo xtask test-db ${{ matrix.backend }}"));
        for backend in DbBackend::value_variants() {
            let name = backend
                .to_possible_value()
                .map(|value| value.get_name().to_owned())
                .unwrap_or_default();
            assert!(
                workflow.contains(&format!("- {name}\n")),
                "the matrix lists {name}"
            );
        }
    }

    /// The release binary is built early in `ci`, with the arguments the Dockerfile uses, so
    /// a failure only an optimised build shows (such as an async state machine past the
    /// compiler's query depth) fails fast instead of inside the end-to-end image build.
    #[test]
    fn ci_builds_the_release_binary_as_the_image_does_early() {
        let steps = Task::Ci.steps();
        let release = position(&steps, &RELEASE_BUILD);
        assert!(
            release < position(&steps, &TEST_RUST),
            "before the long tests"
        );
        assert!(
            release < position(&steps, &E2E_UP),
            "before the image build"
        );
        let dockerfile =
            std::fs::read_to_string(repo_root().join("Dockerfile")).unwrap_or_default();
        let command = format!("cargo {}", RELEASE_BUILD.args.join(" "));
        assert!(
            dockerfile.contains(&command),
            "the Dockerfile runs `{command}`"
        );
    }

    /// `ci` checks the release binary's graph for test-only features, beside the release build,
    /// through the subcommand that does it.
    #[test]
    fn ci_checks_the_release_graph_for_test_only_features() {
        let steps = Task::Ci.steps();
        let check = position(&steps, &RELEASE_FEATURES);
        assert_eq!(check, position(&steps, &RELEASE_BUILD) + 1);
        assert_eq!(RELEASE_FEATURES.args[0], "xtask");
        let parsed = Cli::try_parse_from(
            std::iter::once("xtask").chain(RELEASE_FEATURES.args[1..].iter().copied()),
        )
        .expect("a subcommand of this tool");
        assert!(matches!(parsed.task, Task::ReleaseFeatures));
    }

    #[test]
    fn the_keys_of_a_release_are_checked_as_it_is_built() {
        let parsed = Cli::try_parse_from(["xtask", "release-keys"]).expect("a subcommand");
        assert_eq!(parsed.task.steps(), [RELEASE_KEYS]);
        // The image is built with the same switch, and passes it on.
        let image = include_str!("../../Dockerfile");
        assert!(image.contains("ARG CORLITH_RELEASE=\n"));
        assert!(image.contains("CORLITH_RELEASE=\"$CORLITH_RELEASE\" cargo build --release"));
    }

    /// What `corlith setup` writes outlives the container, and no compose file of ours loses the
    /// settings it gives: it gives all of them by the environment.
    #[test]
    fn the_image_keeps_its_settings_file_in_its_volume() {
        let image = include_str!("../../Dockerfile");
        let (_, runtime) = image
            .split_once(" AS runtime\n")
            .expect("the runtime stage");
        assert!(runtime.contains("CORLITH_SETTINGS_FILE=/app/storage/corlith.toml"));
        assert!(runtime.contains("VOLUME [\"/app/storage\"]"));
        for file in ["compose.yaml", E2E_COMPOSE, E2E_SQLITE_COMPOSE] {
            let compose = std::fs::read_to_string(repo_root().join(file)).expect("compose");
            assert!(!compose.contains("corlith.toml"), "{file}");
            assert!(!compose.contains("CORLITH_SETTINGS_FILE"), "{file}");
        }
    }

    fn position(steps: &[Step], wanted: &Step) -> usize {
        steps
            .iter()
            .position(|step| step == wanted)
            .unwrap_or_else(|| panic!("{wanted:?} missing"))
    }

    #[test]
    fn the_example_plugin_is_packaged_with_the_cli_after_the_wasm_build() {
        for task in [
            Task::PackagePlugins,
            Task::E2e {
                db: E2eDb::Postgres,
            },
            Task::Ci,
        ] {
            let steps = task.steps();
            let order = [PLUGINS, KEYGEN, PACK_HELLO, VERIFY_HELLO].map(|s| position(&steps, &s));
            assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{task:?}");
        }
        for step in [KEYGEN, PACK_HELLO, VERIFY_HELLO] {
            assert_eq!(
                &step.args[..6],
                ["run", "--quiet", "--package", "corlith-cli", "--", "plugin"]
            );
        }
        // The key is reused, never regenerated, and the package goes where the spec looks.
        assert!(KEYGEN.args.contains(&"--keep-existing"));
        assert!(PACK_HELLO.args.contains(&"target/plugins/hello.tar.gz"));
        assert!(
            std::fs::read_to_string(repo_root().join("frontend/e2e/plugins.spec.ts"))
                .is_ok_and(|spec| spec.contains("../target/plugins/hello.tar.gz"))
        );
    }

    #[test]
    fn e2e_runs_against_a_fresh_stack_and_always_tears_it_down() {
        for task in [
            Task::E2e {
                db: E2eDb::Postgres,
            },
            Task::Ci,
        ] {
            let steps = task.steps();
            let (down, up, e2e) = (
                position(&steps, &E2E_DOWN),
                position(&steps, &E2E_UP),
                position(&steps, &E2E),
            );
            assert!(down < up && up < e2e, "{task:?}");
            assert!(
                position(&steps, &PACK_HELLO) < up,
                "the stack trusts the dev key"
            );
            assert!(position(&steps, &PLAYWRIGHT_BROWSERS) < e2e);
            assert_eq!(task.cleanup(), [E2E_DOWN], "{task:?}");
        }
        assert!(E2E_UP.args.contains(&"--wait") && E2E_UP.args.contains(&"--build"));
        assert!(E2E_DOWN.args.contains(&"--volumes"));
        assert!(Task::Lint.cleanup().is_empty());
        assert_eq!(Task::Dev.steps(), [UP, DEV]);
    }

    /// Seventh review X12: the e2e stacks publish no ledger key; each run makes its own.
    #[test]
    fn x12_the_e2e_ledger_key_is_made_per_run() {
        let key = e2e_ledger_key();
        assert_eq!(key.len(), 64);
        assert!(key.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(key, e2e_ledger_key(), "one key per run");
        for file in [E2E_COMPOSE, E2E_SQLITE_COMPOSE] {
            let text = std::fs::read_to_string(repo_root().join(file)).unwrap_or_default();
            assert!(
                text.contains(&format!("${{{E2E_LEDGER_KEY_VAR}:?")),
                "{file} reads the key, required"
            );
            assert!(!text.contains("e2e0e2e0"), "{file} publishes no key");
            assert!(
                text.contains("TEST ONLY"),
                "{file} says it is for tests only"
            );
        }
    }

    /// Both stacks browse the catalogue made for them, checked with its key, from a folder.
    #[test]
    fn both_e2e_stacks_browse_a_catalogue_of_their_own() {
        for db in [E2eDb::Postgres, E2eDb::Sqlite] {
            let steps = Task::E2e { db }.steps();
            let order =
                [KEYGEN, KEYGEN_LIST, PACK_LISTED, BUILD_LIST].map(|s| position(&steps, &s));
            assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{db:?}");
        }
        assert!(BUILD_LIST.args.contains(&E2E_LIST));
        for file in [E2E_COMPOSE, E2E_SQLITE_COMPOSE] {
            let text = std::fs::read_to_string(repo_root().join(file)).unwrap_or_default();
            assert!(text.contains(&format!("${{{E2E_LIST_KEY_VAR}:?")), "{file}");
            assert!(
                text.contains(&format!("./{E2E_LIST}:/app/catalogue:ro")),
                "{file}"
            );
        }
    }

    #[test]
    fn both_e2e_stacks_catch_mail_and_serve_a_closed_site() {
        for (file, up) in [(E2E_COMPOSE, E2E_UP), (E2E_SQLITE_COMPOSE, E2E_SQLITE_UP)] {
            let text = std::fs::read_to_string(repo_root().join(file)).unwrap_or_default();
            assert!(
                text.contains("  mail:\n    image: axllent/mailpit"),
                "{file}"
            );
            assert!(
                text.contains("\"127.0.0.1:18269:8025\""),
                "{file}: the catcher's API, localhost only"
            );
            assert!(
                text.contains("CORLITH_ACCOUNTS__REGISTRATION: open"),
                "{file}"
            );
            assert!(text.contains("  app-closed:\n"), "{file}");
            assert!(text.contains("\"127.0.0.1:8081:8080\""), "{file}");
            assert!(
                up.args.contains(&"app-closed"),
                "{file}: the closed site is started"
            );
            assert!(text.contains("\"127.0.0.1:18281:8080\""), "{file}");
            assert!(
                up.args.contains(&"setup"),
                "{file}: the new site is started"
            );
        }
    }

    #[test]
    fn e2e_on_sqlite_runs_the_single_container_stack() {
        let task = Task::E2e { db: E2eDb::Sqlite };
        let steps = task.steps();
        let (down, up, e2e) = (
            position(&steps, &E2E_SQLITE_DOWN),
            position(&steps, &E2E_SQLITE_UP),
            position(&steps, &E2E_ON_SQLITE),
        );
        assert!(down < up && up < e2e);
        assert!(!steps.contains(&E2E_UP), "not the Postgres stack");
        let spec = std::fs::read_to_string(repo_root().join("frontend/e2e/ssr.spec.ts"))
            .unwrap_or_default();
        assert!(
            spec.contains("process.env.E2E_COMPOSE_FILE"),
            "the SSR spec follows it"
        );
        assert!(
            repo_root()
                .join("frontend")
                .join(E2E_ON_SQLITE.env[0].1)
                .is_file()
        );
        assert_eq!(task.cleanup(), [E2E_SQLITE_DOWN]);
        // No database service, no database URL: the default SQLite file in the volume.
        let compose = std::fs::read_to_string(repo_root().join(E2E_SQLITE_COMPOSE))
            .expect("compose.e2e.sqlite.yaml");
        assert!(!compose.contains("DATABASE__URL"));
        assert!(!compose.contains("postgres"));
        assert!(compose.contains("data:/app/storage"));
        let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml"))
            .unwrap_or_default();
        assert!(workflow.contains("cargo xtask e2e --db ${{ matrix.db }}"));
    }

    /// The nightly run does all that `cargo xtask ci` does, in several jobs: one holds the checks,
    /// and the browser suite is shared out by `E2E_PART` (`frontend/playwright.config.ts`), on both
    /// databases where the site is needed, and in every engine.
    #[test]
    fn the_jobs_of_the_nightly_run_leave_no_part_of_ci_out() {
        let whole = Task::Ci.steps();
        let checks = Task::Checks.steps();
        assert_eq!(whole[..checks.len()], checks);
        let rest = &whole[checks.len()..];
        let browsers = Task::E2e {
            db: E2eDb::Postgres,
        }
        .steps();
        assert!(rest.contains(&E2E) && rest.iter().all(|step| browsers.contains(step)));

        let jobs = jobs("ci.yml");
        let job = |name: &str| {
            let found = jobs.iter().find(|(job, _)| job == name);
            found.map(|(_, text)| text.as_str()).expect(name)
        };
        assert!(job("ci").contains("- run: cargo xtask checks\n"));
        assert!(job("coverage").contains("- run: cargo xtask coverage\n"));
        assert!(job("page-weight").contains("- run: cargo xtask perf\n"));
        let site = job("e2e");
        assert!(site.contains("          - postgres\n") && site.contains("          - sqlite\n"));
        assert!(site.contains("E2E_PART: site\n"));
        let designer = job("e2e-designer");
        assert!(designer.contains("E2E_PART: designer-${{ matrix.engine }}\n"));
        let config = std::fs::read_to_string(repo_root().join("frontend/playwright.config.ts"))
            .expect("playwright.config.ts");
        for engine in ["chromium", "webkit", "firefox"] {
            assert!(designer.contains(&format!("          - {engine}\n")));
            assert!(config.contains(&format!("{{ name: \"{engine}\", ")));
        }
        assert_eq!(config.matches("{ name: \"").count(), 3, "another engine");
        for name in ["e2e", "e2e-designer"] {
            assert!(job(name).contains("fail-fast: false"), "{name}");
        }
    }

    #[test]
    fn cleanup_runs_after_success_and_after_failure() {
        let (a, b, c) = (
            step(".", "a", &[]),
            step(".", "b", &[]),
            step(".", "c", &[]),
        );
        let mut ran = Vec::new();
        let result = execute(&[a.clone(), b.clone()], std::slice::from_ref(&c), |s| {
            ran.push(s.program);
            if s.program == "a" {
                Err("a failed".to_owned())
            } else {
                Ok(())
            }
        });
        assert_eq!(result, Err("a failed".to_owned()));
        assert_eq!(ran, ["a", "c"], "b is skipped, cleanup still runs");

        ran.clear();
        let result = execute(&[a, b], &[c], |s| {
            ran.push(s.program);
            if s.program == "c" {
                Err("c failed".to_owned())
            } else {
                Ok(())
            }
        });
        assert_eq!(
            result,
            Err("c failed".to_owned()),
            "a failing cleanup fails the task"
        );
        assert_eq!(ran, ["a", "b", "c"]);
    }

    #[test]
    fn app_ports_are_published_on_loopback_only() {
        for file in [
            "compose.yaml",
            "compose.e2e.yaml",
            "compose.e2e.sqlite.yaml",
        ] {
            let text = std::fs::read_to_string(repo_root().join(file)).unwrap_or_default();
            // Port mappings are the only quoted list items with a colon in these files.
            let ports: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|line| line.starts_with("- \"") && line.contains(':'))
                .collect();
            assert!(!ports.is_empty(), "{file}");
            for line in ports {
                assert!(line.starts_with("- \"127.0.0.1:"), "{file}: {line}");
            }
        }
    }

    /// The instructions (comments left out) of the runtime (default) stage of the
    /// Dockerfile.
    fn runtime_stage(dockerfile: &str) -> String {
        dockerfile
            .split_once("AS runtime")
            .map(|(_, stage)| stage)
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_image_defaults_to_production_and_development_is_explicit() {
        let dockerfile =
            std::fs::read_to_string(repo_root().join("Dockerfile")).unwrap_or_default();
        let runtime = runtime_stage(&dockerfile);
        assert!(
            runtime.contains("CORLITH_APP__ENVIRONMENT=production"),
            "the runtime image runs in production mode unless told otherwise"
        );
        // The runtime stage is the last one, so `docker build .` produces it.
        assert!(!runtime.contains("\nFROM "), "runtime is the final stage");
        // Nothing in the image weakens production: no development settings baked in.
        for unsafe_setting in ["ALLOW_UNSIGNED", "DEV_SERVER_URL", "=development"] {
            assert!(!runtime.contains(unsafe_setting), "{unsafe_setting}");
        }
        let compose = std::fs::read_to_string(repo_root().join("compose.yaml")).unwrap_or_default();
        let app = compose
            .split_once("\n  app:\n")
            .map(|(_, rest)| rest)
            .and_then(|rest| rest.split("\n  workspace:\n").next())
            .unwrap_or_default();
        assert!(
            app.contains("CORLITH_APP__ENVIRONMENT: development"),
            "the dev profile says it is development"
        );
        let e2e = std::fs::read_to_string(repo_root().join(E2E_COMPOSE)).unwrap_or_default();
        assert!(e2e.contains("CORLITH_APP__ENVIRONMENT: production"));
        assert!(!e2e.contains("CORLITH_APP__ENVIRONMENT: development"));
    }

    #[test]
    fn every_step_directory_is_inside_the_repository() {
        let all = [
            Task::Up,
            Task::Down,
            Task::Dev,
            Task::Plugins,
            Task::PackagePlugins,
            Task::E2e {
                db: E2eDb::Postgres,
            },
            Task::Ci,
            Task::Coverage,
            Task::TestDb { backend: None },
            Task::Audit,
        ];
        for step in all
            .iter()
            .flat_map(|task| [task.steps(), task.cleanup()].concat())
        {
            assert!(!step.dir.contains(".."), "{step:?}");
            assert!(Path::new(step.dir).is_relative(), "{step:?}");
        }
        assert!(repo_root().join("Cargo.toml").exists());
    }

    #[test]
    fn a_lock_file_behind_its_manifest_is_found() {
        assert!(Task::Checks.steps().contains(&LOCKS));
        let folders = lock_folders(&repo_root()).expect("git lists them");
        for krate in FUZZ_CRATES {
            assert!(folders.iter().any(|folder| folder == krate.dir));
        }
        for left_out in LOCKS_OF_IMAGES {
            assert!(folders.iter().any(|folder| folder == left_out));
            let manifest = repo_root().join(left_out).join("Cargo.toml");
            let manifest = std::fs::read_to_string(manifest).expect("a manifest");
            assert!(manifest.contains("path = \"/opt/corlith/sdk\""));
        }

        let folder = std::env::temp_dir().join(format!("corlith-locks-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("src")).expect("a folder");
        std::fs::write(folder.join("src/lib.rs"), "").expect("written");
        let manifest = |version: &str| {
            let text = format!(
                "[package]\nname = \"held\"\nversion = \"{version}\"\nedition = \"2024\"\n\n\
                 [workspace]\n"
            );
            std::fs::write(folder.join("Cargo.toml"), text).expect("written");
        };
        manifest("1.0.0");
        let lock = "version = 4\n\n[[package]]\nname = \"held\"\nversion = \"1.0.0\"\n";
        std::fs::write(folder.join("Cargo.lock"), lock).expect("written");
        let current = lock_is_current(&folder);
        manifest("1.1.0");
        let behind = lock_is_current(&folder);
        let after = std::fs::read_to_string(folder.join("Cargo.lock")).expect("still there");
        std::fs::remove_dir_all(&folder).expect("removed");
        assert_eq!(current, Ok(()));
        assert!(behind.expect_err("behind").contains("--locked"));
        assert_eq!(after, lock, "nothing is written");
    }

    #[test]
    fn audit_checks_every_rust_workspace_and_the_frontend() {
        let steps = Task::Audit.steps();
        assert_eq!(steps[0], DENY);
        for manifest in [
            "examples/plugins/Cargo.toml",
            "crates/corlith-plugin/fuzz/Cargo.toml",
            "crates/corlith-media/fuzz/Cargo.toml",
            "crates/corlith-text/fuzz/Cargo.toml",
            "crates/corlith-design/fuzz/Cargo.toml",
        ] {
            assert!(
                steps.iter().any(|step| step.args.contains(&manifest)),
                "{manifest} is not audited"
            );
        }
        assert!(steps.contains(&NPM_AUDIT));
        assert!(NPM_AUDIT.args.contains(&"--omit=dev"));
        assert!(NPM_AUDIT.args.contains(&"--audit-level=high"));
        // The full tree is a report: never one of the failing steps.
        assert_eq!(Task::Audit.advisory(), [NPM_AUDIT_FULL]);
        assert!(!steps.contains(&NPM_AUDIT_FULL));
        assert!(Task::Lint.advisory().is_empty());
        assert!(repo_root().join("deny.toml").is_file());
        let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml"))
            .unwrap_or_default();
        assert!(workflow.contains("cargo xtask audit"), "CI runs the audit");
    }

    #[test]
    fn fuzz_targets_match_the_fuzz_crates_and_the_workflow() {
        let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/fuzz.yml"))
            .unwrap_or_default();
        let mut seen = std::collections::BTreeSet::new();
        for krate in FUZZ_CRATES {
            let manifest = std::fs::read_to_string(repo_root().join(krate.dir).join("Cargo.toml"))
                .unwrap_or_default();
            assert_eq!(
                manifest.matches("[[bin]]").count(),
                krate.targets.len(),
                "{}",
                krate.dir
            );
            for target in krate.targets {
                assert!(seen.insert(*target), "{target} is a target of two crates");
                assert!(
                    manifest.contains(&format!("name = \"{target}\"")),
                    "{target}"
                );
                // Every target is fuzzed in CI, in its own crate.
                assert!(
                    workflow.contains(&format!(
                        "- target: {target}\n            dir: {}\n",
                        krate.dir
                    )),
                    "{target} not fuzzed in CI"
                );
                assert!(
                    repo_root()
                        .join(krate.dir)
                        .join(format!("fuzz_targets/{target}.rs"))
                        .is_file()
                );
            }
        }
        assert!(workflow.contains("cargo xtask fuzz ${{ matrix.target }}"));
        assert!(workflow.contains("workspaces: ${{ matrix.dir }}"));
        let platform = "x86_64-unknown-linux-gnu";
        let args = fuzz_args("unpack", platform, 42);
        assert_eq!(
            &args[..6],
            ["+nightly", "fuzz", "run", "--target", platform, "unpack"]
        );
        let version = "rustc 1.103.0-nightly\nbinary: rustc\nhost: x86_64-unknown-linux-gnu\n";
        assert_eq!(host_platform(version), Some(platform));
        assert_eq!(host_platform(""), None);
        assert!(args.contains(&"-max_total_time=42".to_owned()));
        let unknown = fuzz(&repo_root(), Some("nope"), 1, false);
        assert!(unknown.is_err_and(|message| message.contains("unknown fuzz target")));
        assert_eq!(
            fuzz_crate_of("svg").map(|krate| krate.dir),
            Some("crates/corlith-media/fuzz")
        );
        assert_eq!(
            fuzz_crate_of("sanitise").map(|krate| krate.dir),
            Some("crates/corlith-text/fuzz")
        );
        assert_eq!(
            fuzz_crate_of("design_document").map(|krate| krate.dir),
            Some("crates/corlith-design/fuzz")
        );
        assert!(
            Task::Fuzz {
                target: None,
                seconds: 1
            }
            .steps()
            .is_empty()
        );
    }

    /// The media crate's hostile-image corpus (`tests/hostile_images.rs`, measured at the
    /// allocator) and the codec cost-model checks (`tests/review4.rs`) run in the routine
    /// checks: `cargo xtask test-rust` and `ci` run the whole workspace's tests, nothing
    /// excludes the media crate or ignores those tests, and CI runs them once more under a
    /// memory cgroup (eighth review, media precondition 7).
    #[test]
    fn the_hostile_image_tests_run_in_the_routine_checks() {
        assert!(Task::TestRust.steps().contains(&TEST_RUST));
        assert!(Task::Ci.steps().contains(&TEST_RUST));
        assert!(TEST_RUST.args.contains(&"--workspace"));
        assert!(!TEST_RUST.args.contains(&"--exclude"));
        for test in ["hostile_images", "review4"] {
            let source = std::fs::read_to_string(
                repo_root()
                    .join("crates/corlith-media/tests")
                    .join(format!("{test}.rs")),
            )
            .unwrap_or_default();
            assert!(!source.is_empty(), "{test} exists");
            assert!(!source.contains("#[ignore"), "{test} has ignored tests");
        }
        let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml"))
            .unwrap_or_default();
        assert!(workflow.contains("hostile-images:"));
        assert!(workflow.contains("MemoryMax="));
        assert!(workflow.contains("--test hostile_images --test review4"));
    }

    /// Every file that names an image the tests or CI build from or run.
    fn image_files() -> Vec<String> {
        let mut files = vec!["Dockerfile".to_owned()];
        for (dir, suffix) in [("docker", "Dockerfile"), (".", ".yaml")] {
            let mut found: Vec<String> = std::fs::read_dir(repo_root().join(dir))
                .expect("a directory of the repository")
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| name.ends_with(suffix))
                .filter(|name| suffix != ".yaml" || name.starts_with("compose"))
                .map(|name| match dir {
                    "." => name,
                    _ => format!("{dir}/{name}"),
                })
                .collect();
            found.sort();
            files.extend(found);
        }
        files
    }

    /// The registry images `text` (a Dockerfile or a compose file) names, the frontend of a
    /// Dockerfile's `syntax` line among them. Build stages and the images built here are not.
    fn images_named(text: &str) -> Vec<&str> {
        let mut stages = Vec::new();
        let mut images = Vec::new();
        for line in text.lines().map(str::trim) {
            if let Some(image) = line.strip_prefix("# syntax=") {
                images.push(image);
            } else if let Some(from) = line.strip_prefix("FROM ") {
                let mut words = from.split_whitespace();
                let image = words.next().unwrap_or_default();
                // `scratch` is the empty image: there is nothing to pin.
                if !stages.contains(&image) && image != "scratch" {
                    images.push(image);
                }
                if words.next() == Some("AS") {
                    stages.extend(words.next());
                }
            } else if let Some(image) = line.strip_prefix("image: ")
                && !(image.starts_with("corlith") && image.ends_with(":latest"))
            {
                images.push(image);
            }
        }
        images
    }

    /// Forty-ninth review AP11: each image is named by tag and by the digest of what the tag
    /// stood for, and by the same digest everywhere (some files are not among those the
    /// update tool reads: this fails until they follow).
    #[test]
    fn images_are_pinned_to_digests() {
        let mut pins = std::collections::BTreeMap::new();
        for file in image_files() {
            let text = std::fs::read_to_string(repo_root().join(&file)).expect("readable");
            for image in images_named(&text) {
                let (name, digest) = image
                    .split_once("@sha256:")
                    .unwrap_or_else(|| panic!("{file}: `{image}` is not pinned to a digest"));
                assert!(
                    digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()),
                    "{file}: `{image}` has no digest"
                );
                assert!(
                    name.contains(':') && !name.contains('$'),
                    "{file}: `{image}` has no literal tag"
                );
                let first = pins.entry(name.to_owned()).or_insert(digest.to_owned());
                assert_eq!(first, digest, "{file}: `{name}` differs between files");
            }
        }
        assert!(pins.len() >= 10, "{pins:?}");
    }

    /// The image the tests run beside the sandbox is made from a pinned Dockerfile; xtask runs no
    /// image by tag alone.
    #[test]
    fn the_other_image_is_made_from_its_pinned_dockerfile() {
        assert_eq!(OTHER_IMAGE.args[0], "build");
        let file = OTHER_IMAGE
            .args
            .iter()
            .skip_while(|arg| **arg != "--file")
            .nth(1)
            .expect("a Dockerfile");
        let text = std::fs::read_to_string(repo_root().join(file)).expect("readable");
        let images = images_named(&text);
        assert_eq!(images.len(), 1, "{images:?}");
        assert!(images[0].contains("@sha256:"), "{images:?}");
    }

    #[test]
    fn image_digests_are_kept_updated() {
        let config = std::fs::read_to_string(repo_root().join(".github/dependabot.yml"))
            .expect("dependabot.yml");
        for ecosystem in ["docker", "docker-compose"] {
            assert!(
                config.contains(&format!("package-ecosystem: {ecosystem}\n"))
                    || config.contains(&format!("package-ecosystem: {ecosystem}\r\n")),
                "{ecosystem}"
            );
        }
    }

    /// Forty-ninth review AP10 and AP12: the cgroup step says `pipefail` itself and leaves
    /// what becomes public to the one reader of logs.
    #[test]
    fn the_cgroup_step_reports_through_the_log_reader() {
        let workflow =
            std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).expect("ci.yml");
        let step = workflow
            .split_once("name: Hostile images under a memory cgroup")
            .and_then(|(_, rest)| rest.split_once("  e2e:"))
            .map(|(step, _)| step)
            .expect("the step");
        assert!(step.contains("set -o pipefail"));
        assert!(step.contains("cargo xtask annotate-log"));
        assert!(!step.contains("::error"), "no annotation is made in shell");
        // Fiftieth review AQ10: the runner obeys nothing in the run's output, and reads commands
        // again, on a line of its own, before the annotation and on the way out alike.
        let order: Vec<usize> = [
            "stop=\"$(openssl rand -hex 16)\"",
            "echo \"::stop-commands::$stop\"",
            "sudo systemd-run",
            "| tee \"$log\" || failed=$?",
            "printf '\\n::%s::\\n' \"$stop\"",
            "cargo xtask annotate-log",
        ]
        .iter()
        .map(|part| {
            assert_eq!(step.matches(part).count(), 1, "{part}");
            step.find(part).unwrap_or_default()
        })
        .collect();
        assert!(order.is_sorted(), "{order:?}");
        assert!(!step.contains("export"), "the run is not told the token");
    }

    /// `sudo` hands on nothing of the job's environment. With other settings than those the tests
    /// were built with, cargo built everything anew inside the cgroup, where the compiler was
    /// killed for its memory before any test ran.
    #[test]
    fn the_cgroup_step_builds_with_the_settings_of_the_job() {
        let workflow =
            std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).expect("ci.yml");
        let step = workflow
            .split_once("name: Hostile images under a memory cgroup")
            .and_then(|(_, rest)| rest.split_once("  e2e:"))
            .map(|(step, _)| step)
            .expect("the step");
        let (before, run) = step.split_once("sudo systemd-run").expect("the run");
        assert!(before.contains("for name in $(compgen -e CARGO_); do"));
        assert!(before.contains("settings+=(\"--setenv=$name=${!name}\")"));
        assert!(run.contains("\"${settings[@]}\""));
    }

    /// The jobs of a workflow: each one's name with its text, comments left out.
    fn jobs(file: &str) -> Vec<(String, String)> {
        let text =
            std::fs::read_to_string(repo_root().join(".github/workflows").join(file)).expect(file);
        let mut jobs: Vec<(String, String)> = Vec::new();
        for line in text
            .lines()
            .skip_while(|line| *line != "jobs:")
            .skip(1)
            .filter(|line| !line.trim_start().starts_with('#'))
        {
            if let Some(name) = line
                .strip_prefix("  ")
                .and_then(|rest| rest.strip_suffix(':'))
                .filter(|name| !name.starts_with(' '))
            {
                jobs.push((name.to_owned(), String::new()));
            } else if let Some((_, job)) = jobs.last_mut() {
                job.push_str(line);
                job.push('\n');
            }
        }
        assert!(!jobs.is_empty(), "{file}");
        jobs
    }

    /// A push runs the quick jobs alone, and so does a pull request of the update tool; every
    /// night, and for any other pull request, everything runs, in a queue of its own: a run
    /// waiting for its turn gives way to the next of its queue.
    #[test]
    fn everything_runs_every_night_and_a_push_runs_the_quick_jobs() {
        let workflow =
            std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).expect("ci.yml");
        for trigger in [
            "  push:",
            "  pull_request:",
            "  schedule:",
            "  workflow_dispatch:",
        ] {
            assert!(workflow.lines().any(|line| line == trigger), "{trigger}");
        }
        assert!(workflow.contains("group: ci-${{ github.event_name }}-${{ github.ref }}"));
        let jobs = jobs("ci.yml");
        let when = |condition: Option<&str>| -> Vec<&str> {
            jobs.iter()
                .filter(|(_, job)| {
                    job.lines().find_map(|l| l.strip_prefix("    if: ")) == condition
                })
                .map(|(name, _)| name.as_str())
                .collect()
        };
        assert_eq!(
            when(Some(
                "github.event_name == 'push' || github.event.pull_request.user.login == \
                 'dependabot[bot]'"
            )),
            ["quick", "quick-db", "quick-image"]
        );
        assert_eq!(
            when(Some(
                "github.event_name != 'push' && github.event.pull_request.user.login != \
                 'dependabot[bot]'"
            )),
            ["ci", "coverage", "db", "e2e", "e2e-designer", "page-weight"]
        );
        assert_eq!(when(None), ["hostile-images", "audit"]);
        let quick: String = jobs
            .iter()
            .filter(|(name, _)| name.starts_with("quick"))
            .map(|(_, job)| job.as_str())
            .collect();
        for run in ["lint", "test-frontend", "test-db sqlite"] {
            assert!(
                quick.contains(&format!("- run: cargo xtask {run}\n")),
                "{run}"
            );
        }
        assert!(quick.contains("docker build --target runtime .\n"));
    }

    /// Fifty-second review AS1: `actions/setup-node` registers three problem matchers, with which
    /// the runner makes a public annotation of any line of output shaped like an error of
    /// TypeScript or ESLint. Every job that uses it removes them before anything else runs, where
    /// the runner reads commands.
    ///
    /// Which they are was read in the action's source at the commit named here, its `.github`
    /// directory and what `src/main.ts` registers of it. Before another commit is written here,
    /// read them there again: a matcher added or renamed is one the workflows leave on (fifty-fifth
    /// review AV8).
    #[test]
    fn no_problem_matcher_reads_the_output_of_a_job() {
        const READ_AT: &str = "actions/setup-node@8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce ";
        let mut found = 0;
        for file in ["ci.yml", "fuzz.yml", "release.yml"] {
            for (name, job) in jobs(file) {
                for (at, _) in job.match_indices("actions/setup-node@") {
                    found += 1;
                    let after = &job[at..];
                    assert!(
                        after.starts_with(READ_AT),
                        "{file}, {name}: read the matchers of this commit of setup-node first"
                    );
                    let next = after
                        .split_once("\n      - ")
                        .map(|(_, rest)| rest.split("\n      - ").next().unwrap_or(rest))
                        .unwrap_or_default();
                    for owner in ["tsc", "eslint-stylish", "eslint-compact"] {
                        assert!(
                            next.contains(&format!(
                                "\n          echo \"::remove-matcher owner={owner}::\""
                            )),
                            "{file}, {name}: the step after setup-node leaves `{owner}`"
                        );
                    }
                    assert!(!next.contains("stop-commands") && !next.contains("fenced.sh"));
                }
                assert!(!job.contains("add-matcher"), "{file}, {name}");
            }
        }
        assert!(found >= 3, "setup-node is used in {found} jobs");
    }

    /// The lines of a `job` in which cargo prints where the runner obeys: cargo stands anywhere in
    /// them, by whatever path, and neither runs through `.github/fenced.sh`, nor inside a fence the
    /// step made itself, nor is `cargo xtask` once that is built (fifty-fifth review AV8). It may
    /// be called `cargo.exe`, or be what a variable falls back to (fifty-eighth review AY7), and in
    /// any case, since some runners' file systems do not tell `Cargo` from `cargo`; the fence is run
    /// by `bash` itself, not by a program whose name ends like that (sixtieth review BA7). A
    /// program that runs cargo itself is not seen, nor one that a variable alone names.
    fn unfenced_cargo(job: &str) -> Vec<String> {
        const FENCED: &str = "bash .github/fenced.sh ";
        let of_word = |c: char| c.is_ascii_alphanumeric() || "_-./".contains(c);
        let (mut built, mut inside) = (false, false);
        let mut found = Vec::new();
        for line in job.lines() {
            // A step's fence is its own.
            inside &= !line.starts_with("      - ");
            let line = line.trim_start_matches([' ', '-']);
            if line.starts_with("name: ") {
                continue;
            }
            let line = line.trim_start_matches("run: ");
            if line == "echo \"::stop-commands::$stop\"" {
                inside = true;
            } else if line == "printf '\\n::%s::\\n' \"$stop\"" {
                inside = false;
            }
            // In ASCII, so every place in it is the same one in the line.
            let small = line.to_ascii_lowercase();
            for (at, _) in small.match_indices("cargo") {
                let (before, after) = (&line[..at], &small[at + "cargo".len()..]);
                let after = after.strip_prefix(".exe").unwrap_or(after);
                let start = before.rfind(|c| !of_word(c)).map_or(0, |at| at + 1);
                // `${CARGO:-cargo}`, `${CARGO-cargo}`, and the same with `=`.
                let fallback = before.rfind("${").is_some_and(|at| {
                    let name = before[at + 2..].trim_end_matches(['-', '=', ':']);
                    !before.ends_with(name) && name.chars().all(|c| c.is_alphanumeric() || c == '_')
                });
                // The name of a variable, not a program: `$CARGO`, `${CARGO:-cargo}`, `CARGO=cargo`.
                // In `{cargo,} test` it is a program, whatever variable stands before it.
                let variable =
                    before.ends_with('$') || before.ends_with("${") || after.starts_with('=');
                let program = !variable
                    && (before[start..].is_empty() || before.ends_with('/') || fallback)
                    && !after.starts_with(of_word);
                let fenced = before
                    .strip_suffix(FENCED)
                    .is_some_and(|ahead| !ahead.ends_with(of_word))
                    || (built && before[start..].is_empty() && after.starts_with(" xtask "));
                if program && !fenced && !inside {
                    found.push(line.to_owned());
                }
            }
            built |= line == format!("{FENCED}cargo build --package xtask");
        }
        found
    }

    /// Fifty-fifth review AV8: cargo is seen wherever it stands in a command.
    #[test]
    fn an_unfenced_cargo_is_seen_anywhere_in_a_command() {
        const BUILT: &str = "      - run: bash .github/fenced.sh cargo build --package xtask\n";
        for command in [
            "cargo test",
            "cd frontend && cargo test",
            "sudo cargo test",
            "RUSTFLAGS=-g cargo test",
            "~/.cargo/bin/cargo test",
            "\"$(command -v cargo)\" test",
            "if true; then cargo test; fi",
            "echo $(cargo --version)",
            "cargo +nightly xtask ci",
            "cargo",
            "bash .github/fenced.sh cargo build && cargo test",
            "cargo xtask ci && cargo test",
            "${CARGO:-cargo} test",
            "\"${CARGO-cargo}\" test",
            "${CARGO:=cargo} xtask ci",
            "cargo.exe test",
            "/c/Users/runner/.cargo/bin/cargo.exe test",
            "${CARGO:-~/.cargo/bin/cargo.exe} test",
            "Cargo test",
            "cargo.EXE test",
            "/c/Users/runner/.cargo/bin/CARGO.exe test",
            "notbash .github/fenced.sh cargo test",
            "./bash .github/fenced.sh cargo test",
            "my-bash .github/fenced.sh cargo test",
            "{cargo,} test",
            "cd $HOME && {cargo,} test",
        ] {
            for step in [
                format!("{BUILT}      - run: {command}\n"),
                format!("{BUILT}      - name: x\n        run: |\n          {command}\n"),
            ] {
                assert_eq!(unfenced_cargo(&step), [command], "{step}");
            }
        }
        for command in [
            "cargo xtask ci",
            "cd x && cargo xtask ci",
            "bash .github/fenced.sh cargo test",
            "cd x && bash .github/fenced.sh cargo test",
            "ls ~/.cargo ~/.cargo/bin cargo-deny Cargo.toml",
            "ls ${DIR:-x}-cargo cargo.executable",
            "echo ${CARGO} \"$CARGO\" ${CARGO:-x}",
        ] {
            let step = format!("{BUILT}      - run: {command}\n");
            assert_eq!(unfenced_cargo(&step), Vec::<String>::new());
        }
        assert_eq!(unfenced_cargo("      - run: cargo xtask ci\n").len(), 1);
        // A fence ends where it is ended, and with its step.
        let fence =
            "      - run: |\n          echo \"::stop-commands::$stop\"\n          cargo test\n";
        assert_eq!(unfenced_cargo(fence), Vec::<String>::new());
        for after in [
            "          printf '\\n::%s::\\n' \"$stop\"\n          cargo test\n",
            "      - run: cargo test\n",
        ] {
            assert_eq!(unfenced_cargo(&format!("{fence}{after}")), ["cargo test"]);
        }
    }

    /// Fifty-second review AS6: a workflow runs cargo itself only behind the fence of
    /// `.github/fenced.sh` (or the cgroup step's own), and what building this program prints
    /// comes before the first use of it.
    #[test]
    fn cargo_outside_xtask_is_fenced() {
        for file in ["ci.yml", "fuzz.yml", "release.yml"] {
            for (name, job) in jobs(file) {
                assert_eq!(unfenced_cargo(&job), Vec::<String>::new(), "{file}, {name}");
            }
        }
        let script = std::fs::read_to_string(repo_root().join(".github/fenced.sh"))
            .expect("fenced.sh")
            .replace("\r\n", "\n");
        let order: Vec<usize> = [
            "\nstop=\"$(openssl rand -hex 16)\" || exit 1\n",
            "\necho \"::stop-commands::$stop\"\n",
            "\n\"$@\" 2>&1 || status=$?\n",
            "\nprintf '\\n::%s::\\n' \"$stop\"\n",
            "\nexit \"$status\"\n",
        ]
        .iter()
        .map(|part| {
            assert_eq!(script.matches(part).count(), 1, "{part}");
            script.find(part).unwrap_or_default()
        })
        .collect();
        assert!(order.is_sorted(), "{order:?}");
        assert!(
            !script.contains("export"),
            "the command is not told the token"
        );
    }

    /// Fifty-second review AS6: the error of a command whose output was captured is public.
    #[test]
    fn a_captured_output_is_not_repeated_in_the_error() {
        assert_eq!(
            captured(
                "x failed",
                b"the token is hunter2\nerror: no such package\n"
            ),
            "x failed\nerror: no such package"
        );
    }

    #[test]
    fn a_nested_xtask_reports_for_itself() {
        let command = |program: &str, args: &[&str]| {
            let mut command = Command::new(program);
            command.args(args);
            command
        };
        assert!(is_watched(&command("cargo", TEST_RUST.args)));
        assert!(!is_watched(&command("cargo", RELEASE_FEATURES.args)));
        assert!(!is_watched(&command("npm", &["ci"])));
    }

    #[test]
    fn workflow_actions_are_pinned_to_commits() {
        for file in ["ci.yml", "fuzz.yml", "release.yml"] {
            let text = std::fs::read_to_string(repo_root().join(".github/workflows").join(file))
                .unwrap_or_default();
            for line in text.lines().filter(|line| line.contains("uses:")) {
                let reference = line
                    .split("uses:")
                    .nth(1)
                    .and_then(|rest| rest.split('@').nth(1))
                    .unwrap_or_default();
                let sha = reference.split_whitespace().next().unwrap_or_default();
                assert!(
                    sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()),
                    "{file}: `{}` is not pinned to a commit",
                    line.trim()
                );
                assert!(
                    reference.contains("# "),
                    "{file}: `{}` has no version comment",
                    line.trim()
                );
            }
        }
    }

    fn release_workflow() -> String {
        let file = repo_root().join(".github/workflows/release.yml");
        std::fs::read_to_string(file)
            .expect("release.yml")
            .replace("\r\n", "\n")
    }

    /// The rights a job asks for, comments left out.
    fn rights(job: &str) -> Vec<&str> {
        job.lines()
            .skip_while(|line| *line != "    permissions:")
            .skip(1)
            .take_while(|line| line.starts_with("      "))
            .map(|line| line.split('#').next().unwrap_or_default().trim())
            .collect()
    }

    /// The commands of a workflow: what stands after `run:`, on its line or in the block under it.
    fn commands(text: &str) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        let mut block = None;
        for line in text.lines() {
            let indent = line.len() - line.trim_start().len();
            if let Some(of) = block {
                if indent > of || line.trim().is_empty() {
                    let last = found.last_mut().expect("a block");
                    last.push_str(line.trim());
                    last.push('\n');
                    continue;
                }
                block = None;
            }
            let key = line.trim_start().trim_start_matches("- ");
            if let Some(command) = key.strip_prefix("run:") {
                if command.trim() == "|" {
                    // Deeper than the key, which a `- ` may stand before.
                    block = Some(line.len() - key.len());
                    found.push(String::new());
                } else {
                    found.push(command.trim().to_owned());
                }
            }
        }
        found
    }

    #[test]
    fn the_commands_of_a_workflow_are_read_whole() {
        let text = "      - run: one\n      - name: x\n        run: |\n          two\n\n          \
                    three\n        env:\n      - run: |\n          four\n      - uses: y\n";
        assert_eq!(commands(text), ["one", "two\n\nthree\n", "four\n"]);
    }

    /// A release starts from a tag or by hand: from nothing a pull request can set off. No run
    /// reads what another left in a cache, and no expression is pasted into a command.
    #[test]
    fn a_release_is_started_by_a_tag_or_by_hand_alone() {
        let workflow = release_workflow();
        let triggers: Vec<&str> = workflow
            .lines()
            .skip_while(|line| *line != "on:")
            .skip(1)
            .take_while(|line| line.is_empty() || line.starts_with("  "))
            .filter(|line| !line.is_empty())
            .collect();
        assert_eq!(
            triggers,
            ["  push:", "    tags: [\"v*.*.*\"]", "  workflow_dispatch:"]
        );
        for word in [
            "cache",
            "secrets.",
            "pull_request:",
            "workflow_run",
            "self-hosted",
        ] {
            let used = workflow
                .lines()
                .filter(|line| !line.trim_start().starts_with('#'))
                .any(|line| line.contains(word));
            assert!(!used, "{word}");
        }
        for command in commands(&workflow) {
            assert!(!command.contains("${{"), "{command}");
            for piped in ["| sh", "| bash", "curl ", "wget "] {
                assert!(!command.contains(piped), "{command}");
            }
        }
        let checkouts = workflow.matches("uses: actions/checkout@").count();
        assert!(checkouts > 0);
        assert_eq!(
            checkouts,
            workflow.matches("persist-credentials: false").count()
        );
    }

    /// Each job says its rights. Only `publish` may write; it waits for the environment
    /// `release`, runs for a pushed tag alone and builds nothing of the repository's.
    #[test]
    fn only_the_approved_publishing_job_may_write() {
        let workflow = release_workflow();
        assert!(workflow.contains("\npermissions:\n  contents: read\n\n"));
        let jobs = jobs("release.yml");
        let names: Vec<&str> = jobs.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["check", "build", "image", "publish"]);
        for (name, job) in &jobs {
            assert!(job.contains("\n    timeout-minutes: "), "{name}");
            if name == "publish" {
                continue;
            }
            assert_eq!(rights(job), ["contents: read"], "{name}");
            assert!(!job.contains("environment:"), "{name}");
        }
        let publish = &jobs[3].1;
        assert_eq!(
            rights(publish),
            [
                "contents: write",
                "packages: write",
                "id-token: write",
                "attestations: write"
            ]
        );
        for line in [
            "    if: github.event_name == 'push' && github.ref_type == 'tag'\n",
            "    needs: [check, build, image]\n",
            "    environment: release\n",
        ] {
            assert!(publish.contains(line), "{line}");
        }
        // First of all: an environment that GitHub made by itself has no rules, and no variable.
        let steps = publish.split_once("\n    steps:\n").expect("steps").1;
        let first = &steps[..steps.find("\n      - uses:").expect("more steps")];
        assert_eq!(first.matches("      - ").count(), 1, "{first}");
        assert!(first.contains("\n        if: vars.RELEASE_ENVIRONMENT != 'protected'\n"));
        assert!(first.trim_end().ends_with("exit 1"), "{first}");
        // Nothing of the sources runs where the rights are: no checkout, no compiler, no
        // package manager, and only these actions.
        for command in commands(publish) {
            for program in ["cargo", "npm", "node ", ".github"] {
                assert!(!command.contains(program), "{program}: {command}");
            }
        }
        for used in publish.lines().filter_map(|line| line.split_once("uses: ")) {
            let action = used.1.split('@').next().unwrap_or_default();
            assert!(
                [
                    "actions/download-artifact",
                    "actions/attest",
                    "sigstore/cosign-installer"
                ]
                .contains(&action),
                "{action}"
            );
        }
        // Every archive has its bill of materials attested.
        for (_, system) in release::SYSTEMS {
            assert_eq!(publish.matches(&format!("-{system}.cdx.json\n")).count(), 1);
        }
    }

    /// The draft is made before anything is signed or pushed, and published after all of it; both
    /// say which release is the latest (seventy-first review BL18, BL19).
    #[test]
    fn a_release_is_a_draft_until_everything_is_there() {
        let jobs = jobs("release.yml");
        let publish = &jobs[3].1;
        let at = |part: &str| {
            assert_eq!(publish.matches(part).count(), 1, "{part}");
            publish.find(part).expect("found")
        };
        let (draft, published) = (at("gh release create "), at("--draft=false"));
        for part in [
            "cosign sign-blob ",
            "docker push ",
            "imagetools create \"${tags[@]}\"",
            "cosign sign --yes",
            "gh release upload ",
            "subject-checksums: ",
            "subject-digest: ",
        ] {
            assert!(draft < at(part) && at(part) < published, "{part}");
        }
        let commands = publish.replace("\\\n", " ");
        for command in ["gh release create ", "gh release edit "] {
            let line = commands.lines().find(|line| line.contains(command));
            assert!(
                line.is_some_and(|line| line.contains("\"${kind[@]}\"")),
                "{command}"
            );
        }
        assert_eq!(publish.matches("kind=(\"--latest=$LATEST\")\n").count(), 2);
        // Whether the version is spent is asked before all of it.
        assert!(at(&format!("- name: {IMAGE_CHECK}\n")) < draft);
        assert!(at("gh release delete ") < draft);
    }

    /// The steps of `publish` that hold that a version is one build.
    const IMAGE_CHECK: &str = "An image of this version is the one built here";
    const DRAFT: &str = "A draft of the release";

    /// What a step of `publish` meets: files that stand for GitHub and the registry, a `gh` and a
    /// `docker` that answer from them and write down what they were told, and the step's own text
    /// out of the workflow, run by bash.
    struct Publishing {
        dir: PathBuf,
        bash: PathBuf,
    }

    impl Drop for Publishing {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Publishing {
        /// `None` where there is no bash and the caller said to go on without.
        fn new(name: &str) -> Option<Self> {
            // On Windows `bash` by itself may be another system's.
            let git = Path::new("C:/Program Files/Git/bin/bash.exe");
            let bash = match (cfg!(windows), git.exists()) {
                (true, true) => git,
                (true, false) => {
                    assert!(
                        std::env::var_os("CORLITH_TEST_WITHOUT_SH").is_some(),
                        "NOT TESTED: whether a version is spent. There is no bash here: install \
                         Git for Windows, or set CORLITH_TEST_WITHOUT_SH=1 to go on without"
                    );
                    return None;
                }
                (false, _) => Path::new("bash"),
            };
            let place = format!("corlith-xtask-{name}-{}", std::process::id());
            let new = Self {
                dir: std::env::temp_dir().join(place),
                bash: bash.to_owned(),
            };
            let _ = std::fs::remove_dir_all(&new.dir);
            new.write(
                "bin/gh",
                r#"#!/usr/bin/env bash
echo "gh $*" >> told
case "$1 $2" in
  "api --paginate") if [ -e refused ]; then echo "gh: HTTP 502" >&2; exit 1; fi; cat releases ;;
  "release download")
    if [ ! -e draft/SHA256SUMS ]; then echo "no assets match the file pattern" >&2; exit 1; fi
    while [ "$1" != --dir ]; do shift; done
    mkdir -p "$2" && cp draft/SHA256SUMS "$2/" ;;
  "release delete" | "release create") ;;
  *) echo "not known: $*" >&2; exit 9 ;;
esac
"#,
            );
            new.write(
                "bin/docker",
                r#"#!/usr/bin/env bash
echo "docker $*" >> told
last="${!#}"
case "$*" in
  "login ghcr.io "* | load) cat > /dev/null ;;
  "image inspect "*) cat "ids/${last#corlith:}" ;;
  "buildx imagetools inspect --raw "*)
    if [ -e refused ]; then echo "ERROR: denied: not found out" >&2; exit 1; fi
    if [ ! -e "registry/${last##*:}" ]; then echo "ERROR: $last: not found" >&2; exit 1; fi
    cat "registry/${last##*:}" ;;
  "buildx imagetools create --dry-run "*) cat joined; echo ;;
  *) echo "not known: $*" >&2; exit 9 ;;
esac
"#,
            );
            new.write("notes/notes.md", "notes");
            new.write("release/SHA256SUMS", "aa  one\n");
            new.write("releases", "v1.0.0\tfalse\nv1.2.3-rc.1\ttrue\n");
            for arch in ["amd64", "arm64"] {
                // An empty file, packed.
                let packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
                let packed = packed.finish().expect("packs");
                new.write(&format!("images/image-{arch}.tar.gz"), packed);
                new.write(&format!("ids/{arch}"), format!("sha256:{arch}\n"));
            }
            new.write("joined", JOINED);
            Some(new)
        }

        fn write(&self, name: &str, text: impl AsRef<[u8]>) {
            let file = self.dir.join(name);
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("makes");
            std::fs::write(&file, text).expect("writes");
            #[cfg(unix)]
            if name.starts_with("bin/") {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::Permissions::from_mode(0o755);
                std::fs::set_permissions(&file, mode).expect("chmod");
            }
        }

        fn remove(&self, name: &str) {
            std::fs::remove_file(self.dir.join(name)).expect("removes");
        }

        /// Run the step `name` as the runner does: whether it went well, what it printed, and what
        /// `gh` and `docker` were told.
        fn run(&self, name: &str) -> (bool, String, String) {
            let publish = &jobs("release.yml")[3].1;
            let (_, step) = publish
                .split_once(&format!("      - name: {name}\n"))
                .expect("the step");
            let step = step.split("\n      - ").next().unwrap_or_default();
            let mut script = commands(step);
            assert_eq!(script.len(), 1, "{name}");
            // The stand-ins first, whatever the system's paths look like to bash.
            let script = format!("PATH=\"$PWD/bin:$PATH\"\n{}", script.remove(0));
            // The runner's bash writes a name in small letters by itself; the one of macOS is older.
            let script = if cfg!(target_os = "macos") {
                script.replace(
                    "${GITHUB_REPOSITORY,,}",
                    "$(printf %s \"$GITHUB_REPOSITORY\" | tr A-Z a-z)",
                )
            } else {
                script
            };
            self.write("step.sh", script);
            self.write("told", "");
            let out = Command::new(&self.bash)
                .args(["--noprofile", "--norc", "-eo", "pipefail", "step.sh"])
                .current_dir(&self.dir)
                .env("GITHUB_REF_NAME", "v1.2.3")
                .env("GITHUB_REPOSITORY", "Some/Where")
                .env("GITHUB_ACTOR", "someone")
                .env("GH_TOKEN", "none")
                .env("VERSION", "1.2.3")
                .env("LATEST", "true")
                .env("RUNNER_TEMP", "temp")
                .output()
                .expect("bash starts");
            let told = std::fs::read_to_string(self.dir.join("told")).expect("reads");
            let said = [out.stdout, out.stderr].concat();
            (
                out.status.success(),
                String::from_utf8_lossy(&said).into_owned(),
                told,
            )
        }
    }

    /// The list that joins the images of both processors.
    const JOINED: &str = "{\"manifests\":[\"amd64\",\"arm64\"]}";

    /// Seventy-fourth review BO3: a draft gives way to the same files alone. Other files, a
    /// published release, a draft that says nothing of its files and a look-up that failed each
    /// stop the run, with nothing deleted and nothing made.
    #[test]
    fn a_draft_gives_way_to_the_same_build_alone() {
        let Some(at) = Publishing::new("draft") else {
            return;
        };
        at.write("temp/here", "");
        // Nothing of this tag, though of one that begins like it.
        let (well, said, told) = at.run(DRAFT);
        assert!(well, "{said}");
        assert!(told.contains("gh release create v1.2.3 ") && !told.contains("delete"));

        let ours = "v1.0.0\tfalse\nv1.2.3\ttrue\n";
        at.write("releases", ours);
        at.write("draft/SHA256SUMS", "aa  one\n");
        let (well, said, told) = at.run(DRAFT);
        assert!(well, "{said}");
        let deleted = told.find("gh release delete v1.2.3 ").expect("replaced");
        assert!(deleted < told.find("gh release create v1.2.3 ").expect("made"));

        let refused = |why: &str| {
            let (well, said, told) = at.run(DRAFT);
            assert!(!well && said.contains(why), "{why}: {said}");
            assert!(
                !told.contains("delete") && !told.contains("create"),
                "{why}: {told}"
            );
        };
        at.write("draft/SHA256SUMS", "bb  one\n");
        refused("::error::1.2.3 is spent");
        // The sums of the draft before are still in the folder: they do not stand for these.
        at.write("draft/SHA256SUMS", "aa  one\n");
        assert!(at.run(DRAFT).0);
        at.remove("draft/SHA256SUMS");
        refused("could not be read");
        at.write("releases", "v1.2.3\tfalse\n");
        refused("published already");
        at.write("releases", "v1.2.3\ttrue\nv1.2.3\ttrue\n");
        refused("more than one release");
        at.write("releases", "");
        at.write("refused", "");
        refused("could not be read");
    }

    /// Seventy-fourth review BO3: an image of the version that is not the one built here stops the
    /// run before anything is signed, and so does a registry that does not answer.
    #[test]
    fn an_image_of_the_version_is_this_one_or_the_run_stops() {
        let Some(at) = Publishing::new("image") else {
            return;
        };
        let goes_on = |what: &str| {
            let (well, said, told) = at.run(IMAGE_CHECK);
            assert!(well, "{what}: {said}");
            assert!(!told.contains("push"), "{what}: {told}");
        };
        let stops = |what: &str, why: &str| {
            let (well, said, _) = at.run(IMAGE_CHECK);
            assert!(!well && said.contains(why), "{what}: {said}");
        };
        let spent = "::error::1.2.3 is spent";
        let manifest = |of: &str| format!("{{\"config\":{{\"digest\":\"sha256:{of}\"}}}}");
        goes_on("nothing there");
        // A run that was cut off after its first push.
        at.write("registry/1.2.3-amd64", manifest("amd64"));
        goes_on("one of two");
        at.write("registry/1.2.3", JOINED);
        stops("joined of what is not there", spent);
        at.write("registry/1.2.3-arm64", manifest("arm64"));
        goes_on("the same");
        at.write("registry/1.2.3", "{\"manifests\":[]}");
        stops("joined of others", spent);
        at.write("registry/1.2.3", JOINED);
        at.write("registry/1.2.3-arm64", manifest("another"));
        stops("another image", spent);

        // Where Docker names an image by its manifest.
        let bytes = manifest("whatever");
        let digest = Sha256::digest(bytes.as_bytes());
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        at.write("registry/1.2.3-arm64", bytes);
        at.write("ids/arm64", format!("sha256:{hex}\n"));
        goes_on("the same by its manifest");

        at.write("refused", "");
        stops("no answer", "did not say whether");
    }

    /// The workflow releases only what `cargo xtask` says may be released, and builds it as
    /// `cargo xtask dist` does here: for every system, from the lock files, with the release keys.
    #[test]
    fn a_release_is_checked_and_built_as_here() {
        let jobs = jobs("release.yml");
        let (check, build) = (&jobs[0].1, &jobs[1].1);
        for part in [
            "- run: cargo xtask release-keys\n",
            "- run: cargo xtask audit\n",
            "cargo xtask release-check \"$GITHUB_REF_NAME\" --notes",
            "git merge-base --is-ancestor \"$GITHUB_SHA\" origin/main",
        ] {
            assert!(check.contains(part), "{part}");
        }
        assert!(build.contains("- run: cargo xtask dist\n"));
        for job in [check, build] {
            assert!(job.contains("cargo fetch --locked\n"));
        }
        let systems: Vec<&str> = build
            .lines()
            .filter_map(|line| line.trim().strip_prefix("- system: "))
            .collect();
        assert_eq!(systems, release::SYSTEMS.map(|(_, system)| system));
        for line in build
            .lines()
            .filter_map(|line| line.trim().strip_prefix("container: "))
        {
            let pinned = line == "\"\"" || line == "${{ matrix.container }}";
            assert!(pinned || line.contains("@sha256:"), "{line}");
        }
        assert!(jobs[2].1.contains("--build-arg CORLITH_RELEASE=1"));

        assert_eq!(
            Task::Dist.steps(),
            [NPM_CI, FRONTEND_BUILD, RELEASE_FEATURES, DIST_BUILD]
        );
        assert_eq!(DIST_BUILD.args, RELEASE_BUILD.args);
        assert!(DIST_BUILD.env.contains(&("CORLITH_RELEASE", "1")));
        // The compiler of the archives is the one of the image.
        let version = release_workflow()
            .split_once("RUST_TOOLCHAIN: \"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(version, _)| version.to_owned())
            .expect("a compiler");
        let line = version
            .rsplit_once('.')
            .map(|(line, _)| line)
            .expect("x.y.z");
        assert!(include_str!("../../Dockerfile").contains(&format!("FROM rust:{line}-")));
    }

    #[test]
    fn resolves_windows_shims() {
        assert_eq!(resolve_program("npm", true), "npm.cmd");
        assert_eq!(resolve_program("npm", false), "npm");
        assert_eq!(resolve_program("cargo", true), "cargo");
    }

    #[test]
    fn run_reports_failures_and_successes() {
        let root = repo_root();
        assert!(run(&root, &step(".", "cargo", &["--version"])).is_ok());
        let with_env = Step {
            env: &[("CARGO_TERM_COLOR", "never")],
            ..step(".", "cargo", &["--version"])
        };
        assert!(run(&root, &with_env).is_ok());
        let failed = run(&root, &step(".", "cargo", &["no-such-subcommand-xyz"]));
        assert!(failed.is_err_and(|message| message.contains("failed")));
        let missing = run(&root, &step(".", "definitely-not-a-program", &[]));
        assert!(missing.is_err_and(|message| message.contains("could not start")));
    }
}
