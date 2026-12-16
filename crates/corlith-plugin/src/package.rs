//! Plugin packages: `.tar.gz` archives with `plugin.toml`, `plugin.wasm`, optional
//! `assets/**`, an optional software bill of materials (`sbom.cdx.json`, see
//! [`crate::sbom`]) and `plugin.sig`.
//!
//! Reading goes through the shared hardened reader in [`crate::archive`]: entirely in
//! memory with hard caps (entry count, per-file and total decompressed size) and a strict
//! path policy, so a malicious archive is rejected before anything touches the filesystem.
//! Only regular files and directories are accepted: no links, devices or FIFOs, no absolute
//! paths, `..`, backslashes, drive letters, hidden or Windows-reserved names, and no
//! duplicates (compared case-insensitively). The package policy on top of that allows only
//! the files named here at the top level and anything (safe) below `assets/`.
//!
//! `plugin.sig` holds an ed25519 signature (checked with `verify_strict`) over a
//! domain-separated message binding the SHA-256 digests of the manifest, the component
//! and the asset listing (signature version 1) plus, when the package carries one, the
//! SBOM (signature version 2), and the hex public key that made it. Adding or removing an
//! SBOM therefore invalidates the signature like any other change.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use corlith_core::{Error, Result, msg};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::archive::{self, ArchivePolicy, EntryKind};
use crate::limits::ArchiveLimits;
use crate::manifest::Manifest;
use crate::sbom::Sbom;

pub const MANIFEST_FILE: &str = "plugin.toml";
pub const COMPONENT_FILE: &str = "plugin.wasm";
pub const SIGNATURE_FILE: &str = "plugin.sig";
/// The optional CycloneDX JSON software bill of materials (see [`crate::sbom`]).
pub const SBOM_FILE: &str = "sbom.cdx.json";
/// An optional key-rotation statement (see [`RotationStatement`]).
pub const ROTATION_FILE: &str = "plugin.rotation";
/// An optional registry release attestation (see [`ReleaseAttestation`]).
pub const ATTESTATION_FILE: &str = "plugin.attestation";
pub const ASSETS_DIR: &str = "assets";

/// Prefix of every signed message; changes whenever the message layout does.
const SIGNATURE_DOMAIN: &[u8] = b"corlith-plugin-signature-v1\0";
/// The layout that also binds the SBOM.
const SIGNATURE_DOMAIN_V2: &[u8] = b"corlith-plugin-signature-v2\0";
/// The layout that also binds the publication time (and the SBOM, if any).
const SIGNATURE_DOMAIN_V3: &[u8] = b"corlith-plugin-signature-v3\0";
const SIGNATURE_VERSION: u32 = 1;
const SIGNATURE_VERSION_SBOM: u32 = 2;
const SIGNATURE_VERSION_PUBLISHED: u32 = 3;
const SIGNATURE_ALGORITHM: &str = "ed25519";
const MAX_SIGNATURE_BYTES: usize = 4 * 1024;
/// Prefix of a key-rotation message.
const ROTATION_DOMAIN: &[u8] = b"corlith-plugin-key-rotation-v1\0";
/// Prefix of a release-attestation message.
const ATTESTATION_DOMAIN: &[u8] = b"corlith-plugin-release-attestation-v1\0";

/// Contents of `plugin.rotation`: the publisher of a plugin hands it over to another
/// signing key. Signed by the *previous* key over the plugin id and both keys, so only the
/// holder of the key a site has pinned for the plugin can name its successor. An upgrade
/// signed by a different key than the installed version inherits its status and grants
/// only when it carries a valid statement from the installed version's key naming the
/// upgrade's key; otherwise it needs review with nothing granted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotationStatement {
    pub plugin: corlith_core::MachineName,
    /// Hex public key being retired.
    pub previous_key: String,
    /// Hex public key taking over.
    pub next_key: String,
    /// Hex ed25519 signature by `previous_key`.
    pub signature: String,
}

impl RotationStatement {
    fn message(plugin: &corlith_core::MachineName, previous: &str, next: &str) -> Vec<u8> {
        let mut message = ROTATION_DOMAIN.to_vec();
        for part in [plugin.as_str(), previous, next] {
            message.extend_from_slice(part.to_ascii_lowercase().as_bytes());
            message.push(0);
        }
        message
    }

    /// Hand `plugin` over from `previous` to the key `next_key` (hex).
    pub fn sign(previous: &SigningKey, plugin: &corlith_core::MachineName, next_key: &str) -> Self {
        let previous_key = hex::encode(previous.verifying_key().to_bytes());
        let next_key = next_key.trim().to_ascii_lowercase();
        let signature = previous.sign(&Self::message(plugin, &previous_key, &next_key));
        Self {
            plugin: plugin.clone(),
            previous_key,
            next_key,
            signature: hex::encode(signature.to_bytes()),
        }
    }

    /// Whether this statement validly hands `plugin` from `previous` to `next` (hex keys).
    pub fn hands_over(
        &self,
        plugin: &corlith_core::MachineName,
        previous: &str,
        next: &str,
    ) -> bool {
        if &self.plugin != plugin
            || !self.previous_key.eq_ignore_ascii_case(previous)
            || !self.next_key.eq_ignore_ascii_case(next)
        {
            return false;
        }
        let Some(key) =
            decode_fixed::<32>(previous).and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
        else {
            return false;
        };
        let Some(signature) = decode_fixed::<64>(&self.signature) else {
            return false;
        };
        key.verify_strict(
            &Self::message(plugin, previous, next),
            &Signature::from_bytes(&signature),
        )
        .is_ok()
    }
}

/// Contents of `plugin.attestation`: a registry's signed statement about one release.
/// Today it carries one claim, `urgent`: the release fixes a security problem and should
/// skip a site's minimum release age ([`crate::ReleaseAgePolicy`]). Only a key the site
/// lists in [`crate::ReleaseAgePolicy::registry_keys`] counts — never the publisher's own
/// key, so a stolen publisher key cannot rush a release out.
///
/// Signed (ed25519, `verify_strict`) by `registry_key` over a domain-separated message:
/// `corlith-plugin-release-attestation-v1\0`, then the plugin id, the version, the
/// package's contents digest ([`Package::contents_digest`], which covers the publisher's
/// signed publication time) and `urgent` as `0`/`1`, each followed by `\0`, then
/// `issued_at` as 8 big-endian bytes. An attestation therefore names exactly one package
/// and cannot be moved to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseAttestation {
    pub plugin: corlith_core::MachineName,
    pub version: semver::Version,
    /// The package's [`Package::contents_digest`] (hex).
    pub contents_sha256: String,
    /// The release is an urgent security fix.
    pub urgent: bool,
    /// When the registry issued it (Unix seconds).
    pub issued_at: u64,
    /// Hex ed25519 public key of the registry.
    pub registry_key: String,
    /// Hex ed25519 signature by `registry_key`.
    pub signature: String,
}

impl ReleaseAttestation {
    fn message(
        plugin: &corlith_core::MachineName,
        version: &semver::Version,
        contents_sha256: &str,
        urgent: bool,
        issued_at: u64,
    ) -> Vec<u8> {
        let mut message = ATTESTATION_DOMAIN.to_vec();
        for part in [
            plugin.as_str(),
            &version.to_string(),
            &contents_sha256.to_ascii_lowercase(),
            if urgent { "1" } else { "0" },
        ] {
            message.extend_from_slice(part.as_bytes());
            message.push(0);
        }
        message.extend_from_slice(&issued_at.to_be_bytes());
        message
    }

    /// Attest a release with the registry's key.
    pub fn sign(
        registry: &SigningKey,
        plugin: &corlith_core::MachineName,
        version: &semver::Version,
        contents_sha256: &str,
        urgent: bool,
        issued_at: u64,
    ) -> Self {
        let signature = registry.sign(&Self::message(
            plugin,
            version,
            contents_sha256,
            urgent,
            issued_at,
        ));
        Self {
            plugin: plugin.clone(),
            version: version.clone(),
            contents_sha256: contents_sha256.to_ascii_lowercase(),
            urgent,
            issued_at,
            registry_key: hex::encode(registry.verifying_key().to_bytes()),
            signature: hex::encode(signature.to_bytes()),
        }
    }

