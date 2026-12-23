//! `plugin catalogue build|renew|check|appoint`: making the signed list of plugins
//! that sites browse, and keeping it (`docs/guide/running-a-catalogue.md`). None of it needs a
//! site or a connection: a folder goes in, and a folder any web server can serve comes out.

use std::collections::{BTreeMap, BTreeSet, btree_map};
use std::fs;
use std::path::{Path, PathBuf};

use corlith_core::{Error, Identifier, Result};
use corlith_plugin::catalogue::trust::{Anchors, Charter, Kept, Trust};
use corlith_plugin::catalogue::{
    Catalogue, Emblem, Entry, FORMAT, Group, MAX_PACKAGE_BYTES, MAX_PICTURE_BYTES, OLD_AFTER_DAYS,
    Picture, Publisher, Release, SignedCatalogue, Texts, WithdrawnKey, picture_type, sha256,
};
use corlith_plugin::package::signing_key_from_hex;
use corlith_plugin::{Package, Verification};
use ed25519_dalek::SigningKey;
use serde::Deserialize;

use crate::{CatalogueCommand, Io};

/// The catalogue's file in the folder that is served.
const INDEX: &str = "index.json";
/// What the owner says of the catalogue, beside the plugins' folders.
const ABOUT: &str = "catalogue.yml";
/// What the owner says of a plugin's versions, beside its page.
const VERSIONS: &str = "versions.yml";
const FILES: &str = "files";
const PICTURES: &str = "pictures";

pub fn run(command: CatalogueCommand, io: &mut Io<'_>) -> Result<()> {
    let now = now()?;
    match command {
        CatalogueCommand::Build {
            pages,
            packages,
            out,
            keys,
            trust,
        } => build(&pages, &packages, &out, &Keys::read(&keys, trust)?, now, io),
        CatalogueCommand::Renew {
            folder,
            keys,
            trust,
        } => renew(&folder, &Keys::read(&keys, trust)?, now, io),
        CatalogueCommand::Check {
            folder,
            keys,
            reserve,
        } => check(&folder, keys, reserve, now, io),
        CatalogueCommand::Appoint {
            folder,
            reserve,
            keys,
            also,
            trust,
        } => {
            let reserve = signing_key_from_hex(&read_text(&reserve)?)?;
            appoint(
                &folder,
                &reserve,
                &Keys::read(&keys, trust)?,
                &also,
                now,
                io,
            )
        }
    }
}

/// The secret keys a list is signed with, and whose signature the list before may have.
struct Keys {
    secret: Vec<SigningKey>,
    public: Vec<String>,
    trusted: Vec<String>,
}

impl Keys {
    fn read(files: &[PathBuf], trust: Vec<String>) -> Result<Self> {
        let secret = files
            .iter()
            .map(|file| signing_key_from_hex(&read_text(file)?))
            .collect::<Result<Vec<_>>>()?;
        let public: Vec<String> = secret.iter().map(public_key).collect();
        let trust = trust.iter().map(|key| key.trim().to_ascii_lowercase());
        Ok(Self {
            trusted: public.iter().cloned().chain(trust).collect(),
            secret,
            public,
        })
    }
}

fn public_key(key: &SigningKey) -> String {
    hex::encode(key.verifying_key().to_bytes())
}

fn now() -> Result<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .map_err(|_| Error::config("this machine's clock is before 1970"))
}

fn wrong(place: impl std::fmt::Display, why: impl std::fmt::Display) -> Error {
    Error::invalid("catalogue", format!("{place}: {why}"))
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|error| wrong(path.display(), error))
}

fn read_text(path: &Path) -> Result<String> {
    String::from_utf8(read(path)?).map_err(|error| wrong(path.display(), error))
}

/// The YAML at `path`; what an empty file says if there is none.
fn read_yaml<T: Default + serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    if !path.exists() {
        return Ok(T::default());
    }
    serde_yaml_ng::from_str(&read_text(path)?).map_err(|error| wrong(path.display(), error))
}

