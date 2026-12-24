//! Releases (docs/RELEASING.md): the check that a version may be released, and the archive of
//! one system with its licence list and software bill of materials, made the same way here and
//! by `.github/workflows/release.yml`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The systems a release is built for: the compiler's name of each and the archive's.
pub const SYSTEMS: [(&str, &str); 5] = [
    ("x86_64-unknown-linux-gnu", "linux-x86_64"),
    ("aarch64-unknown-linux-gnu", "linux-arm64"),
    ("aarch64-apple-darwin", "macos-arm64"),
    ("x86_64-apple-darwin", "macos-x86_64"),
    ("x86_64-pc-windows-msvc", "windows-x86_64"),
];

/// The licence list in every archive.
pub const THIRD_PARTY: &str = "THIRD-PARTY-LICENSES.txt";

/// The terms of the MIT licence, for a package that states it and holds no licence file.
const MIT: &str = "\
Permission is hereby granted, free of charge, to any person obtaining a copy of this software
and associated documentation files (the \"Software\"), to deal in the Software without
restriction, including without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or
substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING
BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.";

/// The names (their beginnings) of the files of a package that state its licence.
const LICENCE_FILES: [&str; 6] = [
    "license",
    "licence",
    "copying",
    "copyright",
    "notice",
    "unlicense",
];

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("cannot read {}: {error}", path.display()))
}

