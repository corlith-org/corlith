//! `plugin catalogue|search|outdated|update|keygen|pack|verify|install|enable|disable|uninstall|list|versions|activate|rollback`.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use corlith_core::{Error, Identifier, Result};
use corlith_kernel::AppContext;
use corlith_kernel::governance::{Actor, plugins};
use corlith_kernel::plugins::{RemovalConfirmation, TrustState, key_fingerprint, parse_version};
use corlith_plugin::package::{
    ASSETS_DIR, COMPONENT_FILE, MANIFEST_FILE, RotationStatement, signing_key_from_hex,
};
use corlith_plugin::{
    Capability, InstallPolicy, InstalledPlugin, Package, PluginStatus, RecoveryDecision,
    Verification, generate_keypair, pack as pack_dir, verify as verify_package,
};

use crate::{Environment, Io, LedgerKeyCommand, PluginCommand, boxed};

mod browse;

use corlith_kernel::tools::OperatorKey;

/// Secret key file written by `keygen` (hex; keep it private).
pub const SECRET_KEY_FILE: &str = "signing.key";
/// Public key file written by `keygen` (hex).
pub const PUBLIC_KEY_FILE: &str = "signing.pub";
/// Environment file trusting the public key (`CORLITH_PLUGINS__TRUSTED_KEYS`), for
/// `docker compose --env-file` / `env_file:`.
pub const TRUST_ENV_FILE: &str = "trusted-keys.env";

/// Running servers compare the stored plugin state revision with their own before every
/// plugin operation and request, and every few seconds otherwise.
pub const SERVER_NOTE: &str = "Running servers pick this up within a few seconds.";

pub async fn run(
    command: PluginCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    match command {
        PluginCommand::Keygen { out, keep_existing } => keygen(&out, keep_existing, io),
        PluginCommand::LedgerAdopt { accept, reject } => {
            boxed(|| async move {
                ledger_adopt(env.setup().await?.context(), accept, reject, io, operator).await
            })
            .await
        }
        PluginCommand::LedgerKey(LedgerKeyCommand::Generate { file: false }) => {
            ledger_key_generate(io)
        }
        PluginCommand::LedgerKey(LedgerKeyCommand::Generate { file: true }) => {
            ledger_key_replace(env, io)
        }
        PluginCommand::Pack {
            src,
            out,
            key,
            component,
            sbom,
            rotation,
            published_at,
        } => pack(
            &src,
            &out,
            &PackOptions {
                key: key.as_deref(),
                component: component.as_deref(),
                sbom: sbom.as_deref(),
                rotation: rotation.as_deref(),
                published_at: published_at
                    .as_deref()
                    .map(parse_published_at)
                    .transpose()?,
            },
            io,
        ),
        PluginCommand::Verify { file, trusted_keys } => verify(env, &file, &trusted_keys, io),
        PluginCommand::Catalogue(command) => crate::catalogue::run(command, io),
        PluginCommand::Search { words, look } => {
            boxed(|| async move {
                browse::search(env.setup().await?.context(), &words, look, io, operator).await
            })
            .await
        }
        PluginCommand::Outdated { look } => {
            boxed(|| async move {
                browse::outdated(env.setup().await?.context(), look, io, operator).await
            })
            .await
        }
        PluginCommand::Update { id } => {
            boxed(|| async move {
                let id = plugin_id(&id)?;
                browse::update(env.setup().await?.context(), &id, io, operator).await
            })
            .await
        }
        PluginCommand::Install { what } => {
            boxed(|| async move {
                let setup = env.setup().await?;
                // No file of a package can be named like an id: it ends in `.tar.gz`.
                match Identifier::new(what.as_str()) {
                    Ok(id) => browse::install(setup.context(), &id, io, operator).await,
                    Err(_) => install(setup.context(), Path::new(&what), io, operator).await,
                }
            })
            .await
        }
        PluginCommand::Enable {
            id,
            grants,
            grant_all_requested,
            reviewed,
            accept_removed,
        } => {
            boxed(|| async move {
                let setup = env.setup().await?;
                let grants = if grant_all_requested {
                    None
                } else {
                    Some(grants)
                };
                enable(
                    setup.context(),
                    &id,
                    grants.as_deref(),
                    &reviewed,
                    &accept_removed,
                    io,
                    operator,
                )
                .await
            })
            .await
        }
        PluginCommand::Review { id, candidate } => {
            boxed(|| async move { review(env.setup().await?.context(), &id, candidate, io).await })
                .await
        }
        PluginCommand::Approve {
            id,
            version,
            grants,
            grant_all_requested,
            reviewed,
            accept_removed,
        } => {
            boxed(|| async move {
                let setup = env.setup().await?;
                let grants = if grant_all_requested {
                    None
                } else {
                    Some(grants)
                };
                approve(
                    setup.context(),
                    &id,
                    &version,
                    grants.as_deref(),
                    &reviewed,
                    &accept_removed,
                    io,
                    operator,
                )
                .await
            })
            .await
        }
        PluginCommand::Reject { id } => {
            boxed(|| async move { reject(env.setup().await?.context(), &id, io, operator).await })
                .await
        }
        PluginCommand::Disable {
            id,
            confirm,
            confirm_version,
            confirm_digest,
        } => {
            boxed(|| async move {
                let confirmation = confirmation(confirm, confirm_version, confirm_digest)?;
                disable(
                    env.setup().await?.context(),
                    &id,
                    confirmation.as_ref(),
                    io,
                    operator,
                )
                .await
            })
            .await
        }
        PluginCommand::Uninstall {
            id,
            confirm,
            confirm_version,
            confirm_digest,
        } => {
            boxed(|| async move {
                let confirmation = confirmation(confirm, confirm_version, confirm_digest)?;
                uninstall(
                    env.setup().await?.context(),
                    &id,
                    confirmation.as_ref(),
                    io,
                    operator,
                )
                .await
            })
            .await
        }
        PluginCommand::Recover {
            id,
            version,
            contents,
            accept_removed,
            reason,
        } => {
            boxed(|| async move {
                let setup = env.setup().await?;
                recover(
                    setup.context(),
                    &id,
                    &version,
                    &contents,
                    accept_removed,
                    &reason,
                    io,
                    operator,
                )
                .await
            })
            .await
        }
        PluginCommand::Keys => {
            boxed(|| async move { keys(env.setup().await?.context(), io).await }).await
        }
        PluginCommand::RevokeKey { key, reason } => {
            boxed(|| async move {
                revoke_key(env.setup().await?.context(), &key, &reason, io, operator).await
            })
            .await
        }
        PluginCommand::List => {
            boxed(|| async move { list(env.setup().await?.context(), io).await }).await
        }
        PluginCommand::Versions { id } => {
            boxed(|| async move { versions(env.setup().await?.context(), &id, io).await }).await
        }
        PluginCommand::Activate { id, version } => {
            boxed(|| async move {
                activate(
                    env.setup().await?.context(),
                    &id,
                    Some(&version),
                    io,
                    operator,
                )
                .await
            })
            .await
        }
        PluginCommand::Rollback { id } => {
            boxed(|| async move {
                activate(env.setup().await?.context(), &id, None, io, operator).await
            })
            .await
        }
    }
}

fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |error| Error::storage(format!("{}: {error}", path.display()))
}

fn plugin_id(id: &str) -> Result<Identifier> {
    Identifier::new(id).map_err(|_| Error::invalid("id", format!("`{id}` is not a plugin id")))
}

/// Write a new key pair into `dir`. An existing pair is never overwritten: it is an error,
/// or with `keep_existing` reused.
/// Print a new random publisher ledger key (32 random bytes, hex) for the operator to put in
/// the settings file. Nothing is stored or logged.
pub fn ledger_key_generate(io: &mut Io<'_>) -> Result<()> {
    let secret: [u8; 32] = rand::random();
    io.line(hex::encode(secret))?;
    io.line("Set it as plugins.ledger_key (or CORLITH_PLUGINS__LEDGER_KEY) in the settings, outside the database.")
}

/// Put a new ledger key where the site keeps its own, in place of a lost one.
fn ledger_key_replace(env: &Environment, io: &mut Io<'_>) -> Result<()> {
    if env.settings.plugins.ledger_key.is_some() {
        return Err(Error::conflict(
            "plugins.ledger_key is set in the settings and goes before the file: change it there",
        ));
    }
    let file = corlith_kernel::plugins::replace_lost_ledger_key(&env.settings.plugins.dir)?;
    io.line(format!("Made a new ledger key in {}", file.display()))?;
    io.line("Back it up apart from the database, then restart the server.")?;
    io.line(
        "Then run corlith plugin ledger-adopt and decide on each entry; until that the plugins are held.",
    )
}