    /// Whether this attestation is validly signed by one of `registry_keys` (hex) and
    /// names exactly `package`.
    pub fn verifies(&self, registry_keys: &[String], package: &Package) -> bool {
        if self.plugin != package.manifest.id
            || self.version != package.manifest.version
            || !self
                .contents_sha256
                .eq_ignore_ascii_case(&package.contents_digest())
            || !registry_keys
                .iter()
                .any(|key| key.trim().eq_ignore_ascii_case(&self.registry_key))
        {
            return false;
        }
        let Some(key) = decode_fixed::<32>(&self.registry_key)
            .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
        else {
            return false;
        };
        let Some(signature) = decode_fixed::<64>(&self.signature) else {
            return false;
        };
        key.verify_strict(
            &Self::message(
                &self.plugin,
                &self.version,
                &self.contents_sha256,
                self.urgent,
                self.issued_at,
            ),
            &Signature::from_bytes(&signature),
        )
        .is_ok()
    }
}

/// Contents of `plugin.sig`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureFile {
    pub version: u32,
    pub algorithm: String,
    /// Hex-encoded ed25519 public key (32 bytes).
    pub public_key: String,
    /// Hex-encoded signature (64 bytes).
    pub signature: String,
    /// When the publisher released the package (Unix seconds), covered by the signature
    /// (signature version 3; absent in versions 1 and 2): what a site's minimum release
    /// age is measured from ([`crate::ReleaseAgePolicy`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<u64>,
}

/// Outcome of checking a package signature against the trusted publisher keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Verification {
    /// Valid signature by a key in `plugins.trusted_keys`.
    Trusted { key: String },
    /// Valid signature, but by a key nobody trusted.
    UntrustedKey { key: String },
    /// No `plugin.sig`.
    Unsigned,
    /// A signature is present but wrong or malformed. Never installable.
    Invalid { reason: String },
}

impl Verification {
    pub fn is_trusted(&self) -> bool {
        matches!(self, Self::Trusted { .. })
    }

    /// The hex public key of a valid signature (trusted or not).
    pub fn key(&self) -> Option<&str> {
        match self {
            Self::Trusted { key } | Self::UntrustedKey { key } => Some(key),
            Self::Unsigned | Self::Invalid { .. } => None,
        }
    }
}

/// A parsed, size-checked plugin package.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub manifest: Manifest,
    manifest_bytes: Vec<u8>,
    component: Vec<u8>,
    /// Relative to `assets/`.
    assets: BTreeMap<String, Vec<u8>>,
    /// The raw SBOM and what was read from it.
    sbom: Option<(Vec<u8>, Sbom)>,
    rotation: Option<RotationStatement>,
    attestation: Option<ReleaseAttestation>,
    signature: Option<SignatureFile>,
}

impl Package {
    /// Build a package from its parts (validates the manifest). A theme package carries no
    /// component: `component` must be empty for one.
    pub fn new(manifest_bytes: Vec<u8>, component: Vec<u8>) -> Result<Self> {
        let manifest = Manifest::parse(&manifest_bytes)?;
        if manifest.is_theme() && !component.is_empty() {
            return Err(invalid(format!(
                "a theme package carries no code: remove {COMPONENT_FILE}"
            )));
        }
        Ok(Self {
            manifest,
            manifest_bytes,
            component,
            assets: BTreeMap::new(),
            sbom: None,
            rotation: None,
            attestation: None,
            signature: None,
        })
    }

    pub fn manifest_bytes(&self) -> &[u8] {
        &self.manifest_bytes
    }

    /// The package's interface catalogues (`[catalogues]` of the manifest), `(language, source)`,
    /// each checked as hostile input by `corlith_i18n::check_package`: the package limits, ids
    /// under `pkg-<id>-`, plain text, references only to its own messages, bounded expansion.
    pub fn catalogues(&self) -> Result<Vec<(String, String)>> {
        let mut catalogues = Vec::new();
        for (language, path) in &self.manifest.catalogues {
            let Some(bytes) = self.assets.get(path) else {
                return Err(invalid(format!(
                    "the catalogue `{path}` ({language}) is not among the package's assets"
                )));
            };
            let source = std::str::from_utf8(bytes)
                .map_err(|_| invalid(format!("the catalogue `{path}` is not UTF-8 text")))?;
            if let Err(problems) = corlith_i18n::check_package(self.manifest.id.as_str(), source) {
                let shown: Vec<String> = problems
                    .iter()
                    .take(5)
                    .map(|problem| corlith_core::Text::from(problem.clone()).to_string())
                    .collect();
                return Err(invalid(format!(
                    "the catalogue `{path}` ({language}) was refused: {}",
                    shown.join("; ")
                )));
            }
            catalogues.push((language.clone(), source.to_owned()));
        }
        Ok(catalogues)
    }

    /// The WebAssembly component (empty for a theme package).
    pub fn component(&self) -> &[u8] {
        &self.component
    }

    /// Asset files, keyed by path relative to `assets/`.
    pub fn assets(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.assets
    }

    /// Add or replace an asset (path relative to `assets/`, checked against the package
    /// path policy). Any existing signature no longer matches afterwards: sign again.
    pub fn insert_asset(&mut self, path: &str, data: Vec<u8>) -> Result<()> {
        let full = format!("{ASSETS_DIR}/{path}");
        let limits = ArchiveLimits::default();
        let checked = archive::check_path(&full, EntryKind::File, &limits).map_err(|why| {
            invalid(format!(
                "unsafe entry path `{}`: {why}",
                archive::printable(&full)
            ))
        })?;
        let mut paths: Vec<String> = self
            .assets
            .keys()
            .filter(|existing| !existing.eq_ignore_ascii_case(path))
            .map(|existing| format!("{ASSETS_DIR}/{existing}"))
            .collect();
        paths.push(checked);
        archive::check_no_file_is_a_directory(paths.iter().map(String::as_str)).map_err(invalid)?;
        self.assets
            .retain(|existing, _| !existing.eq_ignore_ascii_case(path));
        self.assets.insert(path.to_owned(), data);
        Ok(())
    }

    pub fn signature(&self) -> Option<&SignatureFile> {
        self.signature.as_ref()
    }

    /// The package's software bill of materials, if it carries one (validated; covered by
    /// the signature).
    pub fn sbom(&self) -> Option<&Sbom> {
        self.sbom.as_ref().map(|(_, sbom)| sbom)
    }

    /// The SBOM file exactly as packaged.
    pub fn sbom_bytes(&self) -> Option<&[u8]> {
        self.sbom.as_ref().map(|(bytes, _)| bytes.as_slice())
    }

    /// Attach (or with `None` remove) the SBOM, validating it against this package's
    /// manifest. Any existing signature no longer matches afterwards: sign again.
    pub fn set_sbom(&mut self, bytes: Option<Vec<u8>>) -> Result<()> {
        self.sbom = match bytes {
            Some(bytes) => {
                let sbom = Sbom::parse(&bytes, &self.manifest)?;
                Some((bytes, sbom))
            }
            None => None,
        };
        Ok(())
    }

    /// The key-rotation statement the package carries, if any.
    pub fn rotation(&self) -> Option<&RotationStatement> {
        self.rotation.as_ref()
    }

    /// Attach (or remove) a key-rotation statement. It is self-authenticating, so the
    /// package signature does not cover it and stays valid.
    pub fn set_rotation(&mut self, rotation: Option<RotationStatement>) {
        self.rotation = rotation;
    }

    /// SHA-256 of the manifest and the component, hex encoded.
    pub fn digests(&self) -> (String, String) {
        (
            hex::encode(Sha256::digest(&self.manifest_bytes)),
            hex::encode(Sha256::digest(&self.component)),
        )
    }

    /// SHA-256 of everything the signature covers (manifest, component, every asset and
    /// the SBOM), hex encoded: one digest that pins the whole package.
    pub fn contents_digest(&self) -> String {
        hex::encode(Sha256::digest(self.signed_message()))
    }

    /// SHA-256 of each asset, keyed by path relative to `assets/`.
    pub fn asset_digests(&self) -> BTreeMap<String, [u8; 32]> {
        self.assets
            .iter()
            .map(|(path, data)| (path.clone(), Sha256::digest(data).into()))
            .collect()
    }

    /// The archive policy for plugin packages with `limits`.
    pub fn archive_policy(limits: &ArchiveLimits) -> ArchivePolicy {
        ArchivePolicy::new("package", *limits)
    }

    /// Read a `.tar.gz` package with the default [`ArchiveLimits`].
    pub fn from_archive(bytes: &[u8]) -> Result<Self> {
        Self::from_archive_with(bytes, &ArchiveLimits::default())
    }

    /// Read a `.tar.gz` package, enforcing `limits` and the path policy.
    pub fn from_archive_with(bytes: &[u8], limits: &ArchiveLimits) -> Result<Self> {
        let contents =
            archive::read_tar_gz(bytes, &Self::archive_policy(limits), accept_package_entry)?;
        let mut files = Files::default();
        for (path, data) in contents.files {
            files.insert(path, data)?;
        }
        files.into_package()
    }