/// `catalogue.yml`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct About {
    name: String,
    /// Publisher keys no longer to be installed from.
    withdrawn_publishers: Vec<WithdrawnKey>,
    /// Who else publishes plugins in it, and which.
    publishers: Vec<Publisher>,
}

/// One version in `versions.yml`: what no package can say of itself.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Notes {
    news: Vec<String>,
    security: bool,
    /// The Corlith versions it works with.
    corlith: Option<String>,
    withdrawn: Option<String>,
}

/// The top of a plugin's page, as corlith.org has it; what else stands there is for that site.
#[derive(Debug, Deserialize)]
struct Page {
    title: String,
    summary: String,
    author: String,
    license: String,
    category: String,
    #[serde(default)]
    keywords: String,
    alias: Option<String>,
    emblem: Option<String>,
    screenshot: Option<String>,
    screenshot_alt: Option<String>,
    /// More pictures, each with its text.
    #[serde(default)]
    pictures: Vec<PagePicture>,
}

#[derive(Debug, Deserialize)]
struct PagePicture {
    file: String,
    alt: String,
}

fn list(text: &str) -> Vec<String> {
    let parts = text.split(',').map(str::trim);
    parts
        .filter(|part| !part.is_empty())
        .map(String::from)
        .collect()
}

/// The page's text without marks: links as their words, no emphasis, no code marks.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        let (before, from) = rest.split_at(start);
        out.push_str(before);
        let link = from
            .find("](")
            .and_then(|middle| Some((middle, middle + from.get(middle..)?.find(')')?)));
        if let Some((middle, end)) = link {
            out.push_str(from.get(1..middle).unwrap_or_default());
            rest = from.get(end + 1..).unwrap_or_default();
        } else {
            out.push('[');
            rest = from.get(1..).unwrap_or_default();
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "").trim().to_owned()
}

/// The paragraphs and points of `text`, each on one line. Blocks of code are left out.
fn pieces(text: &str) -> Vec<String> {
    let mut pieces: Vec<String> = Vec::new();
    let mut code = false;
    let mut open = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            (code, open) = (!code, false);
            continue;
        }
        let line = line.trim();
        if code || line.is_empty() {
            open = false;
            continue;
        }
        let numbered = line.split_once(". ").filter(|(number, _)| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        });
        let point = line.strip_prefix("- ").or(numbered.map(|(_, text)| text));
        match (point, pieces.last_mut()) {
            (None, Some(last)) if open => {
                last.push(' ');
                last.push_str(line);
            }
            _ => pieces.push(point.unwrap_or(line).to_owned()),
        }
        open = true;
    }
    let plain = pieces.iter().map(|piece| plain(piece));
    plain.filter(|piece| !piece.is_empty()).collect()
}

/// The paragraphs above the first `## ` heading of `text`, and the points under each.
fn groups(text: &str) -> (Vec<String>, Vec<Group>) {
    let mut parts = format!("\n{text}")
        .split("\n## ")
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .into_iter();
    let about = pieces(&parts.next().unwrap_or_default());
    let groups = parts.map(|part| {
        let (title, points) = part.split_once('\n').unwrap_or((&part, ""));
        Group {
            title: plain(title),
            points: pieces(points),
        }
    });
    (about, groups.collect())
}

/// What the body of a page says, by its headings, and the headings nothing was made of.
fn texts(body: &str) -> (Texts, Vec<String>) {
    let mut texts = Texts::default();
    let mut unknown = Vec::new();
    // A line that begins with `# ` inside a block of code is code.
    let mut sections: Vec<(String, String)> = vec![(String::new(), String::new())];
    let mut code = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            code = !code;
        }
        match line.strip_prefix("# ") {
            Some(heading) if !code => {
                sections.push((heading.trim().to_owned(), String::new()));
            }
            _ => {
                if let Some((_, text)) = sections.last_mut() {
                    text.push_str(line);
                    text.push('\n');
                }
            }
        }
    }
    for (heading, text) in sections {
        let found = pieces(&text);
        match heading.as_str() {
            "" => {
                let (about, groups) = groups(&text);
                texts.about = about;
                texts.does = groups;
            }
            "Can" => texts.can = found,
            "Cannot" => texts.cannot = found,
            "Not yet" => texts.not_yet = found,
            // Fetching, reviewing and enabling is what the page with the button does.
            "Install" => {
                let done = |step: &String| {
                    step.contains("/admin/plugins") || step.starts_with("Review what it asks")
                };
                texts.then = found.into_iter().filter(|step| !done(step)).collect();
            }
            _ => unknown.push(heading),
        }
    }
    (texts, unknown)
}

