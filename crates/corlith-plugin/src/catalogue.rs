//! The catalogue of plugins a site can browse: one signed file any web server can serve
//! (`docs/design/browse-plugins.md`).
//!
//! The file ([`SignedCatalogue`]) holds the catalogue as text beside its signatures, so the
//! exact bytes that were signed are the bytes that are read. Here is what the text says
//! ([`Catalogue`]), what of it is accepted ([`Catalogue::parse`]) and how it is signed; whose
//! signature counts is in [`trust`]. A catalogue only says where a package is and what it is: a
//! package found through it passes every check of an uploaded one.
//!
//! All texts are plain text. Files are named by paths below the folder of the catalogue's own
//! file ([`check_path`]): neither another server nor another place on the same one can be named,
//! since the rest of that server may hold what its visitors uploaded.

pub mod trust;

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use corlith_core::{Error, Identifier, Result};
use corlith_i18n::catalogue::forbidden_char;
use ed25519_dalek::{Signer, SigningKey};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::interface::InterfaceVersion;
use crate::package::Package;
use trust::Charter;

/// The layout of the file and of the catalogue in it.
pub const FORMAT: u32 = 1;
/// The largest file a site reads.
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
/// The largest package a catalogue may offer (as [`crate::ArchiveLimits`] allows).
pub const MAX_PACKAGE_BYTES: u64 = 32 * 1024 * 1024;
/// The largest picture, and the largest emblem (which is inside the catalogue).
pub const MAX_PICTURE_BYTES: u64 = 300 * 1024;
pub const MAX_EMBLEM_BYTES: usize = 8 * 1024;
pub const MAX_PLUGINS: usize = 2_000;
pub const MAX_VERSIONS: usize = 50;
pub const MAX_PICTURES: usize = 4;
/// A catalogue older than this may be one that somebody holds back: sites say so.
pub const OLD_AFTER_DAYS: u64 = 60;
const MAX_SIGNATURES: usize = 8;
const MAX_CATEGORIES: usize = 3;
const MAX_LIST: usize = 40;
const MAX_GROUPS: usize = 20;
const MAX_LINE: usize = 300;
const MAX_PARAGRAPH: usize = 2_000;
const MAX_CAPABILITIES: usize = 64;
const MAX_WITHDRAWN_KEYS: usize = 100;
const MAX_PUBLISHERS: usize = 2_000;
const MAX_PUBLISHER_KEYS: usize = 4;
const MAX_PATH: usize = 200;
/// Prefix of the signed message; changes whenever the layout does.
const DOMAIN: &[u8] = b"corlith-plugin-catalogue-v1\0";

/// The file: the catalogue as text, and who signed exactly that text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedCatalogue {
    pub format: u32,
    /// The [`Catalogue`] as JSON text.
    pub catalogue: String,
    pub signatures: Vec<CatalogueSignature>,
    /// Which working keys count, signed by the reserve ([`trust`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charter: Option<Charter>,
}

/// One signature over [`SignedCatalogue::catalogue`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogueSignature {
    /// Hex ed25519 public key.
    pub key: String,
    /// Hex signature.
    pub signature: String,
}

/// What is on offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalogue {
    pub format: u32,
    /// Whose it is, for example `corlith.org`.
    pub name: String,
    /// The number of the charter its signer works under ([`trust`]); 0 before there was one.
    #[serde(default)]
    pub charter: u64,
    /// Higher in every catalogue than in the one before.
    pub sequence: u64,
    /// When it was made or renewed (Unix seconds).
    pub issued_at: u64,
    /// Publisher keys whose packages are no longer to be installed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub withdrawn_publishers: Vec<WithdrawnKey>,
    /// Who publishes plugins here beside the catalogue's own publisher. It presents them; it does
    /// not make a site trust their keys.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub publishers: Vec<Publisher>,
    /// Plugins and nothing else, whatever a later catalogue may list: that has a field of its own,
    /// which this version passes over like every field it does not know.
    pub plugins: Vec<Entry>,
}

/// A publisher the catalogue presents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Publisher {
    pub name: String,
    /// Hex keys that sign its packages; more than one while it changes them.
    pub keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Whoever runs the catalogue has checked who they are.
    #[serde(default)]
    pub checked: bool,
    /// The plugins it may publish. An id belongs to one publisher.
    pub plugins: Vec<Identifier>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawnKey {
    pub key: String,
    pub reason: String,
}