fn write(path: &Path, bytes: impl AsRef<[u8]>) -> Result<(), String> {
    fs::write(path, bytes).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// The version of the workspace, from the root `Cargo.toml`.
fn workspace_version(cargo_toml: &str) -> Result<String, String> {
    let manifest: toml::Table =
        toml::from_str(cargo_toml).map_err(|error| format!("Cargo.toml: {error}"))?;
    manifest
        .get("workspace")
        .and_then(|workspace| workspace.get("package"))
        .and_then(|package| package.get("version"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "Cargo.toml has no `workspace.package.version`".to_owned())
}

fn is_date(text: &str) -> bool {
    text.len() == 10
        && text.bytes().enumerate().all(|(at, byte)| {
            if at == 4 || at == 7 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}

/// The entry of `version` in the changelog: what stands under `## [version] - YYYY-MM-DD`.
fn changelog_entry(changelog: &str, version: &str) -> Result<String, String> {
    let heading = format!("## [{version}]");
    let mut lines = changelog.lines();
    let date = lines
        .by_ref()
        .find_map(|line| line.strip_prefix(&heading))
        .ok_or_else(|| {
            format!("CHANGELOG.md has no entry `{heading} - YYYY-MM-DD` for this version")
        })?;
    if !date.strip_prefix(" - ").is_some_and(is_date) {
        return Err(format!(
            "CHANGELOG.md: the heading `{heading}` needs the date of the release, ` - YYYY-MM-DD`"
        ));
    }
    let entry: Vec<&str> = lines
        // The next version, or the list of links at the end.
        .take_while(|line| !line.starts_with("## ") && !line.starts_with('['))
        .collect();
    let entry = entry.join("\n").trim().to_owned();
    if !entry.lines().any(|line| line.starts_with("- ")) {
        return Err(format!("CHANGELOG.md: the entry of {version} says nothing"));
    }
    Ok(entry)
}

/// What the release of `wanted` (the version, or its tag `v…`) says about itself, or why it
/// must not be made: the version of the workspace and the changelog must agree with it.
fn release_notes(wanted: &str, cargo_toml: &str, changelog: &str) -> Result<String, String> {
    let wanted = wanted.strip_prefix('v').unwrap_or(wanted);
    let version = semver::Version::parse(wanted)
        .map_err(|error| format!("`{wanted}` is not a version: {error}"))?;
    if !version.build.is_empty() {
        return Err(format!(
            "`{wanted}` has build metadata (`+…`), which an image tag cannot hold"
        ));
    }
    let workspace = workspace_version(cargo_toml)?;
    if workspace != wanted {
        return Err(format!(
            "the workspace's version (Cargo.toml) is {workspace}, not {wanted}"
        ));
    }
    changelog_entry(changelog, wanted)
}

/// `cargo xtask release-check`: whether `version` may be released from the sources as they are.
/// With `notes`, the changelog's entry is written there, for the text of the release.
pub fn check(root: &Path, version: &str, notes: Option<&Path>) -> Result<(), String> {
    let entry = release_notes(
        version,
        &read(&root.join("Cargo.toml"))?,
        &read(&root.join("CHANGELOG.md"))?,
    )?;
    if let Some(notes) = notes {
        write(notes, format!("{entry}\n"))?;
    }
    println!("The version and the changelog agree with {version}.");
    Ok(())
}

/// A package of others that is part of what a release hands out.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Part {
    /// `cargo` or `npm`.
    kind: &'static str,
    name: String,
    version: String,
    /// The SPDX expression the package states.
    licence: String,
    sha256: Option<String>,
    /// Who the package says wrote it.
    authors: String,
    /// Where its files are.
    dir: PathBuf,
}

impl Part {
    fn purl(&self) -> String {
        let name = self.name.replace('@', "%40");
        format!("pkg:{}/{name}@{}", self.kind, self.version)
    }
}

/// The packages (name, version) of `cargo tree --prefix none --format {p}` output.
fn linked(tree: &str) -> BTreeSet<(String, String)> {
    tree.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let name = words.next()?;
            let version = words.next()?.strip_prefix('v')?;
            Some((name.to_owned(), version.to_owned()))
        })
        .collect()
}

/// The registry packages among `wanted`, from `cargo metadata` output, with the checksums of
/// `Cargo.lock`. Corlith's own crates have no source and are not among them.
fn crates(
    metadata: &str,
    lock: &str,
    wanted: &BTreeSet<(String, String)>,
) -> Result<Vec<Part>, String> {
    let metadata: Value =
        serde_json::from_str(metadata).map_err(|error| format!("cargo metadata: {error}"))?;
    let lock: toml::Table = toml::from_str(lock).map_err(|error| format!("Cargo.lock: {error}"))?;
    let checksums: BTreeMap<(&str, &str), &str> = lock
        .get("package")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|package| {
            let field = |name| package.get(name).and_then(toml::Value::as_str);
            Some(((field("name")?, field("version")?), field("checksum")?))
        })
        .collect();
    let mut parts = Vec::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let text = |name: &str| package[name].as_str().unwrap_or_default().to_owned();
        let (name, version) = (text("name"), text("version"));
        if package["source"].is_null() || !wanted.contains(&(name.clone(), version.clone())) {
            continue;
        }
        let licence = match (
            package["license"].as_str(),
            package["license_file"].as_str(),
        ) {
            // The old way of writing a choice.
            (Some(expression), _) => expression.replace('/', " OR "),
            (None, Some(_)) => "LicenseRef-in-package".to_owned(),
            (None, None) => return Err(format!("{name} {version} states no licence")),
        };
        let authors: Vec<&str> = package["authors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        parts.push(Part {
            kind: "cargo",
            authors: authors.join(", "),
            sha256: checksums
                .get(&(name.as_str(), version.as_str()))
                .map(|sum| (*sum).to_owned()),
            dir: Path::new(&text("manifest_path"))
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default(),
            name,
            version,
            licence,
        });
    }
    if parts.is_empty() {
        return Err("the program's dependency graph names no package".to_owned());
    }
    parts.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(parts)
}

/// The npm packages the built frontend is made of: what `package-lock.json` does not install
/// for development alone.
fn npm_packages(lock: &str, frontend: &Path) -> Result<Vec<Part>, String> {
    let lock: Value =
        serde_json::from_str(lock).map_err(|error| format!("package-lock.json: {error}"))?;
    let mut parts = Vec::new();
    for (at, package) in lock["packages"].as_object().into_iter().flatten() {
        let Some((_, name)) = at.rsplit_once("node_modules/") else {
            continue;
        };
        let only_for_development = ["dev", "devOptional", "optional", "peer"]
            .iter()
            .any(|flag| package[*flag].as_bool() == Some(true));
        if only_for_development {
            continue;
        }
        let version = package["version"].as_str().unwrap_or_default();
        let licence = package["license"]
            .as_str()
            .ok_or_else(|| format!("the npm package {name} states no licence"))?;
        parts.push(Part {
            kind: "npm",
            name: name.to_owned(),
            version: version.to_owned(),
            licence: licence.to_owned(),
            sha256: None,
            authors: package["author"].as_str().unwrap_or_default().to_owned(),
            dir: frontend.join(at),
        });
    }
    if parts.is_empty() {
        return Err("package-lock.json names no package of the frontend".to_owned());
    }
    parts.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(parts)
}

