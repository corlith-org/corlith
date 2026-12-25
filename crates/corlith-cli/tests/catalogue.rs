//! A catalogue from its making to a site that installs from it, with the commands of both.

use std::path::{Path, PathBuf};

use clap::Parser;
use corlith_cli::{Cli, Environment, Io};
use corlith_core::{Result, Settings};
use corlith_db::Db;
use corlith_plugin::Package;
use corlith_plugin::catalogue::{Catalogue, SignedCatalogue};
use corlith_plugin::package::signing_key_from_hex;
use corlith_plugin::testing::example_guest;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\npicture";

async fn exec(env: &Environment, args: &[&str]) -> (Result<()>, String) {
    let cli = Cli::try_parse_from(std::iter::once("corlith").chain(args.iter().copied()))
        .unwrap_or_else(|error| panic!("{args:?} does not parse: {error}"));
    let mut out = Vec::new();
    let mut input = &b""[..];
    let mut io = Io {
        out: &mut out,
        input: &mut input,
    };
    let operator = corlith_kernel::tools::OperatorKey::testing();
    let result = corlith_cli::run(cli.command, env, &mut io, &operator).await;
    (result, String::from_utf8(out).expect("utf-8 output"))
}

/// The folders of whoever runs a catalogue, and their keys.
struct Desk {
    dir: tempfile::TempDir,
    env: Environment,
}

impl Desk {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("folder");
        let desk = Self {
            dir,
            env: Environment::default(),
        };
        for key in ["list", "reserve", "next", "last", "publisher"] {
            let out = desk.path(key);
            desk.ok(&["plugin", "keygen", "--out", &out]).await;
        }
        for folder in ["packages", "pages"] {
            std::fs::create_dir_all(desk.path(folder)).expect("folder");
        }
        desk.write("pages/catalogue.yml", b"name: plugins.example\n");
        desk
    }

    fn path(&self, below: &str) -> String {
        let path: PathBuf = self.dir.path().join(below);
        path.to_str().expect("text").to_owned()
    }

    fn write(&self, below: &str, bytes: &[u8]) {
        let path = self.path(below);
        let folder = Path::new(&path).parent().expect("a folder");
        std::fs::create_dir_all(folder).expect("folder");
        std::fs::write(path, bytes).expect("writes");
    }

    fn read(&self, below: &str) -> String {
        std::fs::read_to_string(self.path(below)).expect("reads")
    }

    fn secret(&self, key: &str) -> String {
        self.path(&format!("{key}/signing.key"))
    }

    fn public(&self, key: &str) -> String {
        self.read(&format!("{key}/signing.pub")).trim().to_owned()
    }

    async fn ok(&self, args: &[&str]) -> String {
        let (result, out) = exec(&self.env, args).await;
        if let Err(error) = result {
            panic!("{args:?} failed: {error}\n{out}");
        }
        out
    }

    async fn fails(&self, args: &[&str]) -> String {
        let (result, _) = exec(&self.env, args).await;
        result.expect_err("must fail").to_string()
    }

    fn page(&self, id: &str) {
        let page = format!(
            "---\nsubtype: plugin\ntitle: The {id}\nalias: /extend/plugins/{id}\nsummary: Greets people.\nauthor: Example\ncategory: Content, Forms\nkeywords: hello, greeting\nlicense: MIT\nscreenshot: {id}.png\nscreenshot_alt: A greeting\n---\nSays **hello**.\n\n# Can\n\n- Greet\n\n# Install\n\n1. Upload the file at `/admin/plugins`.\n2. Place the piece.\n"
        );
        self.write(&format!("pages/{id}/page/{id}.md"), page.as_bytes());
        self.write(&format!("pages/{id}/page/{id}.png"), PNG);
    }

    fn package(&self, id: &str, version: &str, at: u64) {
        let manifest = format!(
            "id = \"{id}\"\nname = \"The {id}\"\nversion = \"{version}\"\napi_version = \"0.3\"\ncapabilities = [\"log\"]\n"
        );
        let wasm = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
        let mut package = Package::new(manifest.into_bytes(), wasm).expect("a package");
        let key = signing_key_from_hex(&self.read("publisher/signing.key")).expect("a key");
        package.sign_published(&key, at);
        let bytes = package.to_archive().expect("packs");
        self.write(&format!("packages/{id}-{version}.tar.gz"), &bytes);
    }

    async fn build(&self) -> String {
        let args = self.build_args();
        self.ok(&args.iter().map(String::as_str).collect::<Vec<_>>())
            .await
    }

    async fn build_fails(&self) -> String {
        let args = self.build_args();
        self.fails(&args.iter().map(String::as_str).collect::<Vec<_>>())
            .await
    }

    fn build_args(&self) -> Vec<String> {
        let mut args: Vec<String> = ["plugin", "catalogue", "build"].map(String::from).into();
        args.push(self.path("pages"));
        for (option, value) in [
            ("--packages", self.path("packages")),
            ("--out", self.path("out")),
            ("--key", self.secret("list")),
        ] {
            args.extend([option.to_owned(), value]);
        }
        args
    }

    fn catalogue(&self) -> Catalogue {
        let file = SignedCatalogue::read(self.read("out/index.json").as_bytes()).expect("reads");
        Catalogue::parse(&file.catalogue).expect("parses")
    }

    /// `catalogue check` for a site that starts from `keys`.
    async fn check(&self, key: &str) -> std::result::Result<String, String> {
        let (out, key, reserve) = (self.path("out"), self.public(key), self.public("reserve"));
        let mut args = vec!["plugin", "catalogue", "check", &out];
        args.extend(["--trust", &key, "--reserve", &reserve]);
        let (result, said) = exec(&self.env, &args).await;
        result.map(|()| said).map_err(|error| error.to_string())
    }
}