    /// Read an unpacked plugin directory (`plugin.toml`, `plugin.wasm`, `assets/**` and,
    /// if present, `sbom.cdx.json` and `plugin.sig`), applying the same limits and path
    /// policy as archives.
    pub fn from_dir(dir: &Path) -> Result<Self> {
        let limits = ArchiveLimits::default();
        let mut files = Files::default();
        let mut total = 0u64;
        for name in [
            MANIFEST_FILE,
            COMPONENT_FILE,
            SBOM_FILE,
            ROTATION_FILE,
            ATTESTATION_FILE,
            SIGNATURE_FILE,
        ] {
            let path = dir.join(name);
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() => {
                    let data = read_file(&path, &limits, &mut total)?;
                    files.insert(name.to_owned(), data)?;
                }
                Ok(_) => return Err(invalid(format!("`{name}` is not a regular file"))),
                Err(_) => {}
            }
        }
        let assets = dir.join(ASSETS_DIR);
        if std::fs::symlink_metadata(&assets).is_ok_and(|meta| meta.is_dir()) {
            let mut stack = vec![(assets, ASSETS_DIR.to_owned())];
            while let Some((dir, prefix)) = stack.pop() {
                for entry in std::fs::read_dir(&dir).map_err(io_error)? {
                    let entry = entry.map_err(io_error)?;
                    let name = entry
                        .file_name()
                        .into_string()
                        .map_err(|_| invalid("asset names must be UTF-8"))?;
                    let relative = format!("{prefix}/{name}");
                    let meta = entry.file_type().map_err(io_error)?;
                    let kind = if meta.is_dir() {
                        EntryKind::Directory
                    } else {
                        EntryKind::File
                    };
                    let relative =
                        archive::check_path(&relative, kind, &limits).map_err(|why| {
                            invalid(format!(
                                "unsafe entry path `{}`: {why}",
                                archive::printable(&relative)
                            ))
                        })?;
                    if meta.is_dir() {
                        stack.push((entry.path(), relative));
                    } else if meta.is_file() {
                        let data = read_file(&entry.path(), &limits, &mut total)?;
                        files.insert(relative, data)?;
                    } else {
                        return Err(invalid(format!("`{relative}` is not a regular file")));
                    }
                }
            }
        }
        files.into_package()
    }

    /// Serialize as a deterministic `.tar.gz` (sorted entries, zero timestamps, 0644).
    pub fn to_archive(&self) -> Result<Vec<u8>> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let mut append = |path: &str, data: &[u8]| -> Result<()> {
            let mut header = tar::Header::new_ustar();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_mtime(0);
            builder
                .append_data(&mut header, path, data)
                .map_err(|error| Error::internal(format!("could not write package: {error}")))
        };
        append(MANIFEST_FILE, &self.manifest_bytes)?;
        if !self.manifest.is_theme() {
            append(COMPONENT_FILE, &self.component)?;
        }
        for (path, data) in &self.assets {
            append(&format!("{ASSETS_DIR}/{path}"), data)?;
        }
        if let Some(sbom) = self.sbom_bytes() {
            append(SBOM_FILE, sbom)?;
        }
        if let Some(rotation) = &self.rotation {
            let json = serde_json::to_vec_pretty(rotation).map_err(Error::internal)?;
            append(ROTATION_FILE, &json)?;
        }
        if let Some(attestation) = &self.attestation {
            let json = serde_json::to_vec_pretty(attestation).map_err(Error::internal)?;
            append(ATTESTATION_FILE, &json)?;
        }
        if let Some(signature) = &self.signature {
            let json = serde_json::to_vec_pretty(signature).map_err(Error::internal)?;
            append(SIGNATURE_FILE, &json)?;
        }
        let encoder = builder
            .into_inner()
            .map_err(|error| Error::internal(format!("could not write package: {error}")))?;
        encoder
            .finish()
            .map_err(|error| Error::internal(format!("could not write package: {error}")))
    }

    /// Write the package files into `dir`, which must exist and be empty. Files are
    /// created with `create_new`, so nothing pre-existing is ever followed or replaced.
    pub fn write_to(&self, dir: &Path) -> Result<()> {
        let write = |relative: &str, data: &[u8]| -> Result<()> {
            let path = dir.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(io_error)?;
            }
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(io_error)?;
            std::io::Write::write_all(&mut file, data).map_err(io_error)?;
            file.sync_all().map_err(io_error)
        };
        write(MANIFEST_FILE, &self.manifest_bytes)?;
        if !self.manifest.is_theme() {
            write(COMPONENT_FILE, &self.component)?;
        }
        for (path, data) in &self.assets {
            write(&format!("{ASSETS_DIR}/{path}"), data)?;
        }
        if let Some(sbom) = self.sbom_bytes() {
            write(SBOM_FILE, sbom)?;
        }
        if let Some(rotation) = &self.rotation {
            let json = serde_json::to_vec_pretty(rotation).map_err(Error::internal)?;
            write(ROTATION_FILE, &json)?;
        }
        if let Some(attestation) = &self.attestation {
            let json = serde_json::to_vec_pretty(attestation).map_err(Error::internal)?;
            write(ATTESTATION_FILE, &json)?;
        }
        if let Some(signature) = &self.signature {
            let json = serde_json::to_vec_pretty(signature).map_err(Error::internal)?;
            write(SIGNATURE_FILE, &json)?;
        }
        Ok(())
    }

    /// The registry release attestation the package carries, if any (self-authenticating:
    /// not covered by the package signature; see [`ReleaseAttestation`]).
    pub fn attestation(&self) -> Option<&ReleaseAttestation> {
        self.attestation.as_ref()
    }

    /// Attach (or remove) a registry release attestation. The package signature stays
    /// valid.
    pub fn set_attestation(&mut self, attestation: Option<ReleaseAttestation>) {
        self.attestation = attestation;
    }

    /// The publication time the signature carries (Unix seconds; signature version 3).
    /// Only meaningful once [`verify`](Self::verify) found the signature valid.
    pub fn published_at(&self) -> Option<u64> {
        self.signature
            .as_ref()
            .and_then(|signature| signature.published_at)
    }

    /// The exact bytes covered by the signature: version 1 without an SBOM, version 2
    /// (another domain, plus the SBOM's digest) with one, version 3 (another domain, the
    /// SBOM's digest or none, and the publication time) when the signature carries one.
    fn signed_message(&self) -> Vec<u8> {
        self.signed_message_with(self.published_at())
    }

    fn signed_message_with(&self, published_at: Option<u64>) -> Vec<u8> {
        let mut assets = Sha256::new();
        for (path, data) in &self.assets {
            assets.update(path.as_bytes());
            assets.update([0]);
            assets.update(Sha256::digest(data));
        }
        let mut message = Vec::with_capacity(SIGNATURE_DOMAIN_V3.len() + 136);
        message.extend_from_slice(match (published_at, &self.sbom) {
            (Some(_), _) => SIGNATURE_DOMAIN_V3,
            (None, Some(_)) => SIGNATURE_DOMAIN_V2,
            (None, None) => SIGNATURE_DOMAIN,
        });
        message.extend_from_slice(&Sha256::digest(&self.manifest_bytes));
        message.extend_from_slice(&Sha256::digest(&self.component));
        message.extend_from_slice(&assets.finalize());
        match (published_at, self.sbom_bytes()) {
            (None, Some(sbom)) => message.extend_from_slice(&Sha256::digest(sbom)),
            (None, None) => {}
            (Some(at), sbom) => {
                match sbom {
                    Some(sbom) => {
                        message.push(1);
                        message.extend_from_slice(&Sha256::digest(sbom));
                    }
                    None => message.push(0),
                }
                message.extend_from_slice(&at.to_be_bytes());
            }
        }
        message
    }

    /// The signature version this package's layout calls for.
    fn signature_version(&self) -> u32 {
        if self.published_at().is_some() {
            SIGNATURE_VERSION_PUBLISHED
        } else if self.sbom.is_some() {
            SIGNATURE_VERSION_SBOM
        } else {
            SIGNATURE_VERSION
        }
    }

    /// Sign with `key`, replacing any existing signature (signature version 1 or 2: no
    /// publication time; see [`sign_published`](Self::sign_published)).
    pub fn sign(&mut self, key: &SigningKey) {
        self.sign_with(key, None);
    }

    /// Sign with `key` and a publication time (Unix seconds) the signature covers
    /// (signature version 3), replacing any existing signature. Sites with a minimum
    /// release age measure it from this time.
    pub fn sign_published(&mut self, key: &SigningKey, published_at: u64) {
        self.sign_with(key, Some(published_at));
    }

    fn sign_with(&mut self, key: &SigningKey, published_at: Option<u64>) {
        let signature = key.sign(&self.signed_message_with(published_at));
        self.signature = Some(SignatureFile {
            version: if published_at.is_some() {
                SIGNATURE_VERSION_PUBLISHED
            } else if self.sbom.is_some() {
                SIGNATURE_VERSION_SBOM
            } else {
                SIGNATURE_VERSION
            },
            algorithm: SIGNATURE_ALGORITHM.to_owned(),
            public_key: hex::encode(key.verifying_key().to_bytes()),
            signature: hex::encode(signature.to_bytes()),
            published_at,
        });
    }

    /// Check the signature against `trusted_keys` (hex public keys).
    pub fn verify(&self, trusted_keys: &[String]) -> Verification {
        let Some(file) = &self.signature else {
            return Verification::Unsigned;
        };
        let invalid = |reason: &str| Verification::Invalid {
            reason: reason.to_owned(),
        };
        if file.algorithm != SIGNATURE_ALGORITHM
            || !matches!(
                file.version,
                SIGNATURE_VERSION | SIGNATURE_VERSION_SBOM | SIGNATURE_VERSION_PUBLISHED
            )
        {
            return invalid("unsupported signature version or algorithm");
        }
        if (file.version == SIGNATURE_VERSION_PUBLISHED) != file.published_at.is_some() {
            return invalid("the signature version and its publication time disagree");
        }
        if file.version != self.signature_version() {
            return invalid(if self.sbom.is_some() {
                "the package carries an SBOM its signature does not cover"
            } else {
                "the signature covers an SBOM the package does not carry"
            });
        }
        let Some(key) = decode_fixed::<32>(&file.public_key)
            .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
        else {
            return invalid("malformed public key");
        };
        let Some(signature) = decode_fixed::<64>(&file.signature) else {
            return invalid("malformed signature");
        };
        let signature = Signature::from_bytes(&signature);
        if key
            .verify_strict(&self.signed_message(), &signature)
            .is_err()
        {
            return invalid("signature does not match the package contents");
        }
        let key = hex::encode(key.to_bytes());
        if trusted_keys
            .iter()
            .any(|trusted| trusted.trim().eq_ignore_ascii_case(&key))
        {
            Verification::Trusted { key }
        } else {
            Verification::UntrustedKey { key }
        }
    }
}