/// The licence files of the package in `dir` and in the folders directly in it, where bundled C
/// libraries keep theirs: each file's text.
fn licence_texts(dir: &Path) -> Vec<String> {
    let entries = |dir: &Path| -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        found.sort();
        found
    };
    let is_licence = |path: &Path| {
        let name = path.file_name().and_then(|name| name.to_str());
        let name = name.unwrap_or_default().to_ascii_lowercase();
        path.is_file()
            && LICENCE_FILES.iter().any(|start| name.starts_with(start))
            && ![".rs", ".js", ".ts"].iter().any(|end| name.ends_with(end))
    };
    let top = entries(dir);
    let below = top
        .iter()
        .filter(|path| path.is_dir() && !path.ends_with("node_modules"))
        .flat_map(|path| entries(path));
    top.iter()
        .cloned()
        .chain(below)
        .filter(|path| is_licence(path))
        .filter_map(|path| fs::read(path).ok())
        .map(|bytes| {
            String::from_utf8_lossy(&bytes)
                .replace("\r\n", "\n")
                .trim()
                .to_owned()
        })
        .filter(|text| !text.is_empty())
        .collect()
}

/// The licence list: every package with its licence, then every licence text once, with the
/// packages it came with.
fn licence_list(parts: &[Part]) -> String {
    let mut list = String::from(
        "Software of others that is part of Corlith\n\
         ==========================================\n\n\
         Corlith itself is under the Apache License 2.0 (the file LICENSE). The program also\n\
         contains the Rust standard library (MIT or Apache-2.0), SQLite (public domain) and\n\
         the packages below; the files of the administration (public/build) contain the npm\n\
         packages. Where a package offers a choice of licences, any one of them applies. The\n\
         source of each is at https://crates.io/crates/NAME/VERSION or\n\
         https://www.npmjs.com/package/NAME.\n\n",
    );
    let mut texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut standard_mit = false;
    for part in parts {
        let name = format!("{} {} ({})", part.name, part.version, part.kind);
        let found = licence_texts(&part.dir);
        let note = match found.is_empty() {
            false => String::new(),
            true if part.authors.is_empty() => ", the package holds no licence file".to_owned(),
            true => format!(", the package holds no licence file; by {}", part.authors),
        };
        // The Apache text is the file LICENSE; the MIT one stands below, once.
        standard_mit |= found.is_empty()
            && part.licence.contains("MIT")
            && !part.licence.contains("Apache-2.0");
        list.push_str(&format!("{name}: {}{note}\n", part.licence));
        for text in found {
            let users = texts.entry(text).or_default();
            if !users.contains(&name) {
                users.push(name.clone());
            }
        }
    }
    let mut grouped: Vec<(Vec<String>, String)> = texts
        .into_iter()
        .map(|(text, users)| (users, text))
        .collect();
    grouped.sort();
    for (users, text) in grouped {
        list.push_str(&format!(
            "\n------------------------------------------------------------------------\n\
             With: {}\n\n{text}\n",
            users.join(", ")
        ));
    }
    if standard_mit {
        list.push_str(&format!(
            "\n------------------------------------------------------------------------\n\
             The MIT licence, for the packages above that state it and hold no licence file\n\n\
             {MIT}\n"
        ));
    }
    list
}