#[tokio::test]
async fn a_catalogue_is_made_from_pages_and_packages() {
    let desk = Desk::new().await;
    desk.page("fair");
    desk.package("fair", "1.0.0", 1_000);
    desk.package("fair", "1.1.0", 2_000);
    let notes = b"1.1.0:\n  news: [Says goodbye too]\n  security: true\n";
    desk.write("pages/fair/page/versions.yml", notes);
    let said = desk.build().await;
    assert!(said.contains("1 plugins, 3 files"), "{said}");
    assert!(said.contains(&desk.public("publisher")), "{said}");
    assert!(said.contains("60 days left"), "{said}");

    let catalogue = desk.catalogue();
    let entry = &catalogue.plugins[0];
    assert_eq!(catalogue.name, "plugins.example");
    assert_eq!(entry.categories, ["Content", "Forms"]);
    assert_eq!(entry.texts.about, ["Says hello."]);
    assert_eq!(entry.texts.then, ["Place the piece."]);
    assert_eq!(entry.pictures[0].alt, "A greeting");
    let versions: Vec<_> = entry
        .versions
        .iter()
        .map(|v| v.version.to_string())
        .collect();
    assert_eq!(versions, ["1.1.0", "1.0.0"]);
    let newest = &entry.versions[0];
    assert!(newest.security && newest.news == ["Says goodbye too"]);
    assert_eq!(
        (newest.released_at, &newest.capabilities[..]),
        (2_000, &["log".to_owned()][..])
    );
    let said = desk.check("list").await.expect("as a site reads it");
    assert!(said.contains("1 plugins, 2 versions"), "{said}");
    assert!(desk.check("publisher").await.is_err(), "another key");

    // Again, a moment later: a higher number, the same files.
    desk.build().await;
    assert!(desk.catalogue().sequence > catalogue.sequence);
}

/// What a version needs of Corlith is said in its notes. A site with an older one is offered the
/// newest that runs there, and is told what the plugin needs when none does.
#[tokio::test]
async fn an_older_corlith_is_offered_only_what_runs_there() {
    let desk = Desk::new().await;
    for id in ["fair", "gate", "plain"] {
        desk.page(id);
        desk.package(id, "1.0.0", 1_000);
    }
    desk.package("fair", "1.0.1", 2_000);
    desk.write(
        "pages/fair/page/versions.yml",
        b"1.0.1: { corlith: '>=0.2.0' }\n1.0.0: { corlith: '>=0.1.0' }\n",
    );
    desk.write(
        "pages/gate/page/versions.yml",
        b"1.0.0: { corlith: '>=0.2.0' }\n",
    );
    desk.build().await;
    let catalogue = desk.catalogue();
    let of = |id: &str| {
        let mut all = catalogue.plugins.iter();
        all.find(|entry| entry.id.to_string() == id)
            .expect("listed")
    };
    let offered = |id: &str, here: &str| {
        let found = of(id).offered(&here.parse().expect("a version"), &[]);
        found.map(|release| release.version.to_string())
    };
    let own = env!("CARGO_PKG_VERSION");
    assert_eq!(offered("fair", own).as_deref(), Some("1.0.1"));
    assert_eq!(offered("fair", "0.1.0").as_deref(), Some("1.0.0"));
    assert_eq!(offered("gate", own).as_deref(), Some("1.0.0"));
    assert_eq!(offered("gate", "0.1.0"), None);
    let needs = of("gate").versions[0].misfit(&"0.1.0".parse().expect("a version"));
    assert!(format!("{needs:?}").contains("0.2.0"), "{needs:?}");
    // Nothing said: for the Corlith that made the list.
    assert_eq!(
        of("plain").versions[0].corlith.to_string(),
        format!(">={own}")
    );
    assert_eq!(offered("plain", "0.1.0"), None);
}

