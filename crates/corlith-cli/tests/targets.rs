//! `corlith @NAME …`, `corlith targets` and `corlith sync`, with the real program and sites of
//! their own in SQLite files. No server is asked: programs named `ssh`, `docker` and `podman` stand
//! first on the `PATH`, write down their arguments and run the command here
//! (`support/stand_in.rs`).

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::LazyLock;

const PASSWORD: &str = "correct horse battery staple";
const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

/// The stand-ins, compiled once.
static STAND_INS: LazyLock<PathBuf> = LazyLock::new(|| {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("stand-ins");
    std::fs::create_dir_all(&dir).expect("dir");
    let suffix = std::env::consts::EXE_SUFFIX;
    let first = dir.join(format!("ssh{suffix}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/stand_in.rs");
    let status = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .args(["--edition", "2024", "-o"])
        .arg(&first)
        .arg(source)
        .status()
        .expect("rustc starts");
    assert!(status.success(), "the stand-in does not compile");
    for name in ["docker", "podman"] {
        std::fs::copy(&first, dir.join(format!("{name}{suffix}"))).expect("copies");
    }
    dir
});

/// A port nobody listens on.
fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
    listener.local_addr().expect("an address").port()
}

/// Sites below one directory: `here`, and what the stand-ins take for servers.
struct World {
    root: tempfile::TempDir,
}

impl World {
    fn new(targets: &str) -> Self {
        let root = tempfile::tempdir().expect("dir");
        let world = Self { root };
        world.site("here", "development", "");
        std::fs::write(world.path("here/corlith.targets.yml"), targets).expect("writes");
        world
    }

    fn path(&self, below: &str) -> PathBuf {
        self.root.path().join(below)
    }

    fn port(&self, site: &str) -> u16 {
        let text = std::fs::read_to_string(self.path(site).join("corlith.toml")).expect("reads");
        let (_, rest) = text.split_once("127.0.0.1:").expect("a port");
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().expect("a number")
    }