/// The software bill of materials of one archive, CycloneDX 1.5.
fn bill_of_materials(version: &str, system: &str, parts: &[Part]) -> String {
    let components: Vec<Value> = parts
        .iter()
        .map(|part| {
            let mut component = json!({
                "type": "library",
                "bom-ref": part.purl(),
                "name": part.name,
                "version": part.version,
                "purl": part.purl(),
                "licenses": [{ "expression": part.licence }],
            });
            if let Some(sum) = &part.sha256 {
                component["hashes"] = json!([{ "alg": "SHA-256", "content": sum }]);
            }
            component
        })
        .collect();
    let mut bill = json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": { "component": {
            "type": "application",
            "name": "corlith",
            "version": version,
            "description": format!("Corlith for {system}"),
        }},
        "components": components,
    });
    // Required by those who read it; made of the content, so that the same build names itself
    // the same.
    let digest = hex(&Sha256::digest(bill.to_string()));
    bill["serialNumber"] = json!(format!(
        "urn:uuid:{}-{}-8{}-8{}-{}",
        &digest[..8],
        &digest[8..12],
        &digest[13..16],
        &digest[17..20],
        &digest[20..32]
    ));
    format!("{bill:#}\n")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The README of an archive for `system`.
fn archive_readme(version: &str, system: &str) -> String {
    let (program, first) = if system.starts_with("windows") {
        (
            ".\\corlith.exe",
            "Open PowerShell in this folder (in Explorer, type powershell in the address bar).",
        )
    } else {
        ("./corlith", "Open a terminal in this folder.")
    };
    format!(
        "Corlith {version} for {system}\n\n\
         What is here: the program, the files of the administration (public/build; the program\n\
         needs them), the licence (LICENSE, NOTICE) and the licences of the software it\n\
         contains ({THIRD_PARTY}).\n\n\
         Try it on your own computer\n\
         {first}\n\n\
         1. {program} setup\n\
         2. Open http://localhost:8080/setup and give the setup code that the program prints.\n\
         \x20  Answer the steps; at the end you are signed in. Ctrl-C stops the server.\n\
         3. From then on start the site with: {program} serve\n\n\
         The site is kept in the folder storage, beside the program, and its settings in\n\
         corlith.toml. For a real site, and before\n\
         you replace this folder with a newer version, read the guide:\n\
         https://github.com/corlith-org/corlith/blob/v{version}/docs/guide/installing.md\n\
         It also says how to check that this download is the one that was published.\n"
    )
}

/// Put the folder `name` of `dir` into `dir/name.tar.gz`, or for Windows `dir/name.zip`.
/// The tar file holds no owner and no time of this machine.
fn pack(dir: &Path, name: &str, zip: bool) -> Result<PathBuf, String> {
    let archive = dir.join(format!("{name}.{}", if zip { "zip" } else { "tar.gz" }));
    if zip {
        // Windows' own tar writes zip files; the one of a Unix shell in the path does not.
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let status = Command::new(Path::new(&root).join("System32").join("tar.exe"))
            .args(["-a", "-c", "-f"])
            .arg(format!("{name}.zip"))
            .arg(name)
            .current_dir(dir)
            .status()
            .map_err(|error| format!("could not run tar: {error}"))?;
        return status
            .success()
            .then_some(archive)
            .ok_or_else(|| format!("tar failed with {status}"));
    }
    let failed = |error: std::io::Error| format!("cannot write {}: {error}", archive.display());
    let file = fs::File::create(&archive).map_err(failed)?;
    let mut tar = tar::Builder::new(GzEncoder::new(file, Compression::best()));
    let mut waiting = vec![PathBuf::from(name)];
    while let Some(at) = waiting.pop() {
        let path = dir.join(&at);
        let mut header = tar::Header::new_gnu();
        header.set_mtime(0);
        if path.is_dir() {
            let mut inside: Vec<PathBuf> = fs::read_dir(&path)
                .map_err(failed)?
                .flatten()
                .map(|entry| at.join(entry.file_name()))
                .collect();
            // Last in, first out: the names come out in order.
            inside.sort_by(|a, b| b.cmp(a));
            waiting.extend(inside);
            header.set_entry_type(tar::EntryType::Directory);
            // The site's data: the database holds password hashes and sessions.
            let data = at.file_name().is_some_and(|file| file == "storage");
            header.set_mode(if data { 0o700 } else { 0o755 });
            header.set_size(0);
            tar.append_data(&mut header, &at, std::io::empty())
                .map_err(failed)?;
        } else {
            let bytes = fs::read(&path).map_err(failed)?;
            let program = at.file_name().is_some_and(|file| file == "corlith");
            header.set_mode(if program { 0o755 } else { 0o644 });
            header.set_size(bytes.len() as u64);
            tar.append_data(&mut header, &at, bytes.as_slice())
                .map_err(failed)?;
        }
    }
    tar.into_inner()
        .and_then(GzEncoder::finish)
        .map_err(failed)?;
    Ok(archive)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("cannot copy {}: {error}", from.display());
    fs::create_dir_all(to).map_err(failed)?;
    for entry in fs::read_dir(from).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target).map_err(failed)?;
        }
    }
    Ok(())
}

