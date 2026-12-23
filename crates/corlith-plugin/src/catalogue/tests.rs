use super::*;
use crate::generate_keypair;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";
const HERE: Version = Version::new(0, 1, 0);

fn release(version: &str) -> Release {
    Release {
        version: version.parse().expect("version"),
        path: format!("files/forms-{version}.tar.gz"),
        size: 10,
        sha256: sha256(b"x"),
        publisher: "ab".repeat(32),
        interface: "0.3".into(),
        corlith: ">=0.1.0".parse().expect("range"),
        needs: BTreeMap::new(),
        uses: BTreeMap::new(),
        released_at: 1,
        news: vec!["First".into()],
        capabilities: vec!["log".into()],
        security: false,
        withdrawn: None,
    }
}

pub(super) fn entry() -> Entry {
    Entry {
        id: Identifier::new("forms").expect("id"),
        name: "Forms".into(),
        summary: "Make forms.".into(),
        author: "Corlith".into(),
        license: "Apache-2.0".into(),
        categories: vec!["Forms".into()],
        keywords: vec!["contact".into()],
        page: Some("/extend/plugins/forms".into()),
        emblem: Some(Emblem::new(PNG).expect("emblem")),
        pictures: vec![Picture {
            path: "pictures/forms.jpg".into(),
            size: 5,
            sha256: sha256(b"y"),
            alt: "A form".into(),
        }],
        texts: Texts::default(),
        versions: vec![release("1.1.0"), release("1.0.0")],
    }
}

fn catalogue() -> Catalogue {
    Catalogue {
        format: FORMAT,
        name: "example.org".into(),
        charter: 0,
        sequence: 1,
        issued_at: 1,
        withdrawn_publishers: Vec::new(),
        publishers: Vec::new(),
        plugins: vec![entry()],
    }
}

fn why(change: impl FnOnce(&mut Catalogue)) -> String {
    let mut changed = catalogue();
    change(&mut changed);
    changed.check().expect_err("refused").to_string()
}

#[test]
fn what_is_signed_reads_back_the_same() {
    let (key, public) = generate_keypair();
    let file = SignedCatalogue::sign(&catalogue(), &[key], None).expect("signs");
    let read = SignedCatalogue::read(&file.to_bytes().expect("bytes")).expect("reads");
    assert_eq!(read, file);
    assert_eq!(read.signed_by(), BTreeSet::from([public]));
    let parsed = Catalogue::parse(&read.catalogue).expect("parses");
    assert_eq!(parsed, catalogue());
}

#[test]
fn one_changed_byte_ends_the_signature() {
    let (key, _) = generate_keypair();
    let mut file = SignedCatalogue::sign(&catalogue(), &[key], None).expect("signs");
    file.catalogue = file.catalogue.replace("Make forms.", "Make  forms.");
    assert!(file.signed_by().is_empty());
}

#[test]
fn a_path_cannot_leave_the_catalogue() {
    for good in ["a.tar.gz", "files/forms-1.0.0+b.tar.gz", "a/b/c"] {
        assert!(check_path(good).is_ok(), "{good}");
    }
    for bad in [
        "",
        "/a",
        "//evil.example/a",
        "a//b",
        "../a",
        "a/../b",
        "a/./b",
        ".hidden",
        "https://evil.example/a",
        "a?b",
        "a#b",
        "a\\b",
        "a%2e%2e/b",
        "%2e%2e/b",
        "..%2fb",
        "a%2Fb",
        "a%5cb",
        "a/..",
        "..",
        "/downloads/other.tar.gz",
        "files/a.tar.gz?version=2",
        "a;b",
        "a:b",
        "a/",
        "a\u{2215}b",
        "a b",
        "a@b",
        "é",
    ] {
        assert!(check_path(bad).is_err(), "{bad}");
    }
    assert!(check_path(&"a".repeat(MAX_PATH + 1)).is_err());
    for page in ["extend", "//evil.example", "/a?b", "javascript:x"] {
        let why = why(|c| c.plugins[0].page = Some(page.into()));
        assert!(why.contains("page"), "{page}: {why}");
    }
}

#[test]
fn texts_are_short_and_hide_nothing() {
    for bad in ["", "  ", "a\nb", "a\u{202e}b", "a\u{200b}b", "a\u{7}"] {
        assert!(why(|c| c.plugins[0].summary = bad.into()).contains("summary"));
    }
    assert!(why(|c| c.plugins[0].name = "x".repeat(201)).contains("longer"));
    // Markup is text like any other: it is shown as it stands.
    let mut with_markup = catalogue();
    with_markup.plugins[0].summary = "<script>alert(1)</script>".into();
    with_markup.check().expect("plain text");
}