    fn site(&self, name: &str, environment: &str, more: &str) {
        let dir = self.path(name);
        std::fs::create_dir_all(dir.join("storage")).expect("dir");
        let settings = format!(
            "[app]\nenvironment = \"{environment}\"\nbase_url = \"https://{}.example\"\n\
             [http]\nbind = \"127.0.0.1:{}\"\nbehind_proxy = false\n\
             [database]\nurl = \"sqlite://storage/corlith.db\"\n\
             [plugins.release_age]\nminimum_hours = 0\n{more}",
            name.replace(['/', ' '], "-"),
            free_port(),
        );
        std::fs::write(dir.join("corlith.toml"), settings).expect("writes");
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_corlith"));
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("CORLITH_") {
                command.env_remove(name);
            }
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs = std::iter::once(STAND_INS.clone()).chain(std::env::split_paths(&path));
        command
            .args(args)
            .current_dir(self.path("here"))
            .env("PATH", std::env::join_paths(dirs).expect("a path"))
            .env("STAND_IN_ROOT", self.root.path())
            .env("STAND_IN_CORLITH", env!("CARGO_BIN_EXE_corlith"))
            .env("STAND_IN_LOG", self.path("log"))
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("starts")
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?}: {}", all(&out));
        text(&out.stdout)
    }

    /// Run `args` in the site at `name`.
    fn at(&self, name: &str, args: &[&str]) -> String {
        let out = self
            .command(args)
            .current_dir(self.path(name))
            .env("CORLITH_PASSWORD", PASSWORD)
            .output()
            .expect("starts");
        assert!(out.status.success(), "{name} {args:?}: {}", all(&out));
        text(&out.stdout)
    }

    fn user(&self, site: &str, name: &str) {
        let address = format!("{name}@example.org");
        self.at(site, &["user", "create", name, &address]);
    }

    fn users(&self, site: &str) -> String {
        self.at(
            site,
            &[
                "user",
                "list",
                "--format",
                "json",
                "--fields",
                "username,email",
            ],
        )
    }

    /// What the stand-ins were given since the last time.
    fn log(&self) -> String {
        let file = self.path("log");
        let log = std::fs::read_to_string(&file).unwrap_or_default();
        let _ = std::fs::remove_file(file);
        log
    }

    /// The names in the directory a site has its transfers in.
    fn left(&self, site: &str) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.path(site).join("storage/sync")) else {
            return Vec::new();
        };
        let mut names: Vec<_> = entries
            .map(|entry| {
                entry
                    .expect("reads")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name != "lock" && name != "made.json")
            .collect();
        // In the order they were made, those of one second too: `…Z`, `…Z-2`, `…Z-3`.
        names.sort_by_key(|name| name.trim_end_matches(".corlith").to_owned());
        names
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn all(out: &Output) -> String {
    format!(
        "{:?}\n{}\n{}",
        out.status,
        text(&out.stdout),
        text(&out.stderr)
    )
}

const TARGETS: &str = "\
targets:
  production:
    kind: ssh
    host: www
    user: deploy
    port: 2222
    path: my site
    production: true
  staging:
    kind: container
    container: stage
    production: false
  far:
    kind: container
    runtime: podman
    host: www
    container: my-site
    production: false
  copy:
    kind: local
    path: ../copy
    production: false
";

#[test]
fn a_command_runs_at_a_target() {
    let world = World::new(TARGETS);
    world.site("www/my site", "production", "");
    world.site("stage", "development", "");
    world.site("copy", "development", "");
    world.user("www/my site", "bob");
    world.user("stage", "sue");
    world.log();

    // The output is the command's and nothing else, wherever it runs.
    for (target, site, name) in [
        ("@production", "www/my site", "bob"),
        ("@staging", "stage", "sue"),
    ] {
        let out = world.ok(&[
            target,
            "user",
            "list",
            "--format",
            "json",
            "--fields",
            "username,email",
        ]);
        assert_eq!(out, world.users(site));
        assert!(out.contains(name), "{out}");
    }
    let log = world.log();
    let (ssh, docker) = log.split_once('\n').expect("two lines");
    assert_eq!(
        ssh,
        "ssh [\"-a\", \"-x\", \"-o\", \"ClearAllForwardings=yes\", \"-T\", \"-p\", \"2222\", \"-l\", \
         \"deploy\", \"--\", \"www\", \"cd './my site' && exec corlith user list --format json \
         --fields username,email\"]"
    );
    assert_eq!(
        docker,
        "docker [\"exec\", \"-i\", \"stage\", \"corlith\", \"user\", \"list\", \"--format\", \
         \"json\", \"--fields\", \"username,email\"]\n"
    );

    // Arguments arrive as they are, also through the shell at the other side.
    let name = "It's $(id) `id` \"x\"; é\n--second";
    world.ok(&[
        "@production",
        "config",
        "set",
        "system.site",
        &format!("{name:?}"),
        "--key",
        "name",
        "--yes=production",
    ]);
    let stored = world.at(
        "www/my site",
        &[
            "config",
            "get",
            "system.site",
            "--key",
            "name",
            "--format",
            "json",
        ],
    );
    assert!(
        stored.contains("It's $(id) `id`") && stored.contains("--second"),
        "{stored}"
    );

    // So does the exit status, the input and what is said beside the output.
    let out = world.run(&["@staging", "user", "show", "nobody"]);
    assert_eq!(out.status.code(), Some(3), "{}", all(&out));
    assert!(text(&out.stderr).contains("Error: "), "{}", all(&out));
    let mut child = world
        .command(&["@staging", "user", "password", "sue", "--password-stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .expect("starts");
    let input = child.stdin.take().expect("input");
    std::io::Write::write_all(&mut { input }, format!("{PASSWORD} two\n").as_bytes())
        .expect("writes");
    assert!(child.wait().expect("ends").success());

    // A local one: what this shell sets for the site here is not for the other.
    world.user("copy", "kim");
    let out = world
        .command(&["@copy", "user", "list"])
        .env("CORLITH_DATABASE__URL", "sqlite://elsewhere.db")
        .output()
        .expect("starts");
    assert!(text(&out.stdout).contains("kim"), "{}", all(&out));
    world.log();

    // Harm at a production site needs its name, and nothing is started without it.
    for args in [
        ["@production", "user", "delete", "bob"].as_slice(),
        &["@production", "user", "delete", "bob", "--yes"],
        &["--target", "production", "user", "delete", "bob", "--yes"],
    ] {
        let out = world.run(args);
        assert_eq!(out.status.code(), Some(7), "{}", all(&out));
        assert!(
            text(&out.stderr).contains("--yes=production"),
            "{}",
            all(&out)
        );
        assert_eq!(world.log(), "");
    }
    world.ok(&["@production", "user", "delete", "bob", "--yes=production"]);
    assert!(!world.users("www/my site").contains("bob"));
    world.ok(&["@staging", "user", "delete", "sue", "--yes"]);

    // The list, the names for a shell, and the check.
    let list = world.ok(&["targets"]);
    assert!(
        list.contains("@production (production): my site on deploy@www port 2222"),
        "{list}"
    );
    assert_eq!(
        world.ok(&["targets", "--completion"]),
        "@local\n@copy\n@far\n@production\n@staging\n"
    );
    world.log();
    world.ok(&["targets"]);
    assert_eq!(world.log(), "", "a list asks nobody");
    let checked = world
        .command(&["targets", "--check", "production", "@staging"])
        .env("STAND_IN_GREETING", "Welcome to www")
        .output()
        .expect("starts");
    assert!(checked.status.success(), "{}", all(&checked));
    assert!(
        text(&checked.stdout).contains("production, its server is stopped"),
        "{}",
        all(&checked)
    );
    // No such container.
    let out = world.run(&["targets", "--check", "far"]);
    assert!(!out.status.success());
    world.log();

    // A file that says too much is not used for anything.
    std::fs::write(
        world.path("here/corlith.targets.yml"),
        "targets: {production: {kind: ssh, host: '-oProxyCommand=x', path: a, production: true}}",
    )
    .expect("writes");
    for args in [
        ["@production", "status"].as_slice(),
        &["targets", "--check"],
    ] {
        let out = world.run(args);
        assert!(!out.status.success());
        assert_eq!(world.log(), "");
    }
}

#[test]
fn a_production_site_is_copied_here_without_its_people() {
    let world = World::new(TARGETS);
    let site = "www/my site";
    world.site(site, "production", &format!("[backup]\nkey = \"{KEY}\"\n"));
    world.user(site, "bob");
    world.user("here", "mia");
    let here = std::fs::read_to_string(world.path("here/corlith.toml")).expect("reads");
    std::fs::write(
        world.path("here/corlith.toml"),
        format!("{here}[backup]\nkey = \"{KEY}\"\n"),
    )
    .expect("writes");
    let before = world.users("here");
    let source = world.users(site);

    // What a transfer that was killed left is gone after the next.
    let old = world.path("here/storage/sync/work-old");
    std::fs::create_dir_all(&old).expect("dir");
    std::fs::write(old.join("copy.corlith"), "secrets").expect("writes");

    // Asked first.
    let out = world.run(&["sync", "@production", "@local"]);
    assert!(text(&out.stderr).contains("add --yes"), "{}", all(&out));
    assert_eq!(world.users("here"), before);

    // While the server here runs, no.
    let server = TcpListener::bind(("127.0.0.1", world.port("here"))).expect("binds");
    let out = world.run(&["sync", "@production", "@local", "--yes"]);
    assert!(
        text(&out.stderr).contains("--while-running"),
        "{}",
        all(&out)
    );
    drop(server);

    // A connection that breaks at any point, a source that ends badly, or one that sends
    // everybody's data unasked: nothing is changed.
    for (name, value) in [
        ("STAND_IN_CUT", "10"),
        ("STAND_IN_CUT", "5000"),
        ("STAND_IN_ENDS_BADLY", "1"),
        ("STAND_IN_WHOLE", "1"),
    ] {
        let out = world
            .command(&["sync", "@production", "@local", "--yes"])
            .env(name, value)
            .output()
            .expect("starts");
        assert!(!out.status.success(), "{name}={value}: {}", all(&out));
        assert!(
            text(&out.stderr).contains("Nothing was changed"),
            "{}",
            all(&out)
        );
        assert_eq!(world.users("here"), before, "{name}={value}");
        assert_eq!(
            world.left("here").len(),
            usize::from(old.exists()),
            "{name}={value}"
        );
    }

    let out = world
        .command(&["sync", "@production", "@local", "--yes"])
        .env("STAND_IN_GREETING", "Welcome to www\r\nBe good.")
        .output()
        .expect("starts");
    assert!(out.status.success(), "{}", all(&out));
    let copied = world.users("here");
    assert!(
        !copied.contains("bob") && !copied.contains("mia"),
        "{copied}"
    );
    assert_ne!(copied, before);
    assert_eq!(world.users(site), source, "the source is as it was");
    assert_eq!(world.left(site), Vec::<String>::new());
    let left = world.left("here");
    assert!(
        matches!(left.as_slice(), [one] if one.starts_with("before-")),
        "{left:?}"
    );

    // What it printed brings the old site back.
    let said = text(&out.stdout);
    let (_, back) = said
        .split_once("run here: corlith ")
        .expect("how to go back");
    let back = back.lines().next().expect("a line");
    let file = world.path("here/storage/sync").join(&left[0]);
    assert!(back.ends_with("--replace --keep-api-tokens"), "{back}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &Path| path.metadata().expect("there").permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(&world.path("here/storage/sync")), 0o700);
    }
    world.at(
        "here",
        &[
            "restore",
            file.to_str().expect("text"),
            "--replace",
            "--keep-api-tokens",
        ],
    );
    assert_eq!(world.users("here"), before);

    // With everybody's data only when the source is named, and `--yes` alone does not name it.
    let whole = [
        "sync",
        "@production",
        "@local",
        "--with-personal-data",
        "--yes",
    ];
    let out = world.run(&whole);
    assert!(
        text(&out.stderr).contains("--yes=production"),
        "{}",
        all(&out)
    );
    assert_eq!(world.users("here"), before);
    let out = world.run(&[&whole[..], &["--yes=production"]].concat());
    assert!(out.status.success(), "{}", all(&out));
    assert_eq!(world.users("here"), source);
}

/// The file says what it likes: a site that says it is production is one.
#[test]
fn a_production_site_is_not_replaced_by_mistake_or_by_a_lying_file() {
    let world = World::new(&TARGETS.replace("production: true", "production: false"));
    let site = "www/my site";
    world.site(site, "production", "");
    world.user(site, "bob");
    world.user("here", "mia");
    let before = world.users(site);
    let out = world.run(&["targets", "--check", "production"]);
    assert!(!out.status.success());
    assert!(
        text(&out.stdout).contains("The site says it is production"),
        "{}",
        all(&out)
    );

    let into = ["sync", "@local", "@production", "--yes"];
    let refused = |more: &[&str], why: &str| {
        let out = world.run(&[&into[..], more].concat());
        assert!(!out.status.success(), "{more:?}");
        assert!(text(&out.stderr).contains(why), "{more:?}: {}", all(&out));
        assert_eq!(world.users(site), before);
    };
    refused(&[], "--into-production");
    refused(&["--yes=production"], "--into-production");
    refused(&["--into-production"], "--yes=production");
    refused(&["--into-production", "--yes=local"], "--yes=production");
    // The site itself refuses too, whoever asks it.
    let out = world
        .command(&["transfer", "receive", "--bytes=1"])
        .current_dir(world.path(site))
        .output()
        .expect("starts");
    assert!(
        text(&out.stderr).contains("production site"),
        "{}",
        all(&out)
    );

    // So it does for a command that does harm (seventy-first review BL10): only its name, or a
    // file that says what it is, lets one through.
    let there = world.run(&["@production", "user", "delete", "bob", "--yes"]);
    assert_eq!(there.status.code(), Some(7), "{}", all(&there));
    assert!(
        text(&there.stderr).contains("--yes=production"),
        "{}",
        all(&there)
    );
    assert_eq!(world.users(site), before);
    world.ok(&["@production", "user", "list"]);

    // From it, the copy has nobody's data although the file calls it harmless.
    world.ok(&["sync", "@production", "@local", "--yes"]);
    assert!(!world.users("here").contains("bob"));

    let here = world.users("here");
    world.ok(&[&into[..], &["--into-production", "--yes=production"]].concat());
    assert_eq!(world.users(site), here);
    let out = world.run(&["sync", "@local", "@local", "--yes"]);
    assert!(text(&out.stderr).contains("itself"), "{}", all(&out));
}

/// Seventy-first review BL5, BL6 and BL9: a source that says it sends more than there is room for,
/// and sites whose words would steer the terminal, at each of the three times they speak.
#[test]
fn a_hostile_site_fills_no_disk_and_steers_no_terminal() {
    let world = World::new(TARGETS);
    world.site("stage", "development", "");
    world.site("copy", "development", "");
    world.user("stage", "sue");
    world.user("here", "mia");
    let before = world.users("here");
    let sync = |to: &str, var: (&str, &str), more: &[&str]| {
        world
            .command(&[&["sync", "@staging", to, "--yes"], more].concat())
            .env(var.0, var.1)
            .output()
            .expect("starts")
    };

    let much = ("STAND_IN_SAYS_BYTES", "1000000000000000");
    let out = sync("@local", much, &[]);
    assert!(!out.status.success(), "{}", all(&out));
    assert!(text(&out.stderr).contains("--any-size"), "{}", all(&out));
    assert_eq!(world.left("here"), Vec::<String>::new());
    assert_eq!(world.users("here"), before);
    // With it, what comes is taken, and is not as much as was said.
    let out = sync("@local", much, &["--any-size"]);
    assert!(!out.status.success(), "{}", all(&out));
    assert!(text(&out.stderr).contains("bytes came"), "{}", all(&out));
    assert_eq!(world.users("here"), before);

    let steers = |c: char| {
        (c.is_control() && c != '\n' && c != '\r')
            || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    world.site("www/my site", "development", "");
    std::fs::write(
        world.path("here/corlith.targets.yml"),
        TARGETS.replace("production: true", "production: false"),
    )
    .expect("writes");
    let out = sync("@production", ("STAND_IN_STEERS", "1"), &[]);
    let said = all(&out);
    assert!(out.status.success(), "{said}");
    // What the source, and what the destination said, is there: made harmless.
    for whose in [
        "[@staging]",
        "[@production]",
        "From @staging: ",
        "To @production: ",
    ] {
        assert!(
            said.lines()
                .any(|line| line.starts_with(whose) && line.contains("cleared")),
            "{whose}: {said}"
        );
    }
    assert!(!said.contains(steers), "{said:?}");
    let out = world
        .command(&["targets", "--check", "staging"])
        .env("STAND_IN_STEERS", "1")
        .output()
        .expect("starts");
    let said = all(&out);
    assert!(
        said.contains("cleared") && !said.contains(steers),
        "{said:?}"
    );
}

/// Of the backups `sync` makes of a destination the newest three stay, once the copy is in place,
/// and what somebody else put beside them.
#[test]
fn a_sync_keeps_its_newest_three_backups() {
    let world = World::new("");
    world.user("here", "mia");
    let copy = world
        .command(&["transfer", "send", "--whole"])
        .output()
        .expect("starts");
    let end = copy
        .stdout
        .iter()
        .position(|b| *b == b'\n')
        .expect("a line");
    let archive = &copy.stdout[end + 1..];
    let bytes = format!("--bytes={}", archive.len());
    let whole = [archive, b"+"].concat();
    let receive = |more: &[&str], input: &[u8], listened_to: bool| {
        let mut child = world
            .command(&[&["transfer", "receive", bytes.as_str()], more].concat())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("starts");
        if !listened_to {
            drop(child.stdout.take());
        }
        let mut to = child.stdin.take().expect("input");
        std::io::Write::write_all(&mut to, input).expect("writes");
        drop(to);
        child.wait_with_output().expect("ends")
    };
    // Nobody could be told the way back: nothing is changed, and no backup is left.
    let out = receive(&[], &whole, false);
    assert!(!out.status.success(), "{}", all(&out));
    assert_eq!(world.left("here"), Vec::<String>::new());

    let own = "before-20200101T000000Z.corlith";
    std::fs::write(world.path("here/storage/sync").join(own), "mine").expect("writes");
    for _ in 0..4 {
        let out = receive(&["--keep-backups"], &whole, true);
        assert!(out.status.success(), "{}", all(&out));
        assert!(!text(&out.stdout).contains("Removed: "), "{}", all(&out));
    }
    let four = world.left("here");
    assert_eq!(four.len(), 5, "{four:?}");
    // One that fails takes none away.
    let out = receive(&[], &whole[..whole.len() - 1], true);
    assert!(!out.status.success());
    assert_eq!(world.left("here"), four);
    let out = receive(&[], &whole, true);
    assert!(out.status.success(), "{}", all(&out));
    let left = world.left("here");
    assert_eq!(left.len(), 4, "{left:?}");
    assert_eq!(left[0], own);
    assert_eq!(left[1..3], four[3..]);
    let said = text(&out.stdout);
    assert!(
        said.contains(&format!("Removed: {}, {}.", four[1], four[2])),
        "{said}"
    );
}

/// Seventieth review: only a site's own backup vouches for the record of publishers. What a sync
/// brings never does, not even between sites with one key.
#[test]
fn a_sync_vouches_for_no_plugin() {
    let world = World::new(TARGETS);
    world.site("stage", "development", "");
    world.at("stage", &["plugin", "keygen", "--out", "keys"]);
    let public = std::fs::read_to_string(world.path("stage/keys/signing.pub")).expect("reads");
    let harbour = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/harbour");
    let harbour = harbour.to_str().expect("text");
    let packed = [
        "plugin",
        "pack",
        harbour,
        "--out",
        "h.tar.gz",
        "--key",
        "keys/signing.key",
    ];
    world.at("stage", &packed);
    let trusted = [public.trim()];
    let shared = format!("[backup]\nkey = \"{KEY}\"\n[plugins]\ntrusted_keys = {trusted:?}\n");
    for site in ["here", "stage"] {
        world.site(site, "development", "");
        let file = world.path(site).join("corlith.toml");
        let text = std::fs::read_to_string(&file).expect("reads");
        // `[plugins]` before its own subtable.
        std::fs::write(
            &file,
            text.replace(
                "[plugins.release_age]",
                &format!("{shared}[plugins.release_age]"),
            ),
        )
        .expect("writes");
    }
    world.at("stage", &["plugin", "install", "./h.tar.gz"]);
    assert!(world.path("stage/storage/plugins/.ledger-head").exists());

    world.at("here", &["migrate"]);
    for (more, sent) in [
        ([].as_slice(), "personal data included"),
        (&["--sanitise"], "without personal data"),
    ] {
        let out = world.run(&[&["sync", "@staging", "@local", "--yes"], more].concat());
        assert!(out.status.success(), "{}", all(&out));
        let said = text(&out.stdout);
        assert!(
            said.contains(".ledger-head was not taken") || sent == "without personal data",
            "{said}"
        );
        assert!(said.contains("Plugins are HELD"), "{said}");
        // Backups here are encrypted with the site's own key, which vouches for them.
        assert!(
            !said.contains("nothing vouches for the plugins in that"),
            "{said}"
        );
        assert!(!world.path("here/storage/plugins/.ledger-head").exists());
    }
}

/// One at a time, and a transfer that gets nothing changes nothing.
#[test]
fn a_transfer_waits_for_its_word() {
    let world = World::new("");
    world.user("here", "mia");
    let before = world.users("here");
    let receive_as = |more: &[&str], bytes: &str, input: &[u8]| {
        let mut child = world
            .command(&[&["transfer", "receive", bytes], more].concat())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("starts");
        let mut to = child.stdin.take().expect("input");
        std::io::Write::write_all(&mut to, input).expect("writes");
        drop(to);
        child.wait_with_output().expect("ends")
    };
    let receive = |bytes: &str, input: &[u8]| receive_as(&[], bytes, input);
    let copy = world
        .command(&["transfer", "send", "--whole"])
        .output()
        .expect("starts");
    let end = copy
        .stdout
        .iter()
        .position(|b| *b == b'\n')
        .expect("a line");
    let archive = &copy.stdout[end + 1..];
    let bytes = format!("--bytes={}", archive.len());
    let unchanged = |out: &Output, why: &str| {
        assert!(!out.status.success(), "{}", all(out));
        assert!(text(&out.stderr).contains(why), "{}", all(out));
        assert_eq!(world.users("here"), before);
        assert_eq!(world.left("here"), Vec::<String>::new());
    };
    unchanged(&receive(&bytes, archive), "not the word");
    unchanged(&receive(&bytes, &[archive, b"-"].concat()), "not the word");
    unchanged(
        &receive(&bytes, &archive[..archive.len() / 2]),
        "bytes came",
    );
    let mut spoilt = [archive, b"+"].concat();
    spoilt[archive.len() / 2] ^= 1;
    unchanged(&receive(&bytes, &spoilt), "Nothing was changed");

    let whole = [archive, b"+"].concat();
    unchanged(
        &receive_as(&["--sanitised"], &bytes, &whole),
        "personal data in it",
    );

    let lock = std::fs::File::options()
        .write(true)
        .open(world.path("here/storage/sync/lock"))
        .expect("opens");
    lock.lock().expect("locks");
    unchanged(&receive(&bytes, &whole), "another sync");
    drop(lock);
    let out = receive(&bytes, &whole);
    assert!(out.status.success(), "{}", all(&out));
    assert_eq!(world.users("here"), before);
    assert_eq!(world.left("here").len(), 1);

    // Once it says how to go back, nobody has to listen any more: it goes on to the end.
    world.user("here", "eve");
    let mut child = world
        .command(&["transfer", "receive", &bytes])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("starts");
    let mut to = child.stdin.take().expect("input");
    std::io::Write::write_all(&mut to, &whole).expect("writes");
    drop(to);
    let said = std::io::BufReader::new(child.stdout.take().expect("output"));
    let mut lines = std::io::BufRead::lines(said);
    assert!(lines.any(|line| line.expect("text").starts_with("Backed up what is here")));
    drop(lines);
    assert!(child.wait().expect("ends").success());
    assert_eq!(world.users("here"), before);
}

#[test]
fn a_shell_completes_names() {
    let world = World::new(TARGETS);
    let script = world.ok(&["completion", "bash"]);
    // On Windows `bash` by itself may be another system's.
    let git = Path::new("C:/Program Files/Git/bin/bash.exe");
    let bash = match (cfg!(windows), git.exists()) {
        (true, true) => git,
        (true, false) => {
            assert!(
                std::env::var_os("CORLITH_TEST_WITHOUT_SH").is_some(),
                "NOT TESTED: the completion of targets. There is no bash here: install Git for \
                 Windows, or set CORLITH_TEST_WITHOUT_SH=1 to go on without"
            );
            return;
        }
        (false, _) => Path::new("bash"),
    };
    let complete = |words: &str, at: usize, breaks: &str| {
        let bin = Path::new(env!("CARGO_BIN_EXE_corlith"))
            .display()
            .to_string()
            .replace('\\', "/");
        let more = format!(
            "\ncorlith() {{ '{bin}' \"$@\"; }}\nCOMP_WORDBREAKS='{breaks}'\nCOMP_WORDS=({words})\nCOMP_CWORD={at}\n\
             _corlith_with_targets\nprintf '%s ' \"${{COMPREPLY[@]}}\"\n"
        );
        std::fs::write(world.path("here/c.sh"), format!("{script}{more}")).expect("writes");
        let out = world.command(&[]).get_current_dir().map(Path::to_owned);
        let out = Command::new(bash)
            .arg("c.sh")
            .current_dir(out.expect("a directory"))
            .output()
            .expect("starts");
        text(&out.stdout).replace('\r', "").trim().to_owned()
    };
    // As bash splits by itself, and without `@` among what parts words.
    assert_eq!(complete("corlith @ s", 2, "@ "), "staging");
    assert_eq!(
        complete("corlith @", 1, "@ "),
        "local copy far production staging"
    );
    assert_eq!(complete("corlith @s", 1, " "), "@staging");
    assert_eq!(complete("corlith sync @ production @ lo", 5, "@ "), "local");
    // Behind a target the commands are completed as ever.
    assert_eq!(complete("corlith @ staging heal", 3, "@ "), "healthcheck");
    assert_eq!(complete("corlith @staging heal", 2, " "), "healthcheck");
}