/// The files to serve, by path, collected before anything is written.
type Files = BTreeMap<String, Vec<u8>>;

struct PluginPage {
    entry: Entry,
    notes: BTreeMap<String, Notes>,
}

fn plugin_page(
    folder: &Path,
    id: &Identifier,
    files: &mut Files,
    io: &mut Io<'_>,
) -> Result<PluginPage> {
    let path = folder.join(format!("{id}.md"));
    let place = path.display().to_string();
    let text = read_text(&path)?;
    let (top, body) = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .ok_or_else(|| {
            wrong(
                &place,
                "it does not begin with its facts between two lines of ---",
            )
        })?;
    let page: Page = serde_yaml_ng::from_str(top).map_err(|error| wrong(&place, error))?;
    let (texts, unknown) = texts(body);
    for heading in unknown {
        io.line(format!(
            "{id}: the section \"{heading}\" is not shown in a site's admin"
        ))?;
    }
    let emblem = match &page.emblem {
        Some(file) => {
            Some(Emblem::new(&read(&folder.join(file))?).map_err(|error| wrong(&place, error))?)
        }
        None => None,
    };
    let first = page.screenshot.map(|file| PagePicture {
        file,
        alt: page.screenshot_alt.unwrap_or_default(),
    });
    let mut pictures = Vec::new();
    for picture in first.into_iter().chain(page.pictures) {
        let bytes = read(&folder.join(&picture.file))?;
        let extension = match picture_type(&bytes) {
            Some("image/png") => "png",
            Some("image/jpeg") => "jpg",
            Some("image/webp") => "webp",
            _ => return Err(wrong(&picture.file, "not a PNG, JPEG or WebP")),
        };
        if bytes.len() as u64 > MAX_PICTURE_BYTES {
            let most = MAX_PICTURE_BYTES / 1024;
            return Err(wrong(&picture.file, format!("larger than {most} KiB")));
        }
        let digest = sha256(&bytes);
        // Named by its contents: a changed picture is another file, whatever is cached.
        let path = format!(
            "{PICTURES}/{id}-{}.{extension}",
            digest.get(..12).unwrap_or_default()
        );
        pictures.push(Picture {
            path: path.clone(),
            size: bytes.len() as u64,
            sha256: digest,
            alt: picture.alt,
        });
        files.insert(path, bytes);
    }
    Ok(PluginPage {
        entry: Entry {
            id: id.clone(),
            name: page.title,
            summary: page.summary,
            author: page.author,
            license: page.license,
            categories: list(&page.category),
            keywords: list(&page.keywords),
            page: page.alias,
            emblem,
            pictures,
            texts,
            versions: Vec::new(),
        },
        notes: read_yaml(&folder.join(VERSIONS))?,
    })
}