pub fn keygen(dir: &Path, keep_existing: bool, io: &mut Io<'_>) -> Result<()> {
    let secret = dir.join(SECRET_KEY_FILE);
    let public = dir.join(PUBLIC_KEY_FILE);
    if secret.exists() || public.exists() {
        if !keep_existing {
            return Err(Error::conflict(format!(
                "{} already holds a key pair; refusing to overwrite it",
                dir.display()
            )));
        }
        let key = signing_key_from_hex(&fs::read_to_string(&secret).map_err(io_error(&secret))?)?;
        let public_hex = hex_key(&key.verifying_key().to_bytes());
        io.line(format!(
            "Keeping the existing key pair in {}",
            dir.display()
        ))?;
        return io.line(format!("Public key: {public_hex}"));
    }
    fs::create_dir_all(dir).map_err(io_error(dir))?;
    let (key, public_hex) = generate_keypair();
    write_new(&secret, hex_key(&key.to_bytes()).as_bytes(), true)?;
    write_new(&public, format!("{public_hex}\n").as_bytes(), false)?;
    let trust = dir.join(TRUST_ENV_FILE);
    write_new(
        &trust,
        format!("CORLITH_PLUGINS__TRUSTED_KEYS=[\"{public_hex}\"]\n").as_bytes(),
        false,
    )?;
    io.line(format!(
        "Secret key: {} (keep it private)",
        secret.display()
    ))?;
    io.line(format!("Public key: {public_hex}"))?;
    io.line(format!(
        "Trust it with plugins.trusted_keys, e.g. the environment file {}",
        trust.display()
    ))
}

fn hex_key(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The current Unix time in seconds.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// `--published-at`: an RFC 3339 time (not before 1970).
fn parse_published_at(text: &str) -> Result<u64> {
    let at = chrono::DateTime::parse_from_rfc3339(text.trim()).map_err(|error| {
        Error::invalid(
            "published_at",
            format!("`{text}` is not an RFC 3339 time ({error})"),
        )
    })?;
    u64::try_from(at.timestamp())
        .map_err(|_| Error::invalid("published_at", "must not be before 1970"))
}

/// A publication time (Unix seconds) as RFC 3339, or why there is none.
fn describe_published(published: Option<u64>) -> String {
    published
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map_or_else(
            || "unknown (the signature carries no publication time)".to_owned(),
            |at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        )
}

/// Create `path`, failing if it exists; `private` files are readable by the owner only.
fn write_new(path: &Path, data: &[u8], private: bool) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut file = options.open(path).map_err(io_error(path))?;
    file.write_all(data).map_err(io_error(path))
}

/// What `plugin pack` adds to the directory's contents.
#[derive(Debug, Default, Clone, Copy)]
pub struct PackOptions<'a> {
    /// Secret key file; the package is signed when given.
    pub key: Option<&'a Path>,
    /// Packed as `plugin.wasm` instead of `<src>/plugin.wasm`.
    pub component: Option<&'a Path>,
    /// A CycloneDX JSON SBOM, packed as `sbom.cdx.json`.
    pub sbom: Option<&'a Path>,
    /// The previous signing key's secret key file: a rotation statement handing the plugin
    /// over to `key` is packed as `plugin.rotation`.
    pub rotation: Option<&'a Path>,
    /// When the release was published (Unix seconds), signed into the package (signature
    /// version 3); `None`: now. Only a signed package carries one.
    pub published_at: Option<u64>,
}

/// Pack `src` into `out` (see [`PackOptions`]). With a component, the source directory only
/// needs `plugin.toml` and optional `assets/`. Every input is read and checked before
/// anything is written.
pub fn pack(src: &Path, out: &Path, options: &PackOptions<'_>, io: &mut Io<'_>) -> Result<()> {
    let read_key = |path: &Path| {
        fs::read_to_string(path)
            .map_err(io_error(path))
            .and_then(|hex| signing_key_from_hex(&hex))
    };
    let key = options.key.map(read_key).transpose()?;
    let previous = options.rotation.map(read_key).transpose()?;
    let sbom = options
        .sbom
        .map(|path| fs::read(path).map_err(io_error(path)))
        .transpose()?;
    let mut bytes = match options.component {
        None => pack_dir(src)?,
        Some(component) => {
            let staging = tempfile::tempdir().map_err(Error::storage)?;
            stage(src, component, staging.path())?;
            pack_dir(staging.path())?
        }
    };
    if sbom.is_some() || previous.is_some() {
        let mut package = Package::from_archive(&bytes)?;
        if let Some(sbom) = sbom {
            package.set_sbom(Some(sbom))?;
        }
        if let (Some(previous), Some(key)) = (&previous, &key) {
            let next = hex::encode(key.verifying_key().to_bytes());
            if previous.verifying_key() == key.verifying_key() {
                return Err(Error::invalid(
                    "rotation",
                    "the previous key is the signing key; nothing to hand over",
                ));
            }
            package.set_rotation(Some(RotationStatement::sign(
                previous,
                &package.manifest.id,
                &next,
            )));
        }
        bytes = package.to_archive()?;
    }
    if let Some(key) = &key {
        let mut package = Package::from_archive(&bytes)?;
        package.sign_published(key, options.published_at.unwrap_or_else(now));
        bytes = package.to_archive()?;
    }
    if let Some(parent) = out.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(io_error(parent))?;
    }
    fs::write(out, &bytes).map_err(io_error(out))?;
    let (package, verification) = verify_package(&bytes, &[])?;
    let signed = match verification {
        Verification::UntrustedKey { key } | Verification::Trusted { key } => {
            format!(
                "signed by {key}, published {}",
                describe_published(package.published_at())
            )
        }
        _ => "unsigned".to_owned(),
    };
    io.line(format!(
        "Packed {} {} into {} ({signed})",
        package.manifest.id,
        package.manifest.version,
        out.display()
    ))
}