#[tokio::test]
async fn what_a_site_would_refuse_is_not_made() {
    let desk = Desk::new().await;
    desk.package("fair", "1.0.0", 1_000);
    assert!(desk.build_fails().await.contains("fair.md"), "no page");
    desk.page("fair");
    desk.build().await;
    let good = desk.read("out/index.json");

    // The same number with other contents.
    desk.package("fair", "1.0.0", 5_000);
    let why = desk.build_fails().await;
    assert!(
        why.contains("already published with other contents"),
        "{why}"
    );
    desk.package("fair", "1.0.0", 1_000);
    // Notes about a version there is no package of.
    desk.write("pages/fair/page/versions.yml", b"9.0.0: {}\n");
    assert!(desk.build_fails().await.contains("9.0.0"));
    // A word nobody knows is a slip, not a wish.
    desk.write(
        "pages/fair/page/versions.yml",
        b"1.0.0: { securty: true }\n",
    );
    assert!(desk.build_fails().await.contains("securty"));
    std::fs::remove_file(desk.path("pages/fair/page/versions.yml")).expect("removes");
    // A picture that is none, and a package nobody signed.
    desk.write("pages/fair/page/fair.png", b"<svg/>");
    assert!(desk.build_fails().await.contains("not a PNG"));
    desk.write("pages/fair/page/fair.png", PNG);
    let wasm = example_guest("hello").unwrap_or_else(|error| panic!("{error}"));
    let manifest = b"id = \"fair\"\nname = \"F\"\nversion = \"2.0.0\"\napi_version = \"0.3\"\n";
    let unsigned = Package::new(manifest.to_vec(), wasm).expect("a package");
    let bytes = unsigned.to_archive().expect("packs");
    desk.write("packages/fair-2.0.0.tar.gz", &bytes);
    assert!(desk.build_fails().await.contains("not signed"));
    assert_eq!(desk.read("out/index.json"), good, "nothing was written");
}

#[tokio::test]
async fn renewing_changes_only_number_and_date() {
    let desk = Desk::new().await;
    desk.page("fair");
    desk.package("fair", "1.0.0", 1_000);
    desk.build().await;
    let before = desk.catalogue();
    let (out, key) = (desk.path("out"), desk.secret("list"));
    let said = desk
        .ok(&["plugin", "catalogue", "renew", &out, "--key", &key])
        .await;
    assert!(said.contains("60 days left"), "{said}");
    let mut after = desk.catalogue();
    assert!(after.sequence > before.sequence);
    after.sequence = before.sequence;
    after.issued_at = before.issued_at;
    assert_eq!(after, before);
    desk.check("list").await.expect("signed again");
}

/// Review 53, BD5: what lies in a served folder may have been changed there.
#[tokio::test]
async fn only_a_list_of_ones_own_is_signed_again() {
    let desk = Desk::new().await;
    desk.page("fair");
    desk.package("fair", "1.0.0", 1_000);
    desk.build().await;
    let good = desk.read("out/index.json");
    let (out, key) = (desk.path("out"), desk.secret("list"));
    let renew = ["plugin", "catalogue", "renew", &out, "--key", &key];
    let said = desk.ok(&renew).await;
    assert!(
        said.contains("plugins.example: 1 plugins, 1 versions, last issued on"),
        "{said}"
    );

    let evil = good.replace("Greets people.", "Give me money.");
    assert_ne!(evil, good);
    desk.write("out/index.json", evil.as_bytes());
    assert!(
        desk.fails(&renew)
            .await
            .contains("not signed by any key given")
    );
    assert!(
        desk.build_fails()
            .await
            .contains("not signed by any key given")
    );
    assert_eq!(desk.read("out/index.json"), evil, "it was not touched");

    // A build says what it is about to sign.
    desk.write("out/index.json", good.as_bytes());
    desk.package("fair", "1.1.0", 2_000);
    desk.write(
        "pages/fair/page/versions.yml",
        b"1.0.0: { withdrawn: It has a hole }\n",
    );
    let said = desk.build().await;
    assert!(said.contains("  new: fair 1.1.0\n"), "{said}");
    assert!(
        said.contains("  fair 1.0.0: withdrawn (It has a hole)\n"),
        "{said}"
    );
    std::fs::remove_file(desk.path("packages/fair-1.0.0.tar.gz")).expect("removes");
    std::fs::remove_file(desk.path("pages/fair/page/versions.yml")).expect("removes");
    let said = desk.build().await;
    assert!(said.contains("  GONE: fair 1.0.0."), "{said}");
}