/// The package policy on top of the shared archive rules: the known files at the top
/// level, anything below `assets/`.
fn accept_package_entry(path: &str, kind: EntryKind) -> std::result::Result<(), String> {
    let top = path.split('/').next().unwrap_or_default();
    let allowed = match kind {
        EntryKind::Directory => top == ASSETS_DIR,
        EntryKind::File if path.contains('/') => top == ASSETS_DIR,
        EntryKind::File => matches!(
            path,
            MANIFEST_FILE
                | COMPONENT_FILE
                | SIGNATURE_FILE
                | SBOM_FILE
                | ROTATION_FILE
                | ATTESTATION_FILE
        ),
    };
    if allowed {
        Ok(())
    } else {
        Err("unexpected top-level entry".to_owned())
    }
}

/// A new random signing key and its hex-encoded public key.
pub fn generate_keypair() -> (SigningKey, String) {
    let secret: [u8; 32] = rand::random();
    let key = SigningKey::from_bytes(&secret);
    let public = hex::encode(key.verifying_key().to_bytes());
    (key, public)
}

/// Parse a hex-encoded 32-byte signing key (as stored by the CLI).
pub fn signing_key_from_hex(hex_key: &str) -> Result<SigningKey> {
    decode_fixed::<32>(hex_key.trim())
        .map(|bytes| SigningKey::from_bytes(&bytes))
        .ok_or_else(|| Error::invalid("key", msg!("plugin-key-hex-expected")))
}

/// Pack an unpacked plugin directory into unsigned `.tar.gz` bytes (any `plugin.sig` in
/// the directory is dropped: sign with [`sign_package`]).
pub fn pack(dir: &Path) -> Result<Vec<u8>> {
    let mut package = Package::from_dir(dir)?;
    package.signature = None;
    package.to_archive()
}

/// Sign package bytes, returning the signed package bytes.
pub fn sign_package(package: &[u8], key: &SigningKey) -> Result<Vec<u8>> {
    let mut package = Package::from_archive(package)?;
    package.sign(key);
    package.to_archive()
}

/// Parse package bytes and check their signature.
pub fn verify(package: &[u8], trusted_keys: &[String]) -> Result<(Package, Verification)> {
    let package = Package::from_archive(package)?;
    let verification = package.verify(trusted_keys);
    Ok((package, verification))
}

/// Safely extract package bytes into `dir` (which must exist and be empty). Applies no
/// trust policy: callers decide what to do with [`Package::verify`].
pub fn unpack_to(package: &[u8], dir: &Path) -> Result<Package> {
    let package = Package::from_archive(package)?;
    package.write_to(dir)?;
    Ok(package)
}

/// Collects the recognised files of a package.
#[derive(Default)]
struct Files {
    manifest: Option<Vec<u8>>,
    component: Option<Vec<u8>>,
    sbom: Option<Vec<u8>>,
    rotation: Option<Vec<u8>>,
    attestation: Option<Vec<u8>>,
    signature: Option<Vec<u8>>,
    assets: BTreeMap<String, Vec<u8>>,
}

impl Files {
    fn insert(&mut self, path: String, data: Vec<u8>) -> Result<()> {
        let slot = match path.as_str() {
            MANIFEST_FILE => &mut self.manifest,
            COMPONENT_FILE => &mut self.component,
            SBOM_FILE => &mut self.sbom,
            ROTATION_FILE => &mut self.rotation,
            ATTESTATION_FILE => &mut self.attestation,
            SIGNATURE_FILE => &mut self.signature,
            _ => match path.strip_prefix("assets/") {
                Some(asset) => {
                    if self.assets.insert(asset.to_owned(), data).is_some() {
                        return Err(invalid(format!("duplicate entry `{path}`")));
                    }
                    return Ok(());
                }
                None => return Err(invalid(format!("unexpected file `{path}`"))),
            },
        };
        if slot.replace(data).is_some() {
            return Err(invalid(format!("duplicate entry `{path}`")));
        }
        Ok(())
    }

    fn into_package(self) -> Result<Package> {
        // A path cannot be both a file and a directory (`assets/a` and `assets/a/b`),
        // compared case-insensitively like duplicates: such a package could never be
        // written, so it is refused here rather than half-way through an install.
        let paths: Vec<String> = self
            .assets
            .keys()
            .map(|path| format!("{ASSETS_DIR}/{path}"))
            .collect();
        archive::check_no_file_is_a_directory(paths.iter().map(String::as_str)).map_err(invalid)?;
        let manifest_bytes = self
            .manifest
            .ok_or_else(|| invalid(format!("missing {MANIFEST_FILE}")))?;
        // A theme package has no component (and `Package::new` refuses one that does).
        let component = match self.component {
            Some(component) => component,
            None if Manifest::parse(&manifest_bytes)?.is_theme() => Vec::new(),
            None => return Err(invalid(format!("missing {COMPONENT_FILE}"))),
        };
        let signature = self
            .signature
            .map(|bytes| {
                if bytes.len() > MAX_SIGNATURE_BYTES {
                    return Err(invalid("plugin.sig is too large"));
                }
                serde_json::from_slice::<SignatureFile>(&bytes)
                    .map_err(|_| invalid("plugin.sig is malformed"))
            })
            .transpose()?;
        let rotation = self
            .rotation
            .map(|bytes| {
                if bytes.len() > MAX_SIGNATURE_BYTES {
                    return Err(invalid("plugin.rotation is too large"));
                }
                serde_json::from_slice::<RotationStatement>(&bytes)
                    .map_err(|_| invalid("plugin.rotation is malformed"))
            })
            .transpose()?;
        let attestation = self
            .attestation
            .map(|bytes| {
                if bytes.len() > MAX_SIGNATURE_BYTES {
                    return Err(invalid("plugin.attestation is too large"));
                }
                serde_json::from_slice::<ReleaseAttestation>(&bytes)
                    .map_err(|_| invalid("plugin.attestation is malformed"))
            })
            .transpose()?;
        let mut package = Package::new(manifest_bytes, component)?;
        package.assets = self.assets;
        package.rotation = rotation;
        package.attestation = attestation;
        package.set_sbom(self.sbom)?;
        package.signature = signature;
        // A package's catalogues are untrusted text: checked as such before it goes anywhere.
        package.catalogues()?;
        Ok(package)
    }
}