/// Lay out a package directory in `staging`: `plugin.toml` and `assets/` from `src`,
/// `component` as `plugin.wasm`. Only regular files and directories are copied.
fn stage(src: &Path, component: &Path, staging: &Path) -> Result<()> {
    let copy = |from: &Path, to: &Path| -> Result<()> {
        fs::copy(from, to).map(drop).map_err(io_error(from))
    };
    copy(&src.join(MANIFEST_FILE), &staging.join(MANIFEST_FILE))?;
    copy(component, &staging.join(COMPONENT_FILE))?;
    let assets = src.join(ASSETS_DIR);
    if fs::symlink_metadata(&assets).is_ok_and(|meta| meta.is_dir()) {
        let mut stack: Vec<(PathBuf, PathBuf)> = vec![(assets, staging.join(ASSETS_DIR))];
        while let Some((from, to)) = stack.pop() {
            fs::create_dir_all(&to).map_err(io_error(&to))?;
            for entry in fs::read_dir(&from).map_err(io_error(&from))? {
                let entry = entry.map_err(io_error(&from))?;
                let kind = entry.file_type().map_err(io_error(&entry.path()))?;
                let target = to.join(entry.file_name());
                if kind.is_dir() {
                    stack.push((entry.path(), target));
                } else if kind.is_file() {
                    copy(&entry.path(), &target)?;
                } else {
                    return Err(Error::invalid(
                        "assets",
                        format!("{} is not a regular file", entry.path().display()),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Describe a package and check it against this site's trust policy (plus `extra_keys`).
pub fn verify(
    env: &Environment,
    file: &Path,
    extra_keys: &[String],
    io: &mut Io<'_>,
) -> Result<()> {
    let bytes = fs::read(file).map_err(io_error(file))?;
    let mut policy = InstallPolicy::from_settings(&env.settings.plugins);
    for key in extra_keys {
        policy.trusted_keys.push(match key.strip_prefix('@') {
            Some(file) => {
                let file = Path::new(file);
                fs::read_to_string(file)
                    .map_err(io_error(file))?
                    .trim()
                    .to_owned()
            }
            None => key.clone(),
        });
    }
    let (package, verification) = verify_package(&bytes, &policy.trusted_keys)?;
    let manifest = &package.manifest;
    io.line(format!(
        "{} {} ({})",
        manifest.id, manifest.version, manifest.name
    ))?;
    let requested: Vec<String> = manifest
        .requested()
        .iter()
        .map(ToString::to_string)
        .collect();
    io.line(format!(
        "Requested capabilities: {}",
        if requested.is_empty() {
            "none".to_owned()
        } else {
            requested.join(", ")
        }
    ))?;
    io.line(format!(
        "Signature: {}",
        describe_verification(&verification)
    ))?;
    io.line(format!(
        "Published: {}",
        describe_published(package.published_at())
    ))?;
    manifest.check_personal()?;
    policy.check(&manifest.id, &verification)?;
    io.line("Accepted by this site's trust policy.")
}

fn describe_verification(verification: &Verification) -> String {
    match verification {
        Verification::Trusted { key } => format!("valid, trusted key {key}"),
        Verification::UntrustedKey { key } => format!("valid, but key {key} is not trusted"),
        Verification::Unsigned => "none (unsigned)".to_owned(),
        Verification::Invalid { reason } => format!("INVALID: {reason}"),
    }
}

fn describe_status(status: PluginStatus) -> &'static str {
    match status {
        PluginStatus::Disabled => "disabled",
        PluginStatus::Enabled => "enabled",
        PluginStatus::NeedsReview => "needs review",
    }
}

fn join(capabilities: &BTreeSet<Capability>) -> String {
    if capabilities.is_empty() {
        return "none".to_owned();
    }
    capabilities
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

pub async fn install(
    ctx: &AppContext,
    file: &Path,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let bytes = fs::read(file).map_err(io_error(file))?;
    let installed = plugins::install(ctx, &Actor::operator(operator), &bytes).await?;
    say_installed(ctx, &installed, io).await
}

/// What became of a package that was brought in, and what it asks for.
async fn say_installed(
    ctx: &AppContext,
    installed: &InstalledPlugin,
    io: &mut Io<'_>,
) -> Result<()> {
    let requested = installed.manifest.requested();
    if installed.staged {
        io.line(format!(
            "Staged {} {} for review beside the running version, which keeps running",
            installed.id, installed.version
        ))?;
    } else {
        io.line(format!(
            "Installed {} {} ({})",
            installed.id,
            installed.version,
            describe_status(installed.status)
        ))?;
    }
    io.line(format!("Requested capabilities: {}", join(&requested)))?;
    print_review(ctx, &installed.id, installed.staged, io).await?;
    io.line(SERVER_NOTE)
}

/// `plugin review`: everything the consent screen shows, and the enable (or, for a staged
/// `candidate`, approve) command bound to this package and signer.
pub async fn review(ctx: &AppContext, id: &str, candidate: bool, io: &mut Io<'_>) -> Result<()> {
    print_review(ctx, &plugin_id(id)?, candidate, io).await
}

async fn print_review(
    ctx: &AppContext,
    id: &Identifier,
    candidate: bool,
    io: &mut Io<'_>,
) -> Result<()> {
    let review = if candidate {
        ctx.plugins.review_candidate(id).await?
    } else {
        ctx.plugins.review(id).await?
    };
    io.line(format!(
        "Review of {} {} ({}){}",
        review.id,
        review.version,
        review.name,
        if candidate {
            ", staged for review beside the running version"
        } else {
            ""
        }
    ))?;
    for reason in &review.reasons {
        io.line(format!("  needs review: {reason}"))?;
    }
    io.line(format!(
        "  signature: {}",
        describe_verification(&review.verification)
    ))?;
    if let Some(change) = &review.publisher_change {
        let show = |key: &Option<String>| {
            key.as_deref()
                .map_or_else(|| "unsigned".to_owned(), key_fingerprint)
        };
        io.line(format!(
            "  WARNING: the publisher key changed from {} to {}; nothing was inherited",
            show(&change.previous),
            show(&change.current)
        ))?;
    }
    for capability in &review.capabilities {
        io.line(format!(
            "  capability {}{}: {}",
            capability.capability,
            if capability.sensitive {
                " (sensitive)"
            } else {
                ""
            },
            capability.description
        ))?;
    }
    for hook in &review.hooks {
        io.line(format!("  hook {}: {}", hook.name, hook.description))?;
        if let Some(problem) = &hook.problem {
            io.line(format!("    refused: {problem}"))?;
        }
    }
    for route in &review.routes {
        let who = if route.webhook {
            "webhook, anyone".to_owned()
        } else if route.permission.is_empty() {
            "anyone".to_owned()
        } else {
            format!("permission {}", route.permission)
        };
        io.line(format!(
            "  route {} /plugins/{}/{} ({who})",
            route.method, review.id, route.path
        ))?;
    }
    for declaration in &review.declarations {
        io.line(format!("  declares: {}", declaration.current()))?;
    }
    for permission in &review.permissions {
        io.line(format!(
            "  permission {}{}: {}",
            permission.id,
            if permission.restricted {
                " (restricted)"
            } else {
                ""
            },
            permission.title
        ))?;
    }
    if !candidate {
        let manifest = installed(ctx, id).await?.manifest;
        for (name, field) in manifest.config.iter().filter(|(_, field)| field.required) {
            io.line(format!("  required setting {name}: {}", field.title))?;
        }
        io.line(format!(
            "  SBOM: {}",
            match ctx.plugins.sbom(id).await? {
                Some(sbom) => format!("{} components", sbom.components.len()),
                None => "none".to_owned(),
            }
        ))?;
    }
    for notice in &review.deprecations {
        io.line(format!("  deprecated: {notice}"))?;
    }
    if let Some(published) = ctx
        .plugins
        .published_at(id, &review.version, candidate)
        .await?
    {
        io.line(format!(
            "  published: {}",
            describe_published(Some(published))
        ))?;
    }
    if !review.removed_restrictions.is_empty() {
        io.line(format!(
            "  THIS CHANGE REMOVES THESE RESTRICTIONS: {}",
            review.removed_restrictions.join(", ")
        ))?;
    }
    io.line(format!("  manifest sha256: {}", review.manifest_sha256))?;
    io.line(format!("  consent sha256: {}", review.consent_sha256))?;
    let accept: String = review
        .removed_restrictions
        .iter()
        .map(|name| format!(" --accept-removed {name}"))
        .collect();
    if candidate {
        io.line(format!(
            "Review them, then: {} plugin approve {} {} --grant-all-requested --reviewed {}{accept} \
             (or discard it: {} plugin reject {})",
            corlith_core::brand::SLUG,
            review.id,
            review.version,
            review.consent_sha256,
            corlith_core::brand::SLUG,
            review.id
        ))
    } else {
        io.line(format!(
            "Review them, then: {} plugin enable {} --grant-all-requested --reviewed {}{accept}",
            corlith_core::brand::SLUG,
            review.id,
            review.consent_sha256
        ))
    }
}

/// Approve the staged `version` of `id` with exactly `grants`, or (`None`) with everything
/// it requests, bound to the consent digest `reviewed`.
#[allow(clippy::too_many_arguments)]
pub async fn approve(
    ctx: &AppContext,
    id: &str,
    version: &str,
    grants: Option<&[String]>,
    reviewed: &str,
    accept_removed: &[String],
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let id = plugin_id(id)?;
    let version = parse_version(version)?;
    let granted: BTreeSet<Capability> = match grants {
        Some(grants) => grants
            .iter()
            .map(|grant| grant.parse())
            .collect::<Result<_>>()?,
        None => ctx
            .plugins
            .review_candidate(&id)
            .await?
            .capabilities
            .into_iter()
            .map(|capability| capability.capability)
            .collect(),
    };
    let plugin = plugins::approve(
        ctx,
        &Actor::operator(operator),
        None,
        &id,
        &version,
        granted.clone(),
        reviewed,
        accept_removed,
    )
    .await?;
    io.line(format!(
        "Approved {} {}: it is now active with {}",
        plugin.id,
        plugin.version,
        join(&granted)
    ))?;
    io.line(SERVER_NOTE)
}

/// Discard the update staged beside `id`'s running version.
pub async fn reject(
    ctx: &AppContext,
    id: &str,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let id = plugin_id(id)?;
    plugins::reject(ctx, &Actor::operator(operator), &id).await?;
    io.line(format!(
        "Discarded the update staged for {id}; the running version is unchanged"
    ))?;
    io.line(SERVER_NOTE)
}

async fn installed(ctx: &AppContext, id: &Identifier) -> Result<InstalledPlugin> {
    ctx.plugins
        .list()
        .await?
        .into_iter()
        .find(|plugin| &plugin.id == id)
        .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))
}

/// Enable with exactly `grants`, or (`None`) with everything the manifest requests.
pub async fn enable(
    ctx: &AppContext,
    id: &str,
    grants: Option<&[String]>,
    reviewed: &str,
    accept_removed: &[String],
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let id = plugin_id(id)?;
    let granted: BTreeSet<Capability> = match grants {
        Some(grants) => grants
            .iter()
            .map(|grant| grant.parse())
            .collect::<Result<_>>()?,
        None => installed(ctx, &id).await?.manifest.requested(),
    };
    plugins::enable(
        ctx,
        &Actor::operator(operator),
        None,
        &id,
        granted.clone(),
        reviewed,
        accept_removed,
    )
    .await?;
    io.line(format!("Enabled {id} with {}", join(&granted)))?;
    io.line(SERVER_NOTE)
}

/// The confirmation the options of `disable` and `uninstall` make up, if any were given.
pub fn confirmation(
    restrictions: Vec<String>,
    version: Option<String>,
    digest: Option<String>,
) -> Result<Option<RemovalConfirmation>> {
    if restrictions.is_empty() && version.is_none() && digest.is_none() {
        return Ok(None);
    }
    let version = version.ok_or_else(|| {
        Error::invalid(
            "confirm_version",
            "give --confirm-version and --confirm-digest as `plugin list` shows them",
        )
    })?;
    Ok(Some(RemovalConfirmation {
        version: parse_version(&version)?,
        consent_sha256: digest.unwrap_or_default(),
        restrictions,
    }))
}

pub async fn disable(
    ctx: &AppContext,
    id: &str,
    confirmed: Option<&RemovalConfirmation>,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let id = plugin_id(id)?;
    plugins::disable(ctx, &Actor::operator(operator), None, &id, confirmed).await?;
    io.line(format!("Disabled {id}"))?;
    io.line(SERVER_NOTE)
}

pub async fn uninstall(
    ctx: &AppContext,
    id: &str,
    confirmed: Option<&RemovalConfirmation>,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let id = plugin_id(id)?;
    // The same as the admin: also the plugin's key/value data, config and grants.
    Box::pin(plugins::uninstall(
        ctx,
        &Actor::operator(operator),
        None,
        &id,
        confirmed,
    ))
    .await?;
    io.line(format!("Uninstalled {id}"))?;
    io.line(SERVER_NOTE)
}

/// `plugin recover`: run an earlier installed version of a held plugin despite its revoked
/// signer, through the authority gate (audited with the returned record).
#[allow(clippy::too_many_arguments)]
pub async fn recover(
    ctx: &AppContext,
    id: &str,
    version: &str,
    contents: &str,
    accept_removed: Vec<String>,
    reason: &str,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let id = plugin_id(id)?;
    let record = plugins::recover_version(
        ctx,
        &Actor::operator(operator),
        None,
        &id,
        &RecoveryDecision {
            version: parse_version(version)?,
            contents_sha256: contents.trim().to_owned(),
            accept_removed,
            reason: reason.to_owned(),
        },
    )
    .await?;
    io.line(format!(
        "Recovered {} {} (contents {}) despite its signer {}",
        record.id,
        record.version,
        record.contents_sha256,
        record
            .signer
            .as_deref()
            .map_or_else(|| "none".to_owned(), key_fingerprint)
    ))?;
    if let Some(why) = &record.overrides {
        io.line(format!("  the decision overrides: {why}"))?;
    }
    if !record.removed_restrictions.is_empty() {
        io.line(format!(
            "  removed restrictions: {}",
            record.removed_restrictions.join(", ")
        ))?;
    }
    io.line(SERVER_NOTE)
}

/// `plugin keys`: every trusted and every revoked publisher key.
pub async fn keys(ctx: &AppContext, io: &mut Io<'_>) -> Result<()> {
    let keys = corlith_kernel::governance::publisher_keys(ctx).await?;
    if keys.is_empty() {
        return io.line("No publisher keys are trusted or revoked.");
    }
    for key in keys {
        let state = match (&key.revoked, key.trusted) {
            (Some(reason), _) => format!("REVOKED ({reason})"),
            (None, true) => "trusted".to_owned(),
            (None, false) => "not trusted".to_owned(),
        };
        let scope = key
            .scope
            .as_deref()
            .map(|scope| format!(" for ids `{scope}*`"))
            .unwrap_or_default();
        io.line(format!("{} {} {state}{scope}", key.fingerprint, key.key))?;
    }
    Ok(())
}

/// `plugin revoke-key`: revoke a publisher key through the authority gate (audited).
pub async fn revoke_key(
    ctx: &AppContext,
    key: &str,
    reason: &str,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let stopped =
        plugins::revoke_publisher_key(ctx, &Actor::operator(operator), None, key, reason).await?;
    io.line(format!(
        "Revoked {}: nothing it signed installs or runs again",
        corlith_kernel::plugins::key_fingerprint(key.trim())
    ))?;
    for id in &stopped {
        io.line(format!("  stopped {id}"))?;
    }
    io.line(SERVER_NOTE)
}

/// `plugin ledger-adopt`: show the surplus ledger entries, or adopt the key with a decision on
/// each (sixth review W3).
pub async fn ledger_adopt(
    ctx: &AppContext,
    accept: Vec<String>,
    reject: Vec<String>,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let surplus = plugins::ledger_adoption_surplus(ctx).await?;
    if accept.is_empty() && reject.is_empty() && !surplus.is_empty() {
        io.line(format!(
            "{} entries of the publisher ledger lie beyond the head last exported; whoever can \
             write to the database may have appended them. Decide on each:",
            surplus.len()
        ))?;
        for entry in &surplus {
            io.line(format!(
                "  {} (entry {}): {}",
                entry.entry_sha256,
                entry.position + 1,
                entry.summary
            ))?;
        }
        return io.line(
            "Adopt with `corlith plugin ledger-adopt --accept <hash>` or `--reject <hash>` for \
             every entry (repeatable). A rejected entry is never trusted.",
        );
    }
    let decision = corlith_plugin::AdoptionDecision { accept, reject };
    let adoption = plugins::adopt_ledger(ctx, &Actor::operator(operator), &decision).await?;
    io.line(format!(
        "Adopted the publisher ledger ({} entries vouched for; {} accepted, {} rejected). Plugins \
         held while it waited run again as they were; one whose publisher facts only a rejected \
         entry recorded stays held until it is reviewed on the plugins page or with `plugin \
         review`.",
        adoption.vouched.entries,
        adoption.accepted.len(),
        adoption.rejected.len()
    ))?;
    io.line(SERVER_NOTE)
}

pub async fn list(ctx: &AppContext, io: &mut Io<'_>) -> Result<()> {
    if ctx
        .warnings
        .has(corlith_kernel::warnings::LEDGER_ADOPTION_PENDING)
    {
        io.line(format!("warning: {}", plugins::LEDGER_ADOPTION_PENDING))?;
    }
    let plugins = ctx.plugins.overview().await?;
    if plugins.is_empty() {
        return io.line("No plugins installed.");
    }
    if !ctx.plugins.ledger_authenticated() {
        io.line(
            "warning: the publisher ledger is not authenticated (plugins.ledger_key is not set, or \
             does not match): anyone who can write to the database can inject a trusted publisher pin",
        )?;
    }
    for overview in plugins {
        let plugin = &overview.plugin;
        io.line(format!(
            "{} {} {}{} [granted: {}] signature: {}",
            plugin.id,
            plugin.version,
            describe_status(plugin.status),
            if plugin.status == PluginStatus::Enabled && !plugin.active {
                " (not running)"
            } else {
                ""
            },
            join(&plugin.granted),
            describe_verification(&plugin.verification)
        ))?;
        if overview.trust == TrustState::Modified {
            io.line(format!("  trust: {}", overview.trust.label()))?;
        }
        if let Some(why) = &plugin.held {
            io.line(format!("  held — still denying: {why}"))?;
        }
        if plugin.security_critical {
            let removal = ctx.plugins.removal(&plugin.id).await?;
            io.line(format!(
                "  security-critical: disabling or uninstalling removes: {}",
                removal.items.join("; ")
            ))?;
            io.line(format!(
                "  confirm it for version {} with --confirm-version {} --confirm-digest {} and each restriction as --confirm-restriction",
                removal.version, removal.version, removal.consent_sha256
            ))?;
        }
        for version in ctx.plugins.recoverable(&plugin.id).await? {
            io.line(format!(
                "  recoverable: {} contents {} restrictions: {}; running it removes: {}",
                version.version,
                version.contents_sha256,
                if version.restrictions.is_empty() {
                    "none".to_owned()
                } else {
                    version.restrictions.join(", ")
                },
                if version.removes.is_empty() {
                    "nothing".to_owned()
                } else {
                    version.removes.join(", ")
                }
            ))?;
        }
        io.line(format!("  interface: {}", overview.interface))?;
        for notice in &overview.deprecations {
            io.line(format!("  deprecated: {notice}"))?;
        }
        if overview.versions.len() > 1 {
            let versions: Vec<String> = overview
                .versions
                .iter()
                .map(|entry| entry.version.version.to_string())
                .collect();
            io.line(format!("  installed versions: {}", versions.join(", ")))?;
        }
        for requirement in &overview.requires {
            io.line(format!(
                "  requires: {} {} ({})",
                requirement.id,
                requirement.requirement,
                match (&requirement.installed, requirement.satisfied) {
                    (_, true) => "met".to_owned(),
                    (None, _) => "not installed".to_owned(),
                    (Some(version), _) if !requirement.enabled => {
                        format!("{version} installed, not enabled")
                    }
                    (Some(version), _) => format!("{version} installed, out of range"),
                }
            ))?;
        }
        if let Some(candidate) = &plugin.candidate {
            io.line(format!(
                "  update staged for review: {} ({}) — `plugin review {} --candidate`",
                candidate.version,
                candidate.reasons.join("; "),
                plugin.id
            ))?;
            if let Some(until) = candidate.soak_until {
                io.line(format!(
                    "  waiting to soak until {} (plugins.release_age)",
                    describe_published(Some(until))
                ))?;
            }
        }
        if !overview.dependents.is_empty() {
            io.line(format!(
                "  required by (enabled): {}",
                overview
                    .dependents
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ))?;
        }
    }
    Ok(())
}

/// Every installed version of a plugin, marking the active and the rollback target.
pub async fn versions(ctx: &AppContext, id: &str, io: &mut Io<'_>) -> Result<()> {
    let id = plugin_id(id)?;
    let overview = ctx
        .plugins
        .overview()
        .await?
        .into_iter()
        .find(|overview| overview.plugin.id == id)
        .ok_or_else(|| Error::not_found(format!("plugin `{id}`")))?;
    for entry in overview.versions {
        let marker = if entry.version.current {
            " (active)"
        } else if entry.version.previous {
            " (previous: `rollback` target)"
        } else {
            ""
        };
        io.line(format!(
            "{}{marker} [granted: {}] {}",
            entry.version.version,
            join(&entry.version.granted),
            entry.trust.label()
        ))?;
    }
    if let Some(candidate) = &overview.plugin.candidate {
        io.line(format!(
            "{} (staged for review: {})",
            candidate.version,
            candidate.reasons.join("; ")
        ))?;
    }
    Ok(())
}

/// Activate `version`, or (`None`) roll back to the previous version. A version that
/// needs review stays off until it is enabled again with its grants, as after an upgrade.
pub async fn activate(
    ctx: &AppContext,
    id: &str,
    version: Option<&str>,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let id = plugin_id(id)?;
    let plugin = match version {
        Some(version) => {
            plugins::activate(
                ctx,
                &Actor::operator(operator),
                &id,
                &parse_version(version)?,
            )
            .await?
        }
        None => plugins::rollback(ctx, &Actor::operator(operator), &id).await?,
    };
    if plugin.staged {
        io.line(format!(
            "Staged {} {} for review beside the running version, which keeps running",
            plugin.id, plugin.version
        ))?;
    } else {
        io.line(format!(
            "Activated {} {} ({})",
            plugin.id,
            plugin.version,
            describe_status(plugin.status)
        ))?;
    }
    if plugin.staged || plugin.status == PluginStatus::NeedsReview {
        io.line(format!(
            "Requested capabilities: {}",
            join(&plugin.manifest.requested())
        ))?;
        print_review(ctx, &plugin.id, plugin.staged, io).await?;
    }
    io.line(SERVER_NOTE)
}