#[test]
fn a_catalogue_is_taken_whole_or_not() {
    assert!(why(|c| c.format = 2).contains("format 2"));
    assert!(why(|c| c.plugins.push(entry())).contains("listed twice"));
    let first = |change: fn(&mut Entry)| why(|c| change(&mut c.plugins[0]));
    assert!(first(|e| e.versions.clear()).contains("versions"));
    assert!(first(|e| e.versions.reverse()).contains("newest first"));
    assert!(first(|e| e.versions[0].size = 0).contains("bytes"));
    assert!(first(|e| e.versions[0].size = MAX_PACKAGE_BYTES + 1).contains("bytes"));
    assert!(first(|e| e.versions[0].sha256 = "AB".repeat(32)).contains("hex"));
    assert!(first(|e| e.pictures[0].path = "../x".into()).contains("path"));
    assert!(first(|e| e.versions[1].path = "/uploads/x".into()).contains("path"));
    let hidden = first(|e| {
        e.texts.does = vec![Group {
            title: "Build".into(),
            points: vec!["a\u{202e}b".into()],
        }];
    });
    assert!(hidden.contains("does"), "{hidden}");
    let svg = first(|e| {
        e.emblem = Some(Emblem {
            data: "PHN2Zz4=".into(),
        });
    });
    assert!(svg.contains("emblem"));
    assert!(Catalogue::parse("{}").is_err());
    assert!(SignedCatalogue::read(b"[]").is_err());
    assert!(SignedCatalogue::read(&vec![b' '; MAX_FILE_BYTES + 1]).is_err());
}

#[test]
fn the_newest_that_fits_and_was_not_withdrawn_is_offered() {
    let offered = |entry: &Entry, withdrawn: &[WithdrawnKey]| {
        let found = entry.offered(&HERE, withdrawn);
        found.map(|release| release.version.to_string())
    };
    let mut entry = entry();
    assert_eq!(offered(&entry, &[]).as_deref(), Some("1.1.0"));
    entry.versions[0].interface = "0.9".into();
    assert_eq!(offered(&entry, &[]).as_deref(), Some("1.0.0"));
    let needs = "0.9".to_owned();
    let misfit = entry.versions[0].misfit(&HERE);
    assert_eq!(misfit, Some(Misfit::Interface { needs }));
    entry.versions[0].interface = "0.3".into();
    entry.versions[0].corlith = ">=0.2.0".parse().expect("range");
    assert_eq!(offered(&entry, &[]).as_deref(), Some("1.0.0"));
    entry.versions[1].withdrawn = Some("It lost entries".into());
    assert_eq!(offered(&entry, &[]), None);
    entry.versions[1].withdrawn = None;
    let key = WithdrawnKey {
        key: "ab".repeat(32),
        reason: "Stolen".into(),
    };
    assert_eq!(offered(&entry, &[key]), None);
}

#[test]
fn an_update_is_for_security_if_any_step_on_the_way_is() {
    let mut entry = entry();
    entry.versions.insert(0, release("1.2.0"));
    entry.versions[1].security = true;
    let v = |minor| Version::new(1, minor, 0);
    assert!(entry.closes_a_hole(&v(0), &v(2)));
    assert!(!entry.closes_a_hole(&v(1), &v(2)));
}

#[test]
fn a_file_is_the_listed_one_or_nothing() {
    let mut release = release("1.0.0");
    release.size = 1;
    release.check_file(b"x").expect("the file");
    assert!(release.check_file(b"y").is_err(), "other contents");
    assert!(release.check_file(b"").is_err(), "cut off");
    release.size = 2;
    assert!(release.check_file(b"x").is_err(), "other size");
}

#[test]
fn a_package_is_what_the_catalogue_says_or_nothing() {
    let manifest = |id: &str, version: &str, asks: &str| {
        format!(
            "id = \"{id}\"\nname = \"F\"\nversion = \"{version}\"\napi_version = \"0.3\"\ncapabilities = [{asks}]"
        )
    };
    let (key, public) = generate_keypair();
    let package = |id: &str, version: &str, asks: &str| {
        let bytes = manifest(id, version, asks).into_bytes();
        let mut package = Package::new(bytes, b"wasm".to_vec()).expect("package");
        package.sign(&key);
        package
    };
    let mut listed = release("1.0.0");
    listed.publisher = public;
    let id = Identifier::new("forms").expect("id");
    let check = |package: &Package| listed.check_package(&id, package);
    check(&package("forms", "1.0.0", "\"log\"")).expect("as listed");
    for (other, what) in [
        (package("surveys", "1.0.0", "\"log\""), "id"),
        (package("forms", "0.9.0", "\"log\""), "version"),
        (package("forms", "1.0.0", "\"log\", \"kv\""), "asks for"),
        (package("forms", "1.0.0", ""), "asks for"),
    ] {
        let error = check(&other).expect_err("refused").to_string();
        assert!(error.contains(what), "{error}");
    }
    let mut foreign = package("forms", "1.0.0", "\"log\"");
    foreign.sign(&generate_keypair().0);
    assert!(check(&foreign).is_err(), "another publisher");
}