/// One plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: Identifier,
    pub name: String,
    /// What it is for, in one line.
    pub summary: String,
    pub author: String,
    pub license: String,
    /// The main one first.
    pub categories: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// Its page at the catalogue's site: a path from the root (`/extend/plugins/forms`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emblem: Option<Emblem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Picture>,
    #[serde(default)]
    pub texts: Texts,
    /// Newest first.
    pub versions: Vec<Release>,
}

/// A small picture inside the catalogue, so that a list of plugins asks for nothing more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Emblem {
    /// Base64.
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    /// Below the catalogue's own address.
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// What it shows, for whoever does not see it.
    pub alt: String,
}

/// What the plugin's page says, as paragraphs and points of plain text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Texts {
    pub about: Vec<String>,
    /// What it does, sorted under headings.
    pub does: Vec<Group>,
    pub can: Vec<String>,
    pub cannot: Vec<String>,
    pub not_yet: Vec<String>,
    /// What to do once it is enabled.
    pub then: Vec<String>,
}

/// Points under one heading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub title: String,
    pub points: Vec<String>,
}

/// One version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: Version,
    /// The package, below the catalogue's own address.
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// Hex key that signed the package.
    pub publisher: String,
    /// The plugin interface it was built for (`0.3`).
    pub interface: String,
    /// The Corlith versions it works with.
    pub corlith: VersionReq,
    /// Plugins it needs, and those it works better with.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub needs: BTreeMap<Identifier, VersionReq>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub uses: BTreeMap<Identifier, VersionReq>,
    /// When it was released (Unix seconds).
    pub released_at: u64,
    /// What is new, one point each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub news: Vec<String>,
    /// As the manifest writes them. Kept as text: a newer catalogue may name some this
    /// version of Corlith does not know, of plugins that do not work with it either.
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub security: bool,
    /// Why it is no longer to be used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn: Option<String>,
}

/// Why a version does not work here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Misfit {
    /// Built for a plugin interface this Corlith does not have.
    Interface { needs: String },
    /// Made for other versions of Corlith.
    Corlith { needs: String },
}

impl Release {
    /// Why it does not work with this Corlith (`corlith`: its version), if it does not.
    pub fn misfit(&self, corlith: &Version) -> Option<Misfit> {
        if InterfaceVersion::parse(&self.interface).is_err() {
            return Some(Misfit::Interface {
                needs: self.interface.clone(),
            });
        }
        (!self.corlith.matches(corlith)).then(|| Misfit::Corlith {
            needs: self.corlith.to_string(),
        })
    }

    /// Check that `bytes` are the file the catalogue means: nothing opens them before.
    pub fn check_file(&self, bytes: &[u8]) -> Result<()> {
        if u64::try_from(bytes.len()).ok() != Some(self.size) || sha256(bytes) != self.sha256 {
            return Err(refused(
                "the file is not the one the catalogue lists (size or SHA-256 differs)",
            ));
        }
        Ok(())
    }

    /// Check that `package`, from a file that passed [`Self::check_file`], is what the catalogue
    /// says of it: plugin `id`, this version and publisher, asking for exactly this. Whether the
    /// package may be installed is decided afterwards, as for any other.
    pub fn check_package(&self, id: &Identifier, package: &Package) -> Result<()> {
        let manifest = &package.manifest;
        let differs = |what: &str| {
            Err(refused(format!(
                "the package is not what the catalogue says: its {what} differs"
            )))
        };
        if &manifest.id != id {
            return differs("id");
        }
        if manifest.version != self.version {
            return differs("version");
        }
        // The key it names; the signature itself is checked when it is installed.
        if package
            .signature()
            .map(|s| s.public_key.to_ascii_lowercase())
            != Some(self.publisher.clone())
        {
            return differs("publisher");
        }
        let asked: BTreeSet<String> = manifest
            .capabilities
            .iter()
            .map(ToString::to_string)
            .collect();
        if asked != self.capabilities.iter().cloned().collect() {
            return differs("list of what it asks for");
        }
        Ok(())
    }
}

impl Entry {
    /// The one version that is offered: the newest that works with `corlith` and was not
    /// withdrawn, by a publisher that was not either.
    pub fn offered(&self, corlith: &Version, withdrawn: &[WithdrawnKey]) -> Option<&Release> {
        self.versions.iter().find(|release| {
            release.withdrawn.is_none()
                && release.misfit(corlith).is_none()
                && !withdrawn.iter().any(|key| key.key == release.publisher)
        })
    }