/// A site that browses the folder `served`, starting from the keys `list` and `reserve`.
fn site_of(desk: &Desk, db: Db, served: &str) -> Environment {
    let mut settings = Settings::default();
    settings.plugins.dir = desk.dir.path().join("plugins");
    settings.plugins.release_age.minimum_hours = 0;
    settings.plugins.trusted_keys = vec![desk.public("publisher")];
    settings.plugins.catalogue.address = desk.path(served);
    settings.plugins.catalogue.keys = vec![desk.public("list")];
    settings.plugins.catalogue.reserve = vec![desk.public("reserve")];
    Environment {
        settings,
        db: Some(db),
        ..Environment::default()
    }
}

/// The steps of "A stolen or lost key" in docs/guide/running-a-catalogue.md, one after the other,
/// with a thief who has the working key and the web server, twice.
#[corlith_db::test]
async fn the_steps_after_a_theft_bring_every_site_back(db: Db) {
    let desk = Desk::new().await;
    desk.page("fair");
    desk.package("fair", "1.0.0", 1_000);
    desk.build().await;
    let publish = |desk: &Desk| {
        for (file, bytes) in files_below(&desk.path("out")) {
            desk.write(&format!("served/{file}"), &bytes);
        }
    };
    publish(&desk);
    let env = site_of(&desk, db, "served");
    let search = async || exec(&env, &["plugin", "search", "--look"]).await.1;
    assert!(search().await.contains("fair (1.0.0)"));

    for (stolen, new) in [("list", "next"), ("next", "last")] {
        // The thief signs a list of their own with a number nobody can pass.
        let mut evil = desk.catalogue();
        evil.plugins[0].summary = "Give me money.".into();
        evil.sequence = u64::MAX;
        let before = SignedCatalogue::read(desk.read("out/index.json").as_bytes()).expect("reads");
        let secret =
            signing_key_from_hex(&desk.read(&format!("{stolen}/signing.key"))).expect("key");
        let evil = SignedCatalogue::sign(&evil, &[secret], before.charter).expect("signs");
        desk.write("served/index.json", &evil.to_bytes().expect("bytes"));
        assert!(
            search().await.contains("Give me money."),
            "until the owner acts"
        );

        // 1. a new key (made by Desk::new); 2. appoint it with the reserve; 3. check; 4. publish.
        let (out, reserve) = (desk.path("out"), desk.secret("reserve"));
        let (key, old) = (desk.secret(new), desk.public(stolen));
        let appoint = [
            "plugin",
            "catalogue",
            "appoint",
            &out,
            "--reserve",
            &reserve,
        ];
        let said = desk
            .ok(&[&appoint[..], &["--key", &key, "--trust", &old]].concat())
            .await;
        assert!(said.contains(&desk.public(new)), "{said}");
        desk.check("list").await.expect("as a new site reads it");
        publish(&desk);
        let said = search().await;
        assert!(
            said.contains("Greets people.") && !said.contains("WARNING"),
            "{said}"
        );

        // What the stolen key signs is refused from now on, and the good list stays.
        desk.write("served/index.json", &evil.to_bytes().expect("bytes"));
        let said = search().await;
        assert!(
            said.contains("WARNING") && said.contains("Greets people."),
            "{said}"
        );
        publish(&desk);
        assert!(!search().await.contains("WARNING"));

        // 5. The daily work goes on with the new key.
        desk.ok(&["plugin", "catalogue", "renew", &out, "--key", &key])
            .await;
        publish(&desk);
        assert!(!search().await.contains("WARNING"));
    }
    let (result, _) = exec(&env, &["plugin", "install", "fair"]).await;
    result.expect("installs");
}