/// The output of a command that must succeed; what it says about a failure goes to the log.
fn output(program: &str, args: &[&str], dir: &Path) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|error| format!("could not run {program}: {error}"))?;
    if !output.status.success() {
        return Err(format!("{program} failed with {}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The system the compiler builds for here, and the archive's name of it.
fn host_system(rustc: &str) -> Result<(&'static str, &'static str), String> {
    let host = rustc
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .unwrap_or_default();
    SYSTEMS
        .into_iter()
        .find(|(triple, _)| *triple == host)
        .ok_or_else(|| format!("no release is built for `{host}`"))
}

/// Everything in the archive beside the program and the frontend's files, and the bill of
/// materials: made from the lock files and the sources of the packages.
pub fn assemble(root: &Path, target: &Path) -> Result<PathBuf, String> {
    let (triple, system) = host_system(&output("rustc", &["-vV"], root)?)?;
    let version = workspace_version(&read(&root.join("Cargo.toml"))?)?;
    let tree = output(
        "cargo",
        &[
            "tree",
            "--locked",
            "--package",
            "corlith-cli",
            "--target",
            triple,
            "--edges",
            "normal,no-proc-macro",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ],
        root,
    )?;
    let metadata = output(
        "cargo",
        &[
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            triple,
        ],
        root,
    )?;
    let mut parts = crates(&metadata, &read(&root.join("Cargo.lock"))?, &linked(&tree))?;
    let frontend = root.join("frontend");
    parts.extend(npm_packages(
        &read(&frontend.join("package-lock.json"))?,
        &frontend,
    )?);

    let dist = target.join("dist");
    let name = format!("corlith-{version}-{system}");
    let folder = dist.join(&name);
    // What an earlier run left.
    if folder.exists() {
        fs::remove_dir_all(&folder)
            .map_err(|error| format!("cannot clear {}: {error}", folder.display()))?;
    }
    copy_tree(&root.join("public/build"), &folder.join("public/build"))?;
    let program = format!("corlith{}", std::env::consts::EXE_SUFFIX);
    let built = target.join("release").join(&program);
    fs::copy(&built, folder.join(&program))
        .map_err(|error| format!("cannot copy {}: {error}", built.display()))?;
    for file in ["LICENSE", "NOTICE"] {
        write(&folder.join(file), read(&root.join(file))?)?;
    }
    write(&folder.join(THIRD_PARTY), licence_list(&parts))?;
    write(&folder.join("README.txt"), archive_readme(&version, system))?;
    // The default database is a file in it, and the program does not make the folder.
    fs::create_dir(folder.join("storage"))
        .map_err(|error| format!("cannot make the storage folder: {error}"))?;
    let archive = pack(&dist, &name, system.starts_with("windows"))?;
    write(
        &dist.join(format!("{name}.cdx.json")),
        bill_of_materials(&version, system, &parts),
    )?;
    fs::remove_dir_all(&folder)
        .map_err(|error| format!("cannot clear {}: {error}", folder.display()))?;
    let bytes = fs::read(&archive).map_err(|error| format!("cannot read the archive: {error}"))?;
    println!("{}  {}", hex(&Sha256::digest(bytes)), archive.display());
    Ok(archive)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "[workspace.package]\nversion = \"1.2.3\"\n";
    const CHANGELOG: &str = "# Changelog\n\n## [Unreleased]\n\n## [1.2.3] - 2027-01-02\n\n\
        ### Added\n\n- A thing.\n\n## [1.2.2] - 2027-01-01\n\n- Before.\n\n\
        [1.2.3]: https://example.org\n";

    #[test]
    fn a_release_needs_the_version_the_changelog_and_the_tag_to_agree() {
        let notes = |wanted, manifest, changelog| release_notes(wanted, manifest, changelog);
        for wanted in ["1.2.3", "v1.2.3"] {
            assert_eq!(
                notes(wanted, MANIFEST, CHANGELOG).expect("agrees"),
                "### Added\n\n- A thing."
            );
        }
        let says = |wanted, manifest, changelog, what: &str| {
            let error = notes(wanted, manifest, changelog).expect_err(what);
            assert!(error.contains(what), "{error}");
        };
        says("v1.2.4", MANIFEST, CHANGELOG, "is 1.2.3, not 1.2.4");
        says("v1.2", MANIFEST, CHANGELOG, "not a version");
        says("v1.2.3+4", MANIFEST, CHANGELOG, "build metadata");
        says("vv1.2.3", MANIFEST, CHANGELOG, "not a version");
        says("1.2.3", "[workspace]\n", CHANGELOG, "workspace.package");
        let none = "# Changelog\n\n## [Unreleased]\n\n- A thing.\n";
        says("1.2.3", MANIFEST, none, "has no entry");
        let undated = CHANGELOG.replace(" - 2027-01-02", "");
        says("1.2.3", MANIFEST, &undated, "needs the date");
        let unsure = CHANGELOG.replace("2027-01-02", "2027-01-??");
        says("1.2.3", MANIFEST, &unsure, "needs the date");
        let empty = CHANGELOG.replace("- A thing.\n", "");
        says("1.2.3", MANIFEST, &empty, "says nothing");
    }

    /// The repository's changelog is in the form the check reads: `Unreleased` first, and every
    /// version under it dated.
    #[test]
    fn the_changelog_is_in_the_form_the_check_reads() {
        let root = crate::repo_root();
        let changelog = read(&root.join("CHANGELOG.md")).expect("CHANGELOG.md");
        let headings: Vec<&str> = changelog
            .lines()
            .filter_map(|line| line.strip_prefix("## "))
            .collect();
        assert_eq!(headings.first(), Some(&"[Unreleased]"));
        for heading in &headings[1..] {
            let (version, _) = heading[1..].split_once(']').expect(heading);
            changelog_entry(&changelog, version).expect(heading);
        }
        // Every crate has the version that is checked.
        let manifest = read(&root.join("Cargo.toml")).expect("Cargo.toml");
        workspace_version(&manifest).expect("a version");
        let crates = fs::read_dir(root.join("crates")).expect("crates");
        for entry in crates.flatten() {
            let manifest = read(&entry.path().join("Cargo.toml")).expect("a crate");
            assert!(
                manifest
                    .lines()
                    .any(|line| line == "version.workspace = true"),
                "{}",
                entry.path().display()
            );
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("corlith-xtask-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temporary folder");
        dir
    }

    #[test]
    fn licences_and_the_bill_name_what_is_linked() {
        let dir = scratch("licences");
        let package = dir.join("a");
        fs::create_dir_all(package.join("bundled")).expect("folders");
        fs::write(package.join("LICENSE-MIT"), "MIT words\r\n").expect("written");
        fs::write(package.join("bundled/COPYING"), "C words").expect("written");
        fs::write(package.join("license.rs"), "fn no() {}").expect("written");

        let tree = "corlith-cli v0.1.0 (/x)\na v1.0.0\na v1.0.0 (*)\nb v2.0.0\n";
        let metadata = json!({ "packages": [
            { "name": "corlith-cli", "version": "0.1.0", "source": null },
            { "name": "a", "version": "1.0.0", "source": "registry", "license": "MIT/Apache-2.0",
              "manifest_path": package.join("Cargo.toml") },
            { "name": "b", "version": "2.0.0", "source": "registry", "license": "MIT",
              "manifest_path": dir.join("b/Cargo.toml") },
            { "name": "unused", "version": "1.0.0", "source": "registry", "license": "MIT" },
        ]})
        .to_string();
        let lock = "[[package]]\nname = \"a\"\nversion = \"1.0.0\"\nchecksum = \"ab\"\n";
        let mut parts = crates(&metadata, lock, &linked(tree)).expect("parts");
        let npm = json!({ "packages": {
            "": { "name": "corlith-frontend" },
            "node_modules/@s/c": { "version": "3.0.0", "license": "MIT" },
            "node_modules/tool": { "version": "1.0.0", "license": "MIT", "dev": true },
        }})
        .to_string();
        parts.extend(npm_packages(&npm, &dir).expect("npm"));
        assert_eq!(
            parts.iter().map(Part::purl).collect::<Vec<_>>(),
            [
                "pkg:cargo/a@1.0.0",
                "pkg:cargo/b@2.0.0",
                "pkg:npm/%40s/c@3.0.0"
            ]
        );

        let list = licence_list(&parts);
        assert!(
            list.contains("a 1.0.0 (cargo): MIT OR Apache-2.0\n"),
            "{list}"
        );
        assert!(list.contains("b 2.0.0 (cargo): MIT, the package holds no licence file"));
        assert!(
            list.contains("With: a 1.0.0 (cargo)\n\nMIT words\n"),
            "{list}"
        );
        assert!(list.contains("\n\nC words\n"));
        assert!(!list.contains("fn no"));
        assert!(
            list.contains("The MIT licence, for"),
            "b states MIT and no Apache"
        );

        let bill: Value = serde_json::from_str(&bill_of_materials("1.2.3", "linux-x86_64", &parts))
            .expect("JSON");
        // What actions/attest asks of a CycloneDX file.
        assert_eq!(bill["bomFormat"], "CycloneDX");
        assert_eq!(bill["specVersion"], "1.5");
        let serial = bill["serialNumber"].as_str().expect("a serial number");
        assert!(
            serial.starts_with("urn:uuid:") && serial.len() == 45,
            "{serial}"
        );
        assert_eq!(bill["components"].as_array().map(Vec::len), Some(3));
        assert_eq!(bill["components"][0]["hashes"][0]["content"], "ab");

        let unstated = metadata.replace("\"license\":\"MIT\",", "");
        assert!(crates(&unstated, lock, &linked(tree)).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn an_archive_holds_the_folder_and_marks_the_program_to_run() {
        let dir = scratch("pack");
        fs::create_dir_all(dir.join("n/public")).expect("folders");
        fs::write(dir.join("n/corlith"), "program").expect("written");
        fs::write(dir.join("n/public/a.js"), "script").expect("written");
        fs::create_dir(dir.join("n/storage")).expect("folder");
        let archive = pack(&dir, "n", false).expect("packed");
        let first = fs::read(&archive).expect("read");
        let file = fs::File::open(&archive).expect("open");
        let mut entries = Vec::new();
        for entry in tar::Archive::new(flate2::read::GzDecoder::new(file))
            .entries()
            .expect("entries")
        {
            let entry = entry.expect("entry");
            let path = entry.path().expect("path").to_string_lossy().into_owned();
            entries.push((
                path.trim_end_matches('/').to_owned(),
                entry.header().mode().expect("mode"),
            ));
        }
        assert_eq!(
            entries,
            [
                ("n".to_owned(), 0o755),
                ("n/corlith".to_owned(), 0o755),
                ("n/public".to_owned(), 0o755),
                ("n/public/a.js".to_owned(), 0o644),
                ("n/storage".to_owned(), 0o700),
            ]
        );
        pack(&dir, "n", false).expect("packed again");
        assert_eq!(fs::read(&archive).expect("read"), first);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_release_is_built_for_five_systems() {
        for (triple, system) in SYSTEMS {
            let rustc = format!("rustc 1\nhost: {triple}\n");
            assert_eq!(host_system(&rustc), Ok((triple, system)));
        }
        assert!(host_system("host: riscv64gc-unknown-linux-gnu\n").is_err());
        for (system, program) in [
            ("windows-x86_64", ".\\corlith.exe"),
            ("linux-arm64", "./corlith"),
        ] {
            let readme = archive_readme("1.2.3", system);
            let at = |command: &str| readme.find(&format!("{program} {command}\n"));
            assert!(
                at("setup").is_some() && at("setup") < at("serve"),
                "{readme}"
            );
        }
    }
}