fn read_file(path: &Path, limits: &ArchiveLimits, total: &mut u64) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).map_err(io_error)?;
    let mut data = Vec::new();
    file.take(limits.max_file_bytes + 1)
        .read_to_end(&mut data)
        .map_err(io_error)?;
    if data.len() as u64 > limits.max_file_bytes {
        return Err(invalid(format!(
            "`{}` exceeds {} bytes",
            path.display(),
            limits.max_file_bytes
        )));
    }
    *total += data.len() as u64;
    if *total > limits.max_total_bytes {
        return Err(invalid(format!(
            "package contents exceed {} bytes",
            limits.max_total_bytes
        )));
    }
    Ok(data)
}

fn decode_fixed<const N: usize>(hex_text: &str) -> Option<[u8; N]> {
    hex::decode(hex_text).ok()?.try_into().ok()
}

fn invalid(message: impl Into<corlith_core::Text>) -> Error {
    Error::invalid("package", message)
}

fn io_error(error: std::io::Error) -> Error {
    Error::storage(format!("plugin package I/O failed: {error}"))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::archive::is_windows_reserved;

    const MANIFEST: &str =
        "id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\napi_version = \"0.1\"\n";

    fn package() -> Package {
        let mut package =
            Package::new(MANIFEST.as_bytes().to_vec(), b"\0asm-component".to_vec()).expect("valid");
        package
            .assets
            .insert("css/site.css".to_owned(), b"body{}".to_vec());
        package
    }

    /// A raw tar entry, bypassing every check `tar::Builder` would apply.
    struct Raw<'a> {
        path: &'a [u8],
        kind: tar::EntryType,
        data: &'a [u8],
        size: Option<u64>,
        link: Option<&'a [u8]>,
    }

    fn raw(path: &'static str, data: &'static [u8]) -> Raw<'static> {
        Raw {
            path: path.as_bytes(),
            kind: tar::EntryType::Regular,
            data,
            size: None,
            link: None,
        }
    }

    fn craft(entries: &[Raw<'_>]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for entry in entries {
            let mut header = tar::Header::new_gnu();
            {
                let gnu = header.as_gnu_mut().expect("gnu header");
                gnu.name[..entry.path.len()].copy_from_slice(entry.path);
                if let Some(link) = entry.link {
                    gnu.linkname[..link.len()].copy_from_slice(link);
                }
            }
            header.set_entry_type(entry.kind);
            header.set_mode(0o644);
            header.set_size(entry.size.unwrap_or(entry.data.len() as u64));
            header.set_cksum();
            builder.append(&header, entry.data).expect("append");
        }
        let tar = builder.into_inner().expect("tar");
        gzip(&tar)
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(data).expect("gzip");
        encoder.finish().expect("gzip")
    }

    fn base() -> Vec<Raw<'static>> {
        vec![
            raw(MANIFEST_FILE, MANIFEST.as_bytes()),
            raw(COMPONENT_FILE, b"\0asm"),
        ]
    }

    fn assert_rejected(entries: Vec<Raw<'_>>, needle: &str) {
        let error = Package::from_archive(&craft(&entries)).expect_err("must be rejected");
        assert!(
            error.to_string().contains(needle),
            "{error} does not mention {needle:?}"
        );
    }

    #[test]
    fn round_trips_deterministically() {
        let package = package();
        let bytes = package.to_archive().expect("packs");
        assert_eq!(bytes, package.to_archive().expect("packs again"));
        let parsed = Package::from_archive(&bytes).expect("parses");
        assert_eq!(parsed, package);
        assert_eq!(parsed.assets()["css/site.css"], b"body{}");
        assert_eq!(parsed.manifest.id.as_str(), "demo");
        assert!(parsed.signature().is_none());
    }

    #[test]
    fn packs_from_and_writes_to_directories() {
        let source = tempfile::tempdir().expect("tempdir");
        package().write_to(source.path()).expect("writes");
        assert!(source.path().join("assets/css/site.css").is_file());
        let bytes = pack(source.path()).expect("packs");
        let target = tempfile::tempdir().expect("tempdir");
        let unpacked = unpack_to(&bytes, target.path()).expect("unpacks");
        assert_eq!(unpacked, package());
        // Writing again into a non-empty directory never overwrites.
        assert!(unpacked.write_to(target.path()).is_err());
    }

    #[test]
    fn signature_verification_matrix() {
        let (key, public) = generate_keypair();
        let (other_key, other_public) = generate_keypair();
        assert_ne!(public, other_public);
        let mut signed = package();
        signed.sign(&key);
        let bytes = signed.to_archive().expect("packs");

        let trusted = vec![public.to_uppercase(), "garbage".to_owned()];
        let (parsed, outcome) = verify(&bytes, &trusted).expect("parses");
        assert_eq!(
            outcome,
            Verification::Trusted {
                key: public.clone()
            }
        );
        assert!(outcome.is_trusted());
        assert_eq!(
            parsed.verify(std::slice::from_ref(&other_public)),
            Verification::UntrustedKey {
                key: public.clone()
            }
        );
        assert_eq!(package().verify(&trusted), Verification::Unsigned);

        // Tampering with any signed part invalidates the signature.
        let mut tampered = signed.clone();
        tampered.component.push(0);
        assert!(matches!(
            tampered.verify(&trusted),
            Verification::Invalid { .. }
        ));
        let mut tampered = signed.clone();
        tampered.manifest_bytes.extend_from_slice(b"# changed\n");
        assert!(matches!(
            tampered.verify(&trusted),
            Verification::Invalid { .. }
        ));
        let mut tampered = signed.clone();
        tampered
            .assets
            .insert("evil.svg".to_owned(), b"<svg/>".to_vec());
        assert!(matches!(
            tampered.verify(&trusted),
            Verification::Invalid { .. }
        ));

        // Claiming a trusted key for a signature made by another key is invalid.
        let mut forged = package();
        forged.sign(&other_key);
        if let Some(file) = forged.signature.as_mut() {
            file.public_key = public.clone();
        }
        assert!(matches!(
            forged.verify(&trusted),
            Verification::Invalid { .. }
        ));

        // Malformed signature files are invalid, not unsigned.
        for mutate in [
            |f: &mut SignatureFile| f.signature = "zz".to_owned(),
            |f: &mut SignatureFile| f.public_key = "00".repeat(31),
            |f: &mut SignatureFile| f.algorithm = "rsa".to_owned(),
            |f: &mut SignatureFile| f.version = 2,
            |f: &mut SignatureFile| f.signature = "00".repeat(64),
        ] {
            let mut broken = signed.clone();
            if let Some(file) = broken.signature.as_mut() {
                mutate(file);
            }
            assert!(matches!(
                broken.verify(&trusted),
                Verification::Invalid { .. }
            ));
        }

        // sign_package produces the same verdict from bytes.
        let unsigned = package().to_archive().expect("packs");
        let resigned = sign_package(&unsigned, &key).expect("signs");
        assert!(
            verify(&resigned, std::slice::from_ref(&public))
                .expect("parses")
                .1
                .is_trusted()
        );
        let hex_key = hex::encode(key.to_bytes());
        assert_eq!(
            signing_key_from_hex(&hex_key).expect("parses").to_bytes(),
            key.to_bytes()
        );
        assert!(signing_key_from_hex("nope").is_err());
    }

    fn sbom_bytes() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "bomFormat": "CycloneDX",
            "specVersion": "1.5",
            "metadata": {"component": {"name": "demo", "version": "1.0.0"}},
            "components": [{"name": "serde", "version": "1.0.0", "purl": "pkg:cargo/serde@1.0.0"}]
        }))
        .expect("json")
    }

    #[test]
    fn the_sbom_is_signed_validated_and_round_trips() {
        let (key, public) = generate_keypair();
        let trusted = vec![public];
        let mut package = package();
        package.set_sbom(Some(sbom_bytes())).expect("valid sbom");
        assert_eq!(package.sbom().expect("sbom").components[0].name, "serde");
        package.sign(&key);
        assert_eq!(
            package.signature().expect("signed").version,
            SIGNATURE_VERSION_SBOM
        );
        assert!(package.verify(&trusted).is_trusted());
        let bytes = package.to_archive().expect("packs");
        let parsed = Package::from_archive(&bytes).expect("parses");
        assert_eq!(parsed, package);
        assert_eq!(parsed.sbom_bytes(), Some(sbom_bytes().as_slice()));
        let dir = tempfile::tempdir().expect("tempdir");
        parsed.write_to(dir.path()).expect("writes");
        assert_eq!(Package::from_dir(dir.path()).expect("reads"), package);

        // Stripping the SBOM, or changing it, breaks the signature.
        let mut stripped = package.clone();
        stripped.sbom = None;
        assert!(
            matches!(stripped.verify(&trusted), Verification::Invalid { reason } if reason.contains("SBOM"))
        );
        let mut changed = package.clone();
        let mut other = sbom_bytes();
        other.push(b' ');
        changed.set_sbom(Some(other)).expect("valid");
        assert!(matches!(
            changed.verify(&trusted),
            Verification::Invalid { .. }
        ));
        // Adding one to a package signed without breaks it too.
        let mut plain = super::tests::package();
        plain.sign(&key);
        assert!(plain.verify(&trusted).is_trusted());
        plain.set_sbom(Some(sbom_bytes())).expect("valid");
        assert!(
            matches!(plain.verify(&trusted), Verification::Invalid { reason } if reason.contains("SBOM"))
        );
        // The digest pinning the package covers the SBOM.
        assert_ne!(
            plain.contents_digest(),
            super::tests::package().contents_digest()
        );

        // A malformed SBOM refuses the package.
        let mut entries = base();
        entries.push(raw(SBOM_FILE, b"{\"bomFormat\":\"SPDX\"}"));
        assert_rejected(entries, "CycloneDX");
    }

    #[test]
    fn rotation_statements_round_trip_and_bind_id_and_keys() {
        let (old, old_public) = generate_keypair();
        let (_, new_public) = generate_keypair();
        let id = corlith_core::MachineName::new("demo").expect("id");
        let other = corlith_core::MachineName::new("other").expect("id");
        let statement = RotationStatement::sign(&old, &id, &new_public.to_uppercase());
        assert!(statement.hands_over(&id, &old_public, &new_public));
        assert!(!statement.hands_over(&other, &old_public, &new_public));
        assert!(!statement.hands_over(&id, &new_public, &new_public));
        assert!(!statement.hands_over(&id, &old_public, &old_public));
        let mut forged = statement.clone();
        forged.signature = "00".repeat(64);
        assert!(!forged.hands_over(&id, &old_public, &new_public));
        forged.signature = "zz".into();
        assert!(!forged.hands_over(&id, &old_public, &new_public));
        assert!(!statement.hands_over(&id, "nothex", &new_public));

        let mut package = package();
        package.set_rotation(Some(statement.clone()));
        let parsed = Package::from_archive(&package.to_archive().expect("packs")).expect("parses");
        assert_eq!(parsed.rotation(), Some(&statement));
        let mut entries = base();
        entries.push(raw(ROTATION_FILE, b"{"));
        assert_rejected(entries, "plugin.rotation");
    }

    #[test]
    fn assets_can_be_added_safely() {
        let mut package = package();
        package
            .insert_asset("img/a.png", b"1".to_vec())
            .expect("ok");
        package
            .insert_asset("IMG/A.png", b"2".to_vec())
            .expect("replaces");
        assert_eq!(package.assets().len(), 2, "{:?}", package.assets().keys());
        for bad in ["../x", "a/../../b", "css/site.css/x", ".hidden", "con"] {
            assert!(package.insert_asset(bad, Vec::new()).is_err(), "{bad}");
        }
        assert_eq!(package.asset_digests().len(), 2);
    }

    /// A package's catalogue is hostile input: one that is oversized, nests placeables deeply,
    /// refers in a cycle or expands without bound, holds markup or hides text with bidi or
    /// invisible characters refuses the whole package when it is read, before it goes anywhere.
    #[test]
    fn hostile_catalogues_refuse_the_package() {
        let manifest = format!("{MANIFEST}\n[catalogues]\nfr = \"locales/fr.ftl\"\n");
        let with_catalogue = |source: &str| -> Result<Package> {
            let entries = [
                Raw {
                    path: MANIFEST_FILE.as_bytes(),
                    kind: tar::EntryType::Regular,
                    data: manifest.as_bytes(),
                    size: None,
                    link: None,
                },
                raw(COMPONENT_FILE, b"\0asm"),
                Raw {
                    path: b"assets/locales/fr.ftl",
                    kind: tar::EntryType::Regular,
                    data: source.as_bytes(),
                    size: None,
                    link: None,
                },
            ];
            Package::from_archive(&craft(&entries))
        };
        let clean = with_catalogue("pkg-demo-hello = Bonjour\n").expect("a clean catalogue");
        assert_eq!(clean.catalogues().expect("checked").len(), 1);
        let mut bomb = format!("pkg-demo-l0 = {}\n", "x".repeat(100));
        for level in 1..=12 {
            bomb.push_str(&format!(
                "pkg-demo-l{level} = {{ pkg-demo-l{} }}{{ pkg-demo-l{} }}\n",
                level - 1,
                level - 1
            ));
        }
        for (what, source) in [
            // Over the size limit in entries each within every other limit.
            (
                "oversized",
                (0..=corlith_i18n::Limits::PACKAGE.max_bytes / 1900)
                    .map(|index| format!("pkg-demo-a{index} = {}\n", "x".repeat(1900)))
                    .collect(),
            ),
            (
                "deep",
                format!("pkg-demo-a = {}x{}\n", "{".repeat(64), "}".repeat(64)),
            ),
            (
                "cycle",
                "pkg-demo-a = { pkg-demo-b }\npkg-demo-b = { pkg-demo-a }\n".to_owned(),
            ),
            ("expansion", bomb),
            (
                "markup",
                "pkg-demo-a = <img src=x onerror=alert(1)>\n".to_owned(),
            ),
            ("bidi", "pkg-demo-a = invoice\u{202e}fdp.exe\n".to_owned()),
            ("invisible", "pkg-demo-a = pay\u{200b}pal\n".to_owned()),
        ] {
            let error = with_catalogue(&source).expect_err(what);
            assert!(
                error.to_string().contains("locales/fr.ftl"),
                "{what}: {error}"
            );
        }
    }

    #[test]
    fn rejects_malformed_signature_files() {
        let mut entries = base();
        entries.push(raw(SIGNATURE_FILE, b"{not json"));
        assert_rejected(entries, "plugin.sig");
    }

    #[test]
    fn accepts_a_minimal_crafted_archive() {
        let mut entries = base();
        entries.push(Raw {
            kind: tar::EntryType::Directory,
            ..raw("assets/", b"")
        });
        entries.push(raw("assets/img/logo.png", b"png"));
        let package = Package::from_archive(&craft(&entries)).expect("valid");
        assert_eq!(package.assets().len(), 1);
    }

    #[test]
    fn archive_safety_matrix() {
        let cases: Vec<(Raw<'static>, &str)> = vec![
            (raw("/etc/passwd", b"x"), "absolute"),
            (raw("/plugin.toml", b"x"), "absolute"),
            (raw("../plugin.toml", b"x"), ".."),
            (raw("assets/../../evil", b"x"), ".."),
            (raw("assets/./x", b"x"), "`.` segment"),
            (raw("assets//x", b"x"), "empty"),
            (raw("assets\\..\\evil", b"x"), "forbidden character"),
            (raw("C:/evil", b"x"), "forbidden character"),
            (raw("assets/a:stream", b"x"), "forbidden character"),
            (raw("assets/.hidden", b"x"), "hidden"),
            (raw("assets/trailing.", b"x"), "trailing"),
            (raw("assets/CON", b"x"), "reserved"),
            (raw("assets/nul.txt", b"x"), "reserved"),
            (raw("assets/com1", b"x"), "reserved"),
            (raw("assets/caf\u{e9}", b"x"), "names may only"),
            (raw("assets/a\nb", b"x"), "forbidden character"),
            (raw("README.md", b"x"), "unexpected top-level"),
            (raw("src/lib.rs", b"x"), "unexpected top-level"),
            (raw("assets/a/b/c/d/e/f/g/h", b"x"), "nested too deeply"),
            (
                Raw {
                    kind: tar::EntryType::Symlink,
                    link: Some(b"/etc/passwd"),
                    ..raw("assets/link", b"")
                },
                "only regular files",
            ),
            (
                Raw {
                    kind: tar::EntryType::Link,
                    link: Some(b"plugin.toml"),
                    ..raw("assets/hard", b"")
                },
                "only regular files",
            ),
            (
                Raw {
                    kind: tar::EntryType::Char,
                    ..raw("assets/tty", b"")
                },
                "only regular files",
            ),
            (
                Raw {
                    kind: tar::EntryType::Block,
                    ..raw("assets/disk", b"")
                },
                "only regular files",
            ),
            (
                Raw {
                    kind: tar::EntryType::Fifo,
                    ..raw("assets/pipe", b"")
                },
                "only regular files",
            ),
            (
                Raw {
                    kind: tar::EntryType::Directory,
                    ..raw("src/", b"")
                },
                "unexpected",
            ),
        ];
        for (entry, needle) in cases {
            let shown = String::from_utf8_lossy(entry.path).into_owned();
            let mut entries = base();
            entries.push(entry);
            let error = Package::from_archive(&craft(&entries))
                .expect_err(&format!("{shown:?} must be rejected"));
            assert!(
                error.to_string().contains(needle),
                "{shown:?}: {error} does not mention {needle:?}"
            );
        }
    }

    #[test]
    fn rejects_gnu_long_name_traversal() {
        // A GNU long-name record carrying `../`: the tar crate applies it to the next
        // entry's path, which must then be rejected like any other traversal.
        let long = b"assets/../../../../tmp/evil-with-a-long-name-to-force-the-extension";
        let entries = vec![
            raw(MANIFEST_FILE, MANIFEST.as_bytes()),
            raw(COMPONENT_FILE, b"\0asm"),
            Raw {
                kind: tar::EntryType::GNULongName,
                data: long,
                ..raw("././@LongLink", b"")
            },
            raw("assets/innocent", b"x"),
        ];
        assert_rejected(entries, "..");
    }

    #[test]
    fn rejects_duplicates_and_missing_files() {
        let mut entries = base();
        entries.push(raw(COMPONENT_FILE, b"\0asm2"));
        assert_rejected(entries, "duplicate");

        let mut entries = base();
        entries.push(raw("assets/Logo.png", b"1"));
        entries.push(raw("assets/logo.png", b"2"));
        assert_rejected(entries, "duplicate");

        // Found by the archive property test: a file that is also a directory used to be
        // accepted and only failed when written. Both orders, and across letter case.
        for (first, second) in [
            ("assets/a", "assets/a/b"),
            ("assets/x/y/z", "assets/x"),
            ("assets/Docs", "assets/docs/readme"),
        ] {
            let mut entries = base();
            entries.push(raw(first, b"1"));
            entries.push(raw(second, b"2"));
            assert_rejected(entries, "both a file and a directory");
        }

        assert_rejected(
            vec![raw(MANIFEST_FILE, MANIFEST.as_bytes())],
            "missing plugin.wasm",
        );
        assert_rejected(vec![raw(COMPONENT_FILE, b"\0asm")], "missing plugin.toml");
        assert!(Package::from_archive(b"definitely not gzip").is_err());
        assert!(Package::from_archive(&gzip(b"not a tar")).is_err());
    }

    #[test]
    fn enforces_entry_size_and_bomb_limits() {
        let limits = ArchiveLimits {
            max_compressed_bytes: 64 * 1024,
            max_entries: 4,
            max_file_bytes: 1024,
            max_total_bytes: 2048,
            ..ArchiveLimits::default()
        };
        let parse = |entries: Vec<Raw<'_>>| Package::from_archive_with(&craft(&entries), &limits);

        // Too many entries.
        let mut entries = base();
        entries.extend([
            raw("assets/a", b"1"),
            raw("assets/b", b"2"),
            raw("assets/c", b"3"),
        ]);
        assert!(
            parse(entries)
                .expect_err("count")
                .to_string()
                .contains("entries")
        );

        // A single oversized file.
        static BIG: [u8; 1025] = [7; 1025];
        let mut entries = base();
        entries.push(raw("assets/big", &BIG));
        assert!(
            parse(entries)
                .expect_err("file")
                .to_string()
                .contains("exceeds 1024")
        );

        // Several files that together exceed the total.
        static MID: [u8; 1000] = [7; 1000];
        let mut entries = base();
        entries.extend([raw("assets/a", &MID), raw("assets/b", &MID)]);
        assert!(
            parse(entries)
                .expect_err("total")
                .to_string()
                .contains("exceed 2048")
        );

        // A header claiming an enormous size is refused before any data is read.
        let mut entries = base();
        entries.push(Raw {
            size: Some(1 << 40),
            ..raw("assets/huge", b"")
        });
        assert!(parse(entries).is_err());

        // A decompression bomb: 8 MiB of zeros compresses to a few KiB but is refused.
        let mut tar = tar::Builder::new(Vec::new());
        let zeros = vec![0u8; 8 * 1024 * 1024];
        for (name, data) in [
            (MANIFEST_FILE, MANIFEST.as_bytes()),
            (COMPONENT_FILE, zeros.as_slice()),
        ] {
            let mut header = tar::Header::new_ustar();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            tar.append_data(&mut header, name, data).expect("append");
        }
        let bomb = gzip(&tar.into_inner().expect("tar"));
        assert!(bomb.len() < 64 * 1024, "bomb is {} bytes", bomb.len());
        assert!(Package::from_archive_with(&bomb, &limits).is_err());

        // And the compressed size itself is capped.
        let oversized = vec![0u8; limits.max_compressed_bytes + 1];
        assert!(
            Package::from_archive_with(&oversized, &limits)
                .expect_err("compressed")
                .to_string()
                .contains("package exceeds")
        );
    }

    #[test]
    fn reserved_names() {
        for name in [
            "con",
            "CON.txt",
            "aux",
            "nul.tar.gz",
            "com1",
            "LPT9.log",
            "conin$",
        ] {
            assert!(is_windows_reserved(name), "{name}");
        }
        for name in [
            "console",
            "com",
            "com10",
            "lpt",
            "auxiliary.txt",
            "logo.png",
        ] {
            assert!(!is_windows_reserved(name), "{name}");
        }
    }

    /// Property tests: generated hostile archives and mutated signed packages.
    mod properties {
        use proptest::prelude::*;

        use super::*;

        /// Path pieces an attacker would try, plus ordinary ones.
        fn segment() -> impl Strategy<Value = String> {
            prop_oneof![
                4 => "[a-z0-9_-]{1,8}(\\.[a-z]{1,3})?",
                1 => Just("..".to_owned()),
                1 => Just(".".to_owned()),
                1 => Just(String::new()),
                1 => Just("C:".to_owned()),
                1 => Just("con".to_owned()),
                1 => Just("NUL.txt".to_owned()),
                1 => Just(".hidden".to_owned()),
                1 => Just("a\\..\\b".to_owned()),
                1 => Just("trailing.".to_owned()),
                1 => Just("caf\u{e9}".to_owned()),
                1 => Just("x\u{0}y".to_owned()),
                1 => Just("%2e%2e".to_owned()),
            ]
        }

        fn path() -> impl Strategy<Value = String> {
            (
                prop_oneof![
                    Just(""),
                    Just("/"),
                    Just("assets/"),
                    Just("assets/"),
                    Just("./"),
                    Just("../"),
                ],
                prop::collection::vec(segment(), 1..5),
                prop::bool::ANY,
            )
                .prop_map(|(prefix, segments, slash)| {
                    let mut path = format!("{prefix}{}", segments.join("/"));
                    if slash {
                        path.push('/');
                    }
                    path
                })
        }

        fn kind() -> impl Strategy<Value = tar::EntryType> {
            prop_oneof![
                8 => Just(tar::EntryType::Regular),
                2 => Just(tar::EntryType::Directory),
                1 => Just(tar::EntryType::Symlink),
                1 => Just(tar::EntryType::Link),
                1 => Just(tar::EntryType::Char),
                1 => Just(tar::EntryType::Block),
                1 => Just(tar::EntryType::Fifo),
                1 => Just(tar::EntryType::GNULongName),
                1 => Just(tar::EntryType::XHeader),
            ]
        }

        #[derive(Debug, Clone)]
        struct Generated {
            path: String,
            kind: tar::EntryType,
            data: Vec<u8>,
            declared: Option<u64>,
            link: Option<String>,
        }

        /// Either a plausible asset (so accepted packages are generated too) or anything.
        fn entry() -> impl Strategy<Value = Generated> {
            let plausible = (
                "assets(/[a-z0-9_-]{1,8}){1,2}(\\.[a-z]{1,3})?",
                prop::collection::vec(any::<u8>(), 0..150),
            )
                .prop_map(|(path, data)| Generated {
                    path,
                    kind: tar::EntryType::Regular,
                    data,
                    declared: None,
                    link: None,
                });
            let hostile = (
                path(),
                kind(),
                prop::collection::vec(any::<u8>(), 0..300),
                prop::option::weighted(0.1, 0u64..5_000),
                prop::option::weighted(0.2, path()),
            )
                .prop_map(|(path, kind, data, declared, link)| Generated {
                    path,
                    kind,
                    data,
                    declared,
                    link,
                });
            prop_oneof![plausible, hostile]
        }

        fn tight() -> ArchiveLimits {
            ArchiveLimits {
                max_compressed_bytes: 64 * 1024,
                max_entries: 6,
                max_file_bytes: 200,
                max_total_bytes: 600,
                max_path_bytes: 60,
                max_depth: 3,
            }
        }

        fn archive(entries: &[Generated], with_base: bool) -> Vec<u8> {
            let mut raws: Vec<Raw<'_>> = if with_base { base() } else { Vec::new() };
            for entry in entries {
                let path = entry.path.as_bytes();
                if path.is_empty() || path.len() > 100 {
                    continue;
                }
                raws.push(Raw {
                    path,
                    kind: entry.kind,
                    data: &entry.data,
                    size: entry.declared,
                    link: entry
                        .link
                        .as_deref()
                        .map(str::as_bytes)
                        .filter(|link| link.len() <= 100),
                });
            }
            craft(&raws)
        }

        /// Every file under `dir` (recursively), as paths relative to it.
        fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
            let mut found = Vec::new();
            let mut stack = vec![dir.to_path_buf()];
            while let Some(current) = stack.pop() {
                for entry in std::fs::read_dir(&current).expect("readable") {
                    let entry = entry.expect("entry");
                    let kind = entry.file_type().expect("type");
                    assert!(!kind.is_symlink(), "a link was created: {:?}", entry.path());
                    if kind.is_dir() {
                        stack.push(entry.path());
                    } else {
                        found.push(entry.path());
                    }
                }
            }
            found
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(200))]

            /// Nothing is ever written outside the destination and the limits always hold,
            /// whatever the archive contains.
            #[test]
            fn hostile_archives_never_escape_or_exceed_limits(
                entries in prop::collection::vec(entry(), 0..8),
                with_base in prop::bool::weighted(0.8),
            ) {
                let limits = tight();
                let bytes = archive(&entries, with_base);
                let Ok(package) = Package::from_archive_with(&bytes, &limits) else {
                    return Ok(());
                };
                let mut total = package.manifest_bytes.len() + package.component.len();
                prop_assert!(package.assets.len() + 2 <= limits.max_entries);
                for (asset, data) in &package.assets {
                    total += data.len();
                    prop_assert!(data.len() as u64 <= limits.max_file_bytes);
                    let full = format!("{ASSETS_DIR}/{asset}");
                    prop_assert!(full.len() <= limits.max_path_bytes);
                    prop_assert!(full.split('/').count() <= limits.max_depth);
                    for segment in asset.split('/') {
                        prop_assert!(!segment.is_empty() && !segment.starts_with('.'));
                        prop_assert!(segment
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')));
                        prop_assert!(!is_windows_reserved(segment));
                    }
                }
                prop_assert!(total as u64 <= limits.max_total_bytes);

                let root = tempfile::tempdir().expect("tempdir");
                let destination = root.path().join("dest");
                std::fs::create_dir(&destination).expect("mkdir");
                package.write_to(&destination).expect("writes");
                let canonical = destination.canonicalize().expect("canonical");
                for file in walk(&destination) {
                    let resolved = file.canonicalize().expect("canonical");
                    prop_assert!(resolved.starts_with(&canonical), "{resolved:?} escaped");
                }
                let siblings: Vec<_> = std::fs::read_dir(root.path())
                    .expect("root")
                    .map(|entry| entry.expect("entry").file_name())
                    .collect();
                prop_assert_eq!(siblings, vec![std::ffi::OsString::from("dest")]);
            }

            /// Any change to the manifest, component, assets or signature bytes of a signed
            /// package makes its signature invalid.
            #[test]
            fn any_mutation_invalidates_the_signature(
                component in prop::collection::vec(any::<u8>(), 1..256),
                assets in prop::collection::btree_map("[a-z]{1,6}(/[a-z]{1,6})?", prop::collection::vec(any::<u8>(), 0..64), 0..4),
                target in 0usize..8,
                position in any::<prop::sample::Index>(),
                flip in 1u8..=255,
            ) {
                let mut package = Package::new(MANIFEST.as_bytes().to_vec(), component).expect("valid");
                package.assets = assets;
                let (key, public) = generate_keypair();
                package.sign(&key);
                let trusted = vec![public.clone()];
                prop_assert!(package.verify(&trusted).is_trusted());

                let mut mutated = package.clone();
                let flip_in = |bytes: &mut Vec<u8>| {
                    let index = position.index(bytes.len());
                    bytes[index] ^= flip;
                };
                let signature = mutated.signature.as_mut().expect("signed");
                match target {
                    0 => flip_in(&mut mutated.manifest_bytes),
                    1 => flip_in(&mut mutated.component),
                    2 => mutated.component.push(flip),
                    3 => match mutated.assets.values_mut().next() {
                        Some(data) if !data.is_empty() => flip_in(data),
                        Some(data) => data.push(flip),
                        None => { mutated.assets.insert("added".into(), vec![flip]); }
                    },
                    4 => match mutated.assets.keys().next().cloned() {
                        Some(name) => {
                            let data = mutated.assets.remove(&name).expect("present");
                            if flip % 2 == 0 {
                                mutated.assets.insert(format!("{name}x"), data);
                            }
                        }
                        None => { mutated.assets.insert("extra".into(), Vec::new()); }
                    },
                    5 => {
                        let mut bytes = signature.signature.clone().into_bytes();
                        flip_in(&mut bytes);
                        signature.signature = String::from_utf8_lossy(&bytes).into_owned();
                    }
                    6 => {
                        let mut bytes = signature.public_key.clone().into_bytes();
                        flip_in(&mut bytes);
                        signature.public_key = String::from_utf8_lossy(&bytes).into_owned();
                    }
                    _ => {
                        // Re-sign with another key but claim the trusted one.
                        let (other, _) = generate_keypair();
                        mutated.sign(&other);
                        mutated.signature.as_mut().expect("signed").public_key = public.clone();
                    }
                }
                // Hex is case-insensitive: a flip that only changes letter case is no change.
                let unchanged = mutated.manifest_bytes == package.manifest_bytes
                    && mutated.component == package.component
                    && mutated.assets == package.assets
                    && mutated.signature.as_ref().map(|s| (s.signature.to_ascii_lowercase(), s.public_key.to_ascii_lowercase()))
                        == package.signature.as_ref().map(|s| (s.signature.clone(), s.public_key.clone()));
                if !unchanged {
                    let verdict = mutated.verify(&trusted);
                    prop_assert!(
                        matches!(verdict, Verification::Invalid { .. }),
                        "target {}: {:?}", target, verdict
                    );
                }
            }

            /// Flipping any byte of a signed archive either breaks parsing, breaks the
            /// signature, or changes nothing that is signed.
            #[test]
            fn corrupted_archives_never_verify_with_different_contents(
                position in any::<prop::sample::Index>(),
                flip in 1u8..=255,
            ) {
                let (key, public) = generate_keypair();
                let mut original = package();
                original.sign(&key);
                let mut bytes = original.to_archive().expect("packs");
                let index = position.index(bytes.len());
                bytes[index] ^= flip;
                if let Ok(parsed) = Package::from_archive(&bytes)
                    && parsed.verify(std::slice::from_ref(&public)).is_trusted()
                {
                    prop_assert_eq!(&parsed.manifest_bytes, &original.manifest_bytes);
                    prop_assert_eq!(&parsed.component, &original.component);
                    prop_assert_eq!(&parsed.assets, &original.assets);
                }
            }
        }

        /// The archive property above is only meaningful if the generator also produces
        /// archives that are accepted (and written); make sure it does.
        #[test]
        fn the_archive_generator_reaches_accepted_packages() {
            use proptest::strategy::ValueTree;
            let mut runner = proptest::test_runner::TestRunner::deterministic();
            let strategy = prop::collection::vec(entry(), 0..8);
            let mut accepted = 0;
            let mut with_assets = 0;
            for _ in 0..400 {
                let entries = strategy.new_tree(&mut runner).expect("tree").current();
                if let Ok(package) = Package::from_archive_with(&archive(&entries, true), &tight())
                {
                    accepted += 1;
                    with_assets += usize::from(!package.assets.is_empty());
                }
            }
            assert!(accepted >= 40, "only {accepted} of 400 accepted");
            assert!(with_assets >= 20, "only {with_assets} with assets");
        }
    }
}