/// One package as a version of its plugin.
fn release(
    file: &Path,
    before: Option<&Catalogue>,
    notes: impl Fn(&Identifier, &str) -> Result<Notes>,
    files: &mut Files,
) -> Result<(Identifier, Release)> {
    let place = file.display();
    let bytes = read(file)?;
    if bytes.len() as u64 > MAX_PACKAGE_BYTES {
        return Err(wrong(&place, "larger than a site takes"));
    }
    let package = Package::from_archive(&bytes).map_err(|error| wrong(&place, error))?;
    let manifest = &package.manifest;
    if manifest.is_theme() {
        return Err(wrong(&place, "a theme; the catalogue lists plugins"));
    }
    let Verification::UntrustedKey { key: publisher } = package.verify(&[]) else {
        return Err(wrong(&place, "not signed, or its signature is not valid"));
    };
    let released_at = package.published_at().ok_or_else(|| {
        wrong(
            file.display(),
            "its signature carries no date (plugin pack --key)",
        )
    })?;
    let (id, version) = (manifest.id.clone(), manifest.version.clone());
    let notes = notes(&id, &version.to_string())?;
    let listed = before
        .and_then(|before| before.find(&id))
        .and_then(|entry| entry.release(&version));
    let digest = sha256(&bytes);
    // What was once offered under a number stays that: sites may have it.
    if listed.is_some_and(|listed| listed.sha256 != digest) {
        return Err(wrong(
            &place,
            format!(
                "{id} {version} was already published with other contents; give it a new version"
            ),
        ));
    }
    let corlith = match (&notes.corlith, listed) {
        (Some(range), _) => range.parse().map_err(|error| wrong(&id, error))?,
        (None, Some(listed)) => listed.corlith.clone(),
        // Made for the version that lists it, as far as anybody knows.
        (None, None) => format!(">={}", env!("CARGO_PKG_VERSION"))
            .parse()
            .map_err(Error::internal)?,
    };
    let path = format!("{FILES}/{id}-{version}.tar.gz");
    let release = Release {
        path: path.clone(),
        size: bytes.len() as u64,
        sha256: digest,
        publisher,
        interface: manifest.api_version.clone(),
        corlith,
        needs: manifest.dependencies.clone(),
        uses: manifest.optional_dependencies.clone(),
        released_at,
        news: notes.news,
        capabilities: manifest
            .capabilities
            .iter()
            .map(ToString::to_string)
            .collect(),
        security: notes.security,
        withdrawn: notes.withdrawn,
        version,
    };
    files.insert(path, bytes);
    Ok((id, release))
}