#[test]
fn a_new_issue_has_a_later_date_and_a_higher_number() {
    let mut next = catalogue();
    next.issue(5_000_000, 7);
    assert_eq!((next.issued_at, next.sequence), (5_000_000, 5_000_000));
    // A number that ran ahead of the clock still goes up.
    next.issue(5_000_000, 9_000_000);
    assert_eq!((next.issued_at, next.sequence), (5_000_000, 9_000_001));
    assert_eq!(next.age_days(5_000_000 + 3 * 86_400), 3);
    assert_eq!(next.age_days(0), 0, "a clock that is behind");
}

/// Holds for the empty lists and for whatever is filled in; that they are hex and different is
/// checked when a release is compiled.
#[test]
fn the_keys_that_come_with_corlith_are_points_of_the_curve() {
    let official = corlith_core::official::OfficialKeys::default();
    let all = official.working.iter().chain(&official.reserve);
    for key in all.chain(&official.publisher_keys) {
        let bytes: Option<[u8; 32]> = hex::decode(key).ok().and_then(|b| b.try_into().ok());
        assert!(
            bytes.is_some_and(|b| ed25519_dalek::VerifyingKey::from_bytes(&b).is_ok()),
            "{key}"
        );
    }
}

/// What two readers could read differently, or what could exhaust one, is no catalogue.
#[test]
fn attack_a_file_is_read_in_one_way_or_not_at_all() {
    let (secret, _) = crate::generate_keypair();
    let file = SignedCatalogue::sign(&catalogue(), &[secret], None).expect("signs");
    let good = serde_json::to_string(&file).expect("json");
    SignedCatalogue::read(good.as_bytes()).expect("reads");
    let inside = |more: &str| format!("{{{more},{}", &good[1..]);
    let deep = format!("\"format\":{}1{}", "[".repeat(100_000), "]".repeat(100_000));
    for bad in [
        format!("{good}x"),
        format!("{good}{good}"),
        inside("\"format\":1"),
        inside("\"catalogue\":\"{}\""),
        inside(&deep),
        good.replacen("\"format\":1", "\"format\":1e400", 1),
        good.replacen("\"format\":1", "\"format\":99999999999999999999999", 1),
    ] {
        assert!(SignedCatalogue::read(bad.as_bytes()).is_err());
    }
    let text = &file.catalogue;
    for bad in [
        format!("{text} {{}}"),
        format!("{{\"sequence\":1,{}", &text[1..]),
        format!("{{\"plugins\":[],{}", &text[1..]),
    ] {
        assert!(Catalogue::parse(&bad).is_err());
    }
}

#[test]
fn a_plugin_belongs_to_one_publisher_who_signs_it() {
    let publisher = |name: &str, key: &str| Publisher {
        name: name.into(),
        keys: vec![key.repeat(32)],
        page: None,
        checked: true,
        plugins: vec![Identifier::new("forms").expect("id")],
    };
    let mut listed = catalogue();
    listed.publishers = vec![publisher("Ada", "ab")];
    listed.check().expect("signed by her key");
    let id = &listed.plugins[0].id;
    assert_eq!(listed.publisher(id).map(|p| p.name.as_str()), Some("Ada"));
    let two = why(|c| c.publishers = vec![publisher("Ada", "ab"), publisher("Bo", "ab")]);
    assert!(two.contains("belongs to two"), "{two}");
    // Review 53, BD10: nobody is presented as Corlith or as the catalogue itself.
    for name in [
        "Corlith",
        "CORLITH Ltd",
        "C o r l i t h",
        "Cor\u{131}ith",
        "CorIith",
        "\u{421}orlith",
        "\u{ff23}orlith",
        "Official plugins",
        "example.org",
        "The Example.org team",
    ] {
        let taken = why(|c| c.publishers = vec![publisher(name, "ab")]);
        assert!(taken.contains("reads as Corlith's"), "{name}: {taken}");
    }
    let other = why(|c| c.publishers = vec![publisher("Bo", "cd")]);
    assert!(other.contains("signed by another than Bo"), "{other}");
}

/// What a later catalogue says beside what this version knows is passed over.
#[test]
fn unknown_fields_are_no_error() {
    let mut value = serde_json::to_value(catalogue()).expect("json");
    let new = serde_json::json!({ "kind": "new", "of": [1, 2] });
    value["themes"] = serde_json::json!([new]);
    value["plugins"][0]["price"] = new.clone();
    value["plugins"][0]["versions"][0]["channel"] = new.clone();
    value["publishers"] = serde_json::json!([{
        "name": "Ada", "keys": ["ab".repeat(32)], "plugins": ["forms", "later"], "since": new,
    }]);
    let read = Catalogue::parse(&value.to_string()).expect("reads");
    assert_eq!(read.plugins, catalogue().plugins);
    assert_eq!(read.publishers.len(), 1);
}