/// Every file below `folder`, by its path there.
fn files_below(folder: &str) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut folders = vec![PathBuf::from(folder)];
    while let Some(next) = folders.pop() {
        for file in std::fs::read_dir(next).expect("lists") {
            let path = file.expect("a file").path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let below = path.strip_prefix(folder).expect("below");
                let bytes = std::fs::read(&path).expect("reads");
                found.push((below.to_str().expect("text").to_owned(), bytes));
            }
        }
    }
    found
}

#[tokio::test]
async fn the_reserve_signs_no_list_and_a_planned_change_keeps_both_keys() {
    let desk = Desk::new().await;
    desk.page("fair");
    desk.package("fair", "1.0.0", 1_000);
    desk.build().await;
    let (out, reserve) = (desk.path("out"), desk.secret("reserve"));
    let (list, next) = (desk.secret("list"), desk.secret("next"));
    let appoint = [
        "plugin",
        "catalogue",
        "appoint",
        &out,
        "--reserve",
        &reserve,
    ];
    let old = desk.public("list");
    let with_itself = [&appoint[..], &["--key", &reserve, "--trust", &old]].concat();
    assert!(
        desk.fails(&with_itself)
            .await
            .contains("does not sign lists")
    );
    let no_key = [&appoint[..], &["--key", &list, "--also", "abc"]].concat();
    desk.fails(&no_key).await;
    // Both sign for a while, then the new one alone.
    desk.ok(&[&appoint[..], &["--key", &list, "--key", &next]].concat())
        .await;
    desk.check("list").await.expect("both");
    let charter = desk.catalogue().charter;
    desk.ok(&["plugin", "catalogue", "renew", &out, "--key", &next])
        .await;
    assert_eq!(desk.catalogue().charter, charter);
    desk.ok(&[&appoint[..], &["--key", &next]].concat()).await;
    assert!(desk.catalogue().charter > charter);
    desk.check("list").await.expect("the new one alone");
}

#[corlith_db::test]
async fn a_site_searches_installs_and_updates_from_it(db: Db) {
    let desk = Desk::new().await;
    desk.page("fair");
    desk.package("fair", "1.0.0", 1_000);
    desk.build().await;
    let env = site_of(&desk, db, "out");
    let site = async |args: &[&str]| exec(&env, args).await;
    let ok = async |args: &[&str]| {
        let (result, out) = site(args).await;
        result.unwrap_or_else(|error| panic!("{args:?}: {error}\n{out}"));
        out
    };
    let (result, _) = site(&["plugin", "search"]).await;
    let why = result.expect_err("nobody looked yet").to_string();
    assert!(why.contains("--look"), "{why}");
    let said = ok(&["plugin", "search", "greet", "--look"]).await;
    assert!(
        said.contains("fair (1.0.0)\n  The fair: Greets people."),
        "{said}"
    );
    assert!(
        ok(&["plugin", "search", "nothing"])
            .await
            .contains("No plugin found")
    );

    let said = ok(&["plugin", "install", "fair"]).await;
    assert!(said.contains("Installed fair 1.0.0"), "{said}");
    assert!(said.contains("consent sha256"), "{said}");
    assert!(ok(&["plugin", "outdated"]).await.contains("up to date"));

    desk.package("fair", "1.1.0", 2_000);
    desk.write(
        "pages/fair/page/versions.yml",
        b"1.1.0: { security: true }\n",
    );
    desk.build().await;
    let said = ok(&["plugin", "outdated", "--look"]).await;
    assert!(said.contains("fair 1.0.0 -> 1.1.0 (security)"), "{said}");
    let (result, _) = site(&["plugin", "install", "fair"]).await;
    assert!(
        result
            .expect_err("installed")
            .to_string()
            .contains("plugin update fair")
    );
    let said = ok(&["plugin", "update", "fair"]).await;
    assert!(said.contains("fair 1.1.0"), "{said}");
    assert!(
        ok(&["plugin", "update", "fair"])
            .await
            .contains("Nothing to fetch")
    );

    // A file is still a file, and a name that is neither says so.
    let file = desk.path("packages/fair-1.0.0.tar.gz");
    let (result, _) = site(&["plugin", "install", &file]).await;
    let why = result
        .expect_err("older than the installed one")
        .to_string();
    assert!(!why.contains("list"), "{why}");
    assert!(site(&["plugin", "install", "unknown"]).await.0.is_err());
}