    pub fn release(&self, version: &Version) -> Option<&Release> {
        self.versions.iter().find(|found| &found.version == version)
    }

    /// Whether going from `installed` to `offered` closes a known hole.
    pub fn closes_a_hole(&self, installed: &Version, offered: &Version) -> bool {
        self.versions.iter().any(|release| {
            release.security && &release.version > installed && &release.version <= offered
        })
    }
}

impl Emblem {
    /// Its bytes and what kind of picture they are.
    pub fn picture(&self) -> Option<(Vec<u8>, &'static str)> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&self.data)
            .ok()?;
        let mime = picture_type(&bytes)?;
        (bytes.len() <= MAX_EMBLEM_BYTES).then_some((bytes, mime))
    }

    pub fn new(bytes: &[u8]) -> Result<Self> {
        let emblem = Self {
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
        };
        if emblem.picture().is_none() {
            return Err(refused(
                "an emblem must be PNG, JPEG or WebP and at most 8 KiB",
            ));
        }
        Ok(emblem)
    }
}

/// The type of a picture a catalogue may show, by its contents. SVG is none: it can hold
/// scripts.
pub fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

fn refused(why: impl std::fmt::Display) -> Error {
    Error::invalid("catalogue", format!("{why}"))
}

/// Where in the catalogue a problem is, for whoever makes one.
struct At<'a>(&'a str);

impl At<'_> {
    fn no<T>(&self, why: impl std::fmt::Display) -> Result<T> {
        Err(refused(format!("{}: {why}", self.0)))
    }

    /// One line of plain text.
    fn line(&self, what: &str, text: &str, most: usize) -> Result<()> {
        if text.trim().is_empty() {
            return self.no(format!("{what} is empty"));
        }
        if text.len() > most {
            return self.no(format!("{what} is longer than {most} bytes"));
        }
        if text.chars().any(|c| c == '\n' || forbidden_char(c)) {
            return self.no(format!("{what} holds a character that is not shown"));
        }
        Ok(())
    }

    fn lines(&self, what: &str, texts: &[String], most: usize) -> Result<()> {
        if texts.len() > MAX_LIST {
            return self.no(format!("{what}: more than {MAX_LIST}"));
        }
        texts
            .iter()
            .try_for_each(|text| self.line(what, text, most))
    }

    fn hex(&self, what: &str, text: &str) -> Result<()> {
        if is_hex_32(text) {
            Ok(())
        } else {
            self.no(format!("{what} is not 64 hex digits in lower case"))
        }
    }

    fn file(&self, what: &str, path: &str, size: u64, most: u64, sha256: &str) -> Result<()> {
        if let Err(why) = check_path(path) {
            return self.no(format!("{what}: {why}"));
        }
        if size == 0 || size > most {
            return self.no(format!("{what} must be from 1 to {most} bytes"));
        }
        self.hex(what, sha256)
    }
}

/// Whether somebody could take the publisher `name` for Corlith, for whoever runs the catalogue
/// `own`, or for somebody official, letters that look alike included.
fn sounds_official(name: &str, own: &str) -> bool {
    // A capital I, a small l and a one look alike too.
    let plain = |text: &str| corlith_i18n::letters(text).replace(['l', '1'], "i");
    let name = plain(name);
    let own = plain(own);
    ["corlith", "official", "officiel"]
        .iter()
        .any(|word| name.contains(&plain(word)))
        || (!own.is_empty() && name.contains(&own))
}

/// 32 bytes in lower-case hex: a key or a digest.
fn is_hex_32(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A path below the folder the catalogue's file is in: names of ASCII letters, digits, `.`, `_`, `-` and
/// `+`, none beginning with a dot. No scheme, host, root, query, encoded character or way up can be
/// written with it, so no two readers can take it to different places.
pub fn check_path(path: &str) -> std::result::Result<(), &'static str> {
    let name = |name: &str| {
        !name.is_empty()
            && !name.starts_with('.')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
    };
    if path.len() <= MAX_PATH && path.split('/').all(name) {
        Ok(())
    } else {
        Err("not a path below the catalogue")
    }
}