fn packages_in(folder: &Path) -> Result<Vec<PathBuf>> {
    let failed = |error| wrong(folder.display(), error);
    let mut found = Vec::new();
    for file in fs::read_dir(folder).map_err(failed)? {
        let path = file.map_err(failed)?.path();
        if path.to_string_lossy().ends_with(".tar.gz") {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

/// The list already in `folder`, if there is one, signed by a key that is trusted here. What lies
/// in a folder may have been changed by whoever runs the server it was fetched from: nothing of
/// an unsigned list is carried into a new one.
fn existing(folder: &Path, keys: &Keys) -> Result<Option<(SignedCatalogue, Catalogue)>> {
    let path = folder.join(INDEX);
    if !path.exists() {
        return Ok(None);
    }
    let file = SignedCatalogue::read(&read(&path)?)?;
    if !file.signed_by().iter().any(|by| keys.trusted.contains(by)) {
        return Err(wrong(
            path.display(),
            "this list is not signed by any key given here, so nothing is made from it. Use your \
             own copy of the folder. If the key was changed since, name the one before with --trust",
        ));
    }
    let catalogue = Catalogue::parse(&file.catalogue)?;
    Ok(Some((file, catalogue)))
}

fn must_exist(folder: &Path, keys: &Keys) -> Result<(SignedCatalogue, Catalogue)> {
    existing(folder, keys)?.ok_or_else(|| wrong(folder.display(), format!("there is no {INDEX}")))
}

fn day(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map_or_else(
            || "an unknown day".to_owned(),
            |at| at.format("%Y-%m-%d").to_string(),
        )
}

/// What is about to be signed, as whoever signs it should know it.
fn say_what(catalogue: &Catalogue, io: &mut Io<'_>) -> Result<()> {
    let versions: usize = catalogue
        .plugins
        .iter()
        .map(|entry| entry.versions.len())
        .sum();
    io.line(format!(
        "{}: {} plugins, {versions} versions, last issued on {}",
        catalogue.name,
        catalogue.plugins.len(),
        day(catalogue.issued_at)
    ))
}

/// What is different from the list before, one line each.
fn say_changes(before: &Catalogue, after: &Catalogue, io: &mut Io<'_>) -> Result<()> {
    let mut changes = Vec::new();
    for entry in &after.plugins {
        let Some(old) = before.find(&entry.id) else {
            changes.push(format!("new: {}", entry.id));
            continue;
        };
        for release in &entry.versions {
            match old.release(&release.version) {
                None => changes.push(format!("new: {} {}", entry.id, release.version)),
                Some(known) if known != release => {
                    let what = match (&known.withdrawn, &release.withdrawn) {
                        (None, Some(why)) => format!("withdrawn ({why})"),
                        (Some(_), None) => "no longer withdrawn; sites that know it as withdrawn \
                                            keep to that"
                            .to_owned(),
                        _ => "described anew".to_owned(),
                    };
                    changes.push(format!("{} {}: {what}", entry.id, release.version));
                }
                Some(_) => {}
            }
        }
        let texts = |entry: &Entry| Entry {
            versions: Vec::new(),
            ..entry.clone()
        };
        if texts(entry) != texts(old) {
            changes.push(format!("{}: its page changed", entry.id));
        }
    }
    for old in &before.plugins {
        let entry = after.find(&old.id);
        for version in &old.versions {
            if entry
                .and_then(|entry| entry.release(&version.version))
                .is_none()
            {
                changes.push(format!(
                    "GONE: {} {}. To take a version back, keep it and say why in {VERSIONS} \
                     (withdrawn)",
                    old.id, version.version
                ));
            }
        }
    }
    if after.withdrawn_publishers != before.withdrawn_publishers {
        changes.push("the withdrawn publisher keys changed".to_owned());
    }
    if after.publishers != before.publishers {
        changes.push("the other publishers or their plugins changed".to_owned());
    }
    io.line(format!("Since {}:", day(before.issued_at)))?;
    if changes.is_empty() {
        return io.line("  nothing changed");
    }
    changes
        .iter()
        .try_for_each(|change| io.line(format!("  {change}")))
}

fn build(
    pages: &Path,
    packages: &Path,
    out: &Path,
    keys: &Keys,
    now: u64,
    io: &mut Io<'_>,
) -> Result<()> {
    let before = existing(out, keys)?;
    let about: About = read_yaml(&pages.join(ABOUT))?;
    let mut files = Files::new();
    let mut plugins: BTreeMap<Identifier, PluginPage> = BTreeMap::new();
    for package in packages_in(packages)? {
        let id = Package::from_archive(&read(&package)?)
            .map_err(|error| wrong(package.display(), error))?
            .manifest
            .id;
        if let btree_map::Entry::Vacant(first) = plugins.entry(id) {
            let id = first.key();
            let folder = pages.join(id.as_str()).join("page");
            let page = plugin_page(&folder, id, &mut files, io)?;
            first.insert(page);
        }
        let (id, release) = release(
            &package,
            before.as_ref().map(|(_, catalogue)| catalogue),
            |id, version| {
                let noted = plugins.get(id).and_then(|page| page.notes.get(version));
                Ok(noted.cloned().unwrap_or_default())
            },
            &mut files,
        )?;
        if let Some(page) = plugins.get_mut(&id) {
            if page.entry.release(&release.version).is_some() {
                return Err(wrong(package.display(), "this version is there twice"));
            }
            page.entry.versions.push(release);
        }
    }
    let mut entries = Vec::new();
    for (id, page) in plugins {
        let mut entry = page.entry;
        entry.versions.sort_by(|a, b| b.version.cmp(&a.version));
        for version in page.notes.keys() {
            if !entry
                .versions
                .iter()
                .any(|v| &v.version.to_string() == version)
            {
                return Err(wrong(
                    &id,
                    format!("{VERSIONS} names {version}, which has no package"),
                ));
            }
        }
        entries.push(entry);
    }
    let name = match (about.name.trim(), &before) {
        ("", Some((_, before))) => before.name.clone(),
        ("", None) => return Err(wrong(pages.join(ABOUT).display(), "it must give a name")),
        (name, _) => name.to_owned(),
    };
    let mut catalogue = Catalogue {
        format: FORMAT,
        name,
        charter: before.as_ref().map_or(0, |(_, before)| before.charter),
        sequence: 0,
        issued_at: 0,
        withdrawn_publishers: about.withdrawn_publishers,
        publishers: about.publishers,
        plugins: entries,
    };
    catalogue.issue(
        now,
        before.as_ref().map_or(0, |(_, before)| before.sequence),
    );
    if let Some((_, before)) = &before {
        say_changes(before, &catalogue, io)?;
    }
    let charter = before.and_then(|(file, _)| file.charter);
    let bytes = SignedCatalogue::sign(&catalogue, &keys.secret, charter)?.to_bytes()?;
    // The list last: whoever fetches it meanwhile finds what it names.
    for (path, bytes) in &files {
        write(&out.join(path), bytes)?;
    }
    write(&out.join(INDEX), &bytes)?;
    let publishers: BTreeSet<&str> = catalogue
        .plugins
        .iter()
        .flat_map(|entry| &entry.versions)
        .map(|release| release.publisher.as_str())
        .collect();
    io.line(format!(
        "{} plugins, {} files, {} bytes to read for a site, in {}",
        catalogue.plugins.len(),
        files.len(),
        bytes.len(),
        out.display()
    ))?;
    for publisher in publishers {
        io.line(format!("Packages signed by {publisher}"))?;
    }
    say_valid(&catalogue, now, io)
}

/// Whole or not at all, for whoever reads it at this moment.
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let failed = |error| wrong(path.display(), error);
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(failed)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".part");
    let part = path.with_file_name(name);
    fs::write(&part, bytes).map_err(failed)?;
    fs::rename(&part, path).map_err(failed)
}

fn renew(folder: &Path, keys: &Keys, now: u64, io: &mut Io<'_>) -> Result<()> {
    let (file, mut catalogue) = must_exist(folder, keys)?;
    say_what(&catalogue, io)?;
    let before = catalogue.sequence;
    catalogue.issue(now, before);
    let renewed = SignedCatalogue::sign(&catalogue, &keys.secret, file.charter)?;
    write(&folder.join(INDEX), &renewed.to_bytes()?)?;
    io.line("Renewed: the same list with today's date")?;
    say_valid(&catalogue, now, io)
}

/// The reserve names the working keys, and the list is issued anew under that: both at once, since
/// a site takes neither alone.
fn appoint(
    folder: &Path,
    reserve: &SigningKey,
    keys: &Keys,
    also: &[String],
    now: u64,
    io: &mut Io<'_>,
) -> Result<()> {
    let (file, mut catalogue) = must_exist(folder, keys)?;
    say_what(&catalogue, io)?;
    let working: Vec<String> = keys
        .public
        .iter()
        .cloned()
        .chain(also.iter().map(|key| key.trim().to_ascii_lowercase()))
        .collect();
    if working.contains(&public_key(reserve)) {
        return Err(wrong(
            "--key",
            "the reserve does not sign lists: make a new key for that and keep the reserve apart",
        ));
    }
    let before = file.charter.map_or(0, |charter| charter.number);
    let charter = Charter::sign(reserve, &working, now, before.max(catalogue.charter));
    catalogue.charter = charter.number;
    // A new count begins with the new charter.
    catalogue.issue(now, 0);
    let number = charter.number;
    let issued = SignedCatalogue::sign(&catalogue, &keys.secret, Some(charter))?;
    let bytes = issued.to_bytes()?;
    // As a site would read it: a key that is none is found here and not by the sites.
    let anchors = Anchors {
        working: working.clone(),
        charter: 0,
        reserve: vec![public_key(reserve)],
    };
    Trust::new(anchors, Kept::default())
        .accept(&SignedCatalogue::read(&bytes)?)
        .map_err(|refusal| wrong("the new list", refusal))?;
    write(&folder.join(INDEX), &bytes)?;
    io.line(format!(
        "The reserve's statement {number}: from now on lists are signed by"
    ))?;
    for key in &working {
        io.line(format!("  {key}"))?;
    }
    io.line("and by no other key. Put the reserve away again")?;
    say_valid(&catalogue, now, io)
}

fn say_valid(catalogue: &Catalogue, now: u64, io: &mut Io<'_>) -> Result<()> {
    let age = catalogue.age_days(now);
    if age > OLD_AFTER_DAYS {
        return io.line(format!(
            "It is {age} days old: sites warn that it may be held back. Renew it: corlith plugin \
             catalogue renew"
        ));
    }
    let left = OLD_AFTER_DAYS - age;
    io.line(format!("{left} days left before sites call it old"))
}

/// Read the folder as a site would that starts from `keys` and has seen nothing yet.
fn check(
    folder: &Path,
    keys: Vec<String>,
    reserve: Vec<String>,
    now: u64,
    io: &mut Io<'_>,
) -> Result<()> {
    let file = SignedCatalogue::read(&read(&folder.join(INDEX))?)?;
    let anchors = if keys.is_empty() {
        let official = corlith_core::official::OfficialKeys::default();
        Anchors {
            working: official.working,
            charter: official.charter,
            reserve: official.reserve,
        }
    } else {
        Anchors {
            working: keys,
            charter: 0,
            reserve,
        }
    };
    let accepted = Trust::new(anchors, Kept::default())
        .accept(&file)
        .map_err(|refusal| wrong(INDEX, refusal))?;
    let catalogue = accepted.catalogue;
    io.line(format!(
        "{}, number {}, signed by {}",
        catalogue.name, catalogue.sequence, accepted.signed_by
    ))?;
    let mut versions = 0;
    for entry in &catalogue.plugins {
        for release in &entry.versions {
            let bytes = read(&folder.join(&release.path))?;
            let checked = release.check_file(&bytes).and_then(|()| {
                let package = Package::from_archive(&bytes)?;
                release.check_package(&entry.id, &package)?;
                match package.verify(std::slice::from_ref(&release.publisher)) {
                    Verification::Trusted { .. } => Ok(()),
                    _ => Err(Error::invalid("catalogue", "its signature is not valid")),
                }
            });
            checked.map_err(|error| wrong(&release.path, error))?;
            versions += 1;
        }
        for picture in &entry.pictures {
            if sha256(&read(&folder.join(&picture.path))?) != picture.sha256 {
                return Err(wrong(&picture.path, "not the picture that is listed"));
            }
        }
    }
    let plugins = catalogue.plugins.len();
    io.line(format!(
        "{plugins} plugins, {versions} versions: every file is there and as listed"
    ))?;
    say_valid(&catalogue, now, io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_becomes_plain_paragraphs_and_points() {
        let body = "First line\nof one **bold** paragraph.\n\nSee [the guide](https://example.org/a).\n\n## Build\n\n- Text\n- Several steps\n\n## Send\n\n- Mail\n\n# Can\n\n- Keep forms\n- Send `mail`\n  to people\n\n# Cannot\n\n- See [passwords\n\n# Not yet\n\n- Drag\n\n# Install\n\n1. Upload the file at `/admin/plugins`.\n2. Review what it asks for, then enable it.\n3. Place the piece\n   after the content.\n\n# Picture sizes\n\n```toml\n# not a heading\n```\n";
        let (texts, unknown) = texts(body);
        assert_eq!(
            texts.about,
            ["First line of one bold paragraph.", "See the guide."]
        );
        let groups: Vec<_> = texts
            .does
            .iter()
            .map(|group| (group.title.as_str(), group.points.len()))
            .collect();
        assert_eq!(groups, [("Build", 2), ("Send", 1)]);
        assert_eq!(texts.can, ["Keep forms", "Send mail to people"]);
        assert_eq!(texts.cannot, ["See [passwords"]);
        assert_eq!(texts.not_yet, ["Drag"]);
        assert_eq!(texts.then, ["Place the piece after the content."]);
        assert_eq!(unknown, ["Picture sizes"]);
    }

    #[test]
    fn lists_are_split_at_commas() {
        assert_eq!(list("Forms, Content ,"), ["Forms", "Content"]);
        assert!(list("").is_empty());
    }
}