impl Catalogue {
    /// Read the text of a catalogue, whole or not at all.
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() > MAX_FILE_BYTES {
            return Err(refused("it is too large"));
        }
        let catalogue: Self = serde_json::from_str(text)
            .map_err(|error| refused(format!("not readable: {error}")))?;
        catalogue.check()?;
        Ok(catalogue)
    }

    /// Refuse what a site would not take.
    pub fn check(&self) -> Result<()> {
        check_format(self.format)?;
        let at = At("the catalogue");
        at.line("name", &self.name, 80)?;
        if self.plugins.len() > MAX_PLUGINS {
            return at.no(format!("more than {MAX_PLUGINS} plugins"));
        }
        if self.withdrawn_publishers.len() > MAX_WITHDRAWN_KEYS {
            return at.no(format!("more than {MAX_WITHDRAWN_KEYS} withdrawn keys"));
        }
        for key in &self.withdrawn_publishers {
            at.hex("a withdrawn key", &key.key)?;
            at.line("the reason of a withdrawn key", &key.reason, MAX_LINE)?;
        }
        self.check_publishers()?;
        let mut seen = BTreeSet::new();
        for entry in &self.plugins {
            entry.check()?;
            if !seen.insert(&entry.id) {
                return At(entry.id.as_str()).no("listed twice");
            }
        }
        Ok(())
    }

    fn check_publishers(&self) -> Result<()> {
        let at = At("the publishers");
        if self.publishers.len() > MAX_PUBLISHERS {
            return at.no(format!("more than {MAX_PUBLISHERS}"));
        }
        let mut owned = BTreeSet::new();
        for publisher in &self.publishers {
            at.line("a name", &publisher.name, 200)?;
            if sounds_official(&publisher.name, &self.name) {
                return at.no(format!(
                    "{}: this name reads as Corlith's, as the catalogue's own or as an official one",
                    publisher.name
                ));
            }
            if let Some(page) = &publisher.page {
                at.line("a page", page, MAX_LINE)?;
            }
            if publisher.keys.is_empty() || publisher.keys.len() > MAX_PUBLISHER_KEYS {
                return at.no(format!(
                    "{}: from 1 to {MAX_PUBLISHER_KEYS} keys",
                    publisher.name
                ));
            }
            publisher
                .keys
                .iter()
                .try_for_each(|key| at.hex("a key", key))?;
            for id in &publisher.plugins {
                if !owned.insert(id) {
                    return at.no(format!("{id} belongs to two of them"));
                }
                let mut releases = self.find(id).into_iter().flat_map(|entry| &entry.versions);
                if releases.any(|release| !publisher.keys.contains(&release.publisher)) {
                    return at.no(format!("{id} is signed by another than {}", publisher.name));
                }
            }
        }
        Ok(())
    }

    /// Who publishes plugin `id`, if the catalogue presents them.
    pub fn publisher(&self, id: &Identifier) -> Option<&Publisher> {
        let mut publishers = self.publishers.iter();
        publishers.find(|publisher| publisher.plugins.contains(id))
    }

    pub fn find(&self, id: &Identifier) -> Option<&Entry> {
        self.plugins.iter().find(|entry| &entry.id == id)
    }

    /// How many whole days ago it was made, at `now` (Unix seconds).
    pub fn age_days(&self, now: u64) -> u64 {
        now.saturating_sub(self.issued_at) / 86_400
    }

    /// Make this one the successor of `previous`, issued `now`: a later date and a higher
    /// number, which cannot be lost since it is a time.
    pub fn issue(&mut self, now: u64, previous: u64) {
        self.issued_at = now;
        self.sequence = now.max(previous.saturating_add(1));
    }
}

fn check_format(format: u32) -> Result<()> {
    if format == FORMAT {
        return Ok(());
    }
    Err(refused(format!(
        "format {format} is not one this version of Corlith reads"
    )))
}

impl Entry {
    fn check(&self) -> Result<()> {
        let at = At(self.id.as_str());
        at.line("name", &self.name, 200)?;
        at.line("summary", &self.summary, MAX_LINE)?;
        at.line("author", &self.author, 200)?;
        at.line("licence", &self.license, 200)?;
        if self.categories.is_empty() || self.categories.len() > MAX_CATEGORIES {
            return at.no(format!("from 1 to {MAX_CATEGORIES} categories"));
        }
        at.lines("category", &self.categories, 60)?;
        at.lines("keyword", &self.keywords, 60)?;
        if let Some(page) = &self.page {
            let below = page.strip_prefix('/').map(check_path);
            if below != Some(Ok(())) {
                return at.no("page is not a path from the root of the site");
            }
        }
        if let Some(emblem) = &self.emblem
            && emblem.picture().is_none()
        {
            return at.no("the emblem is not a PNG, JPEG or WebP of at most 8 KiB");
        }
        if self.pictures.len() > MAX_PICTURES {
            return at.no(format!("more than {MAX_PICTURES} pictures"));
        }
        for picture in &self.pictures {
            at.file(
                "a picture",
                &picture.path,
                picture.size,
                MAX_PICTURE_BYTES,
                &picture.sha256,
            )?;
            at.line("the text of a picture", &picture.alt, MAX_LINE)?;
        }
        let texts = &self.texts;
        for (what, texts) in [
            ("about", &texts.about),
            ("can", &texts.can),
            ("cannot", &texts.cannot),
            ("not yet", &texts.not_yet),
            ("then", &texts.then),
        ] {
            at.lines(what, texts, MAX_PARAGRAPH)?;
        }
        if texts.does.len() > MAX_GROUPS {
            return at.no(format!("does: more than {MAX_GROUPS} groups"));
        }
        for group in &texts.does {
            at.line("the heading of a group", &group.title, MAX_LINE)?;
            at.lines("does", &group.points, MAX_PARAGRAPH)?;
        }
        if self.versions.is_empty() || self.versions.len() > MAX_VERSIONS {
            return at.no(format!("from 1 to {MAX_VERSIONS} versions"));
        }
        for pair in self.versions.windows(2) {
            if let [newer, older] = pair
                && newer.version <= older.version
            {
                return at.no("versions must be listed once each, newest first");
            }
        }
        self.versions.iter().try_for_each(|release| {
            let place = format!("{} {}", self.id, release.version);
            release.check(&At(&place))
        })
    }
}

impl Release {
    fn check(&self, at: &At<'_>) -> Result<()> {
        at.file(
            "the package",
            &self.path,
            self.size,
            MAX_PACKAGE_BYTES,
            &self.sha256,
        )?;
        at.hex("the publisher's key", &self.publisher)?;
        at.line("interface", &self.interface, 20)?;
        at.lines("what is new", &self.news, MAX_PARAGRAPH)?;
        if self.capabilities.len() > MAX_CAPABILITIES {
            return at.no(format!("more than {MAX_CAPABILITIES} capabilities"));
        }
        for capability in &self.capabilities {
            at.line("a capability", capability, MAX_LINE)?;
        }
        if let Some(reason) = &self.withdrawn {
            at.line("the reason it was withdrawn", reason, MAX_LINE)?;
        }
        Ok(())
    }
}

/// What is signed: the prefix and the text as it stands in the file.
fn message(text: &str) -> Vec<u8> {
    [DOMAIN, text.as_bytes()].concat()
}

impl SignedCatalogue {
    /// Check `catalogue` as a site will, write it down and sign it with each of `keys`.
    pub fn sign(
        catalogue: &Catalogue,
        keys: &[SigningKey],
        charter: Option<Charter>,
    ) -> Result<Self> {
        catalogue.check()?;
        let text = serde_json::to_string(catalogue).map_err(Error::internal)?;
        let message = message(&text);
        let signatures = keys
            .iter()
            .map(|key| CatalogueSignature {
                key: hex::encode(key.verifying_key().to_bytes()),
                signature: hex::encode(key.sign(&message).to_bytes()),
            })
            .collect();
        Ok(Self {
            format: FORMAT,
            catalogue: text,
            signatures,
            charter,
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec_pretty(self).map_err(Error::internal)?;
        if bytes.len() > MAX_FILE_BYTES {
            return Err(refused(format!(
                "the file would be {} bytes; sites read at most {MAX_FILE_BYTES}",
                bytes.len()
            )));
        }
        Ok(bytes)
    }

    /// Read the file. This says nothing about who signed it ([`trust::Trust::accept`]).
    pub fn read(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(refused("it is too large"));
        }
        let file: Self = serde_json::from_slice(bytes)
            .map_err(|error| refused(format!("not a catalogue: {error}")))?;
        check_format(file.format)?;
        if file.signatures.len() > MAX_SIGNATURES {
            return Err(refused("too many signatures"));
        }
        Ok(file)
    }

    /// The keys with a valid signature over the text, whether they count or not.
    pub fn signed_by(&self) -> BTreeSet<String> {
        let message = message(&self.catalogue);
        self.signatures
            .iter()
            .filter(|s| is_hex_32(&s.key))
            .filter(|s| crate::package::signed(&s.key, &message, &s.signature))
            .map(|s| s.key.clone())
            .collect()
    }
}

/// The hex SHA-256 of a package or picture.
pub fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests;
