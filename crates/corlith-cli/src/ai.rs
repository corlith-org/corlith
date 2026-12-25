//! `ai draft`: the plugin-authoring assistant from the command line; `ai build`: build a
//! draft directory inside the locked-down build container (never on this machine); `ai
//! qualify`: the qualification suite against the configured model.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use corlith_ai::qualification::{QualificationSuite, qualify as run_suite};
use corlith_ai::{
    ModelGateway, PluginAssistant, PluginBrief, PluginDraft, QualificationReport, WriteOptions,
    write_draft,
};
use corlith_core::{Error, Identifier, Result, ValidationErrors};
use corlith_kernel::assistant::{CompileCheck, PluginManifestCheck, Sandbox};
use corlith_plugin::Runtime;

use crate::{AiCommand, Environment, Io};

pub async fn run(command: AiCommand, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    match command {
        AiCommand::Draft {
            instructions,
            out,
            plugin_id,
        } => {
            let assistant = env.assistant()?.ok_or_else(|| not_configured(env, None))?;
            let instructions = read_instructions(&instructions)?;
            draft(&assistant, instructions, plugin_id.as_deref(), &out, io).await
        }
        AiCommand::Qualify {
            sdk,
            image,
            image_digest,
            no_compile,
            provider,
        } => {
            let name = provider.as_deref();
            let gateway = env
                .model_gateway(name)?
                .ok_or_else(|| not_configured(env, name))?;
            let compile = (!no_compile).then(|| {
                (
                    sdk,
                    Sandbox {
                        image,
                        digest: image_digest,
                        ..Sandbox::default()
                    },
                )
            });
            qualify(&gateway, compile, io).await
        }
    }
}

fn not_configured(env: &Environment, provider: Option<&str>) -> Error {
    match env.model_source(provider) {
        Ok(source) => Error::config(format!(
            "the assistant is not configured: set {}.api_key \
             (for example the {} environment variable)",
            source.section(),
            source.key_variable()
        )),
        Err(error) => error,
    }
}

/// Run the built-in qualification suite through `gateway` with the plugin host's manifest
/// validation and, given `(sdk, sandbox)`, the build check in the sandbox container (verified
/// first: the image must carry this SDK and dependency snapshot and build a known-good
/// plugin). Prints the per-task report; fails unless the model qualifies.
pub async fn qualify(
    gateway: &ModelGateway,
    compile: Option<(PathBuf, Sandbox)>,
    io: &mut Io<'_>,
) -> Result<()> {
    let mut suite = QualificationSuite::builtin(corlith_kernel::default_assistant_config())
        .with_check(Arc::new(PluginManifestCheck));
    match compile {
        Some((sdk, sandbox)) => {
            let check = CompileCheck::new(sandbox, Runtime::shared()?).with_sdk_source(&sdk)?;
            io.line("Checking that drafts can be built in the sandbox container...")?;
            check.self_test().await?;
            suite = suite.with_check(Arc::new(check));
        }
        None => io.line("Compile check skipped (--no-compile).")?,
    }
    io.line(format!(
        "Running {} qualification tasks...",
        suite.tasks.len()
    ))?;
    let report = run_suite(gateway, &suite).await;
    print_report(&report, io)?;
    if report.qualified {
        Ok(())
    } else {
        Err(Error::config(
            "the model did not qualify for plugin authoring",
        ))
    }
}

/// The per-task report and the verdict.
pub fn print_report(report: &QualificationReport, io: &mut Io<'_>) -> Result<()> {
    io.line(format!(
        "Model: {}",
        report.model.as_deref().unwrap_or("(no answer)")
    ))?;
    for result in &report.results {
        io.line(format!(
            "{} {} ({}): {} round(s), {} input / {} output tokens, {:.1} s",
            if result.passed { "PASS" } else { "FAIL" },
            result.id,
            format!("{:?}", result.difficulty).to_lowercase(),
            result.rounds,
            result.usage.input_tokens,
            result.usage.output_tokens,
            result.latency.as_secs_f64(),
        ))?;
        for problem in &result.problems {
            io.line(format!("    - {problem}"))?;
        }
    }
    io.line(format!(
        "Score: {}/{} ({:.0}%), required {:.0}% and every basic task",
        report.passed(),
        report.results.len(),
        report.score * 100.0,
        report.pass_threshold * 100.0
    ))?;
    io.line(format!(
        "Tokens: {} input, {} output; {:.1} s",
        report.usage.input_tokens,
        report.usage.output_tokens,
        report.latency.as_secs_f64()
    ))?;
    io.line(if report.qualified {
        "Qualified: yes"
    } else {
        "Qualified: no"
    })
}

/// The text itself, or with a leading `@` the contents of that file.
pub fn read_instructions(value: &str) -> Result<String> {
    let text = match value.strip_prefix('@') {
        Some(path) => std::fs::read_to_string(path)
            .map_err(|error| Error::invalid("instructions", format!("{path}: {error}")))?,
        None => value.to_owned(),
    };
    if text.trim().is_empty() {
        return Err(Error::invalid("instructions", "must not be empty"));
    }
    Ok(text)
}

/// Draft a plugin and write it to `out` (which must not exist or be empty).
pub async fn draft(
    assistant: &PluginAssistant,
    instructions: String,
    plugin_id: Option<&str>,
    out: &Path,
    io: &mut Io<'_>,
) -> Result<()> {
    let plugin_id = plugin_id
        .map(|id| {
            Identifier::new(id)
                .map(|id| id.to_string())
                .map_err(|_| Error::invalid("plugin_id", "must be a key"))
        })
        .transpose()?;
    let draft = assistant
        .draft(PluginBrief {
            instructions,
            existing: None,
            plugin_id,
        })
        .await?;
    write_draft(&draft, out, WriteOptions::default())?;
    io.line(format!("Draft written to {}", out.display()))?;
    io.line(format!("Summary: {}", draft.summary))?;
    print_capabilities(&draft, io)?;
    for dependency in &draft.dependencies {
        io.line(format!(
            "Depends on {} (allowed; features: {})",
            dependency.name,
            if dependency.features.is_empty() {
                "none".to_owned()
            } else {
                dependency.features.join(", ")
            }
        ))?;
    }
    for warning in &draft.warnings {
        io.line(format!("Warning: {warning}"))?;
    }
    for path in draft.files.keys() {
        io.line(format!("  {path}"))?;
    }
    io.line(format!(
        "Nothing was installed or built. Review the code, then build it inside the sandbox \
         container with `{BUILD_COMMAND} {}` (never with cargo on this machine), then pack and \
         install it.",
        out.display()
    ))
}

/// The command that builds a draft directory in the sandbox.
pub const BUILD_COMMAND: &str = "corlith ai build";

/// The requested capabilities and, for a customisation, how they differ from the original
/// package's (a customisation never adds any).
pub fn print_capabilities(draft: &PluginDraft, io: &mut Io<'_>) -> Result<()> {
    for request in &draft.requested_capabilities {
        io.line(format!(
            "Requests capability {}: {}",
            request.capability, request.reason
        ))?;
    }
    if let Some(changes) = &draft.capability_changes {
        for (label, names) in [
            ("Kept from the original", &changes.kept),
            ("Dropped from the original", &changes.removed),
            ("Added (refused)", &changes.added),
        ] {
            if !names.is_empty() {
                io.line(format!("{label}: {}", names.join(", ")))?;
            }
        }
    }
    Ok(())
}

/// Build the draft directory `dir` inside the build sandbox and write the validated component
/// to `out` (default: `<dir>.wasm` next to it), which must not exist. The directory is read
/// as untrusted input: links, files outside the draft policy and hand-edited Cargo files
/// are refused before anything runs, and nothing is compiled on this machine. Before the
/// first build of an image id the sandbox self-test runs (recorded per id in
/// [`verification_cache`]); the build then runs in exactly that image id, so a tag moved to
/// another image is refused, and an image with an unexpected or stale digest is reported.
pub async fn build(
    dir: &Path,
    out: Option<&Path>,
    sandbox: Sandbox,
    io: &mut Io<'_>,
) -> Result<()> {
    let out = match out {
        Some(out) => out.to_path_buf(),
        None => default_component_path(dir)?,
    };
    let mut check = CompileCheck::new(sandbox, Runtime::shared()?);
    if let Some(cache) = verification_cache() {
        check = check.with_verification_cache(cache);
    }
    io.line(format!(
        "Building {} in the sandbox container (no network, no host files)...",
        dir.display()
    ))?;
    match check.build_dir(dir).await? {
        Ok(wasm) => {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&out)
                .map_err(|error| {
                    Error::conflict(format!("cannot create {}: {error}", out.display()))
                })?;
            std::io::Write::write_all(&mut file, &wasm)
                .and_then(|()| file.sync_all())
                .map_err(Error::storage)?;
            if let Some(image) = check.pinned_image() {
                io.line(format!("Built in the verified build image {image}."))?;
            }
            io.line(format!(
                "Component written to {} ({} bytes), validated against the plugin interface.",
                out.display(),
                wasm.len()
            ))
        }
        Err(problems) => {
            let mut errors = ValidationErrors::new();
            for problem in problems {
                io.line(format!("  {problem}"))?;
                errors.add(
                    problem
                        .file
                        .map(|file| format!("files.{file}"))
                        .unwrap_or_else(|| "draft".to_owned()),
                    problem.message,
                );
            }
            Err(Error::Validation(errors))
        }
    }
}

/// Where `ai build` records the build-image ids that passed the sandbox self-test: the
/// user's cache directory (`%LOCALAPPDATA%`, `$XDG_CACHE_HOME` or `~/.cache`), never a shared
/// temporary directory. `None` when there is none (the self-test then runs every time).
pub fn verification_cache() -> Option<PathBuf> {
    verification_cache_from(|name| std::env::var_os(name))
}

fn verification_cache_from(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    let base = var("LOCALAPPDATA")
        .or_else(|| var("XDG_CACHE_HOME"))
        .map(PathBuf::from)
        .or_else(|| var("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .filter(|base| base.is_absolute())?;
    Some(base.join("corlith").join("sandbox-verified"))
}

/// `<dir>.wasm` beside `dir`.
fn default_component_path(dir: &Path) -> Result<PathBuf> {
    let name = dir
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty() && *name != ".." && *name != ".")
        .ok_or_else(|| Error::invalid("out", "give --out: the directory has no plain name"))?;
    Ok(dir.with_file_name(format!("{name}.wasm")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A draft directory that passes the policy (so only the sandbox decides).
    fn written_draft(root: &Path) -> PathBuf {
        let dir = root.join("greeter");
        let draft = PluginDraft {
            files: [
                ("plugin.toml", "id = \"greeter\"\nversion = \"0.1.0\"\n"),
                (
                    "src/lib.rs",
                    "use corlith_plugin_sdk::prelude::*;\n#[derive(Default)]\nstruct G;\n\
                     impl Plugin for G {}\nregister_plugin!(G);\n",
                ),
            ]
            .map(|(path, contents)| (path.to_owned(), contents.to_owned()))
            .into(),
            ..PluginDraft::default()
        };
        write_draft(&draft, &dir, WriteOptions::default()).expect("written");
        dir
    }

    /// F10h: `ai build` runs the sandbox self-test before the first build, so an image that
    /// is not the current build sandbox is refused as a configuration problem instead of
    /// being built in.
    #[tokio::test]
    async fn f10_ai_build_self_tests_the_image_first() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = written_draft(temp.path());
        let mut out = Vec::new();
        let mut input: &[u8] = b"";
        let sandbox = Sandbox {
            // An image with a shell that is not the build sandbox.
            image: "corlith-test-shell:latest".to_owned(),
            ..Sandbox::default()
        };
        let result = build(
            &dir,
            None,
            sandbox,
            &mut Io {
                out: &mut out,
                input: &mut input,
            },
        )
        .await;
        let error = result.expect_err("refused");
        assert!(matches!(error, Error::Config(_)), "{error}");
        assert!(error.to_string().contains("self-test"), "{error}");
        assert!(!temp.path().join("greeter.wasm").exists());
    }

    #[test]
    fn verified_images_are_recorded_in_the_users_cache_directory() {
        let absolute = std::env::temp_dir();
        let with = |pairs: Vec<(&'static str, std::ffi::OsString)>| {
            verification_cache_from(move |name| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.clone())
            })
        };
        let expected = absolute.join("corlith").join("sandbox-verified");
        assert_eq!(
            with(vec![("LOCALAPPDATA", absolute.clone().into_os_string())]),
            Some(expected.clone())
        );
        assert_eq!(
            with(vec![("XDG_CACHE_HOME", absolute.clone().into_os_string())]),
            Some(expected)
        );
        assert_eq!(
            with(vec![("HOME", absolute.clone().into_os_string())]),
            Some(
                absolute
                    .join(".cache")
                    .join("corlith")
                    .join("sandbox-verified")
            )
        );
        assert_eq!(with(vec![("HOME", "relative".into())]), None);
        assert_eq!(with(vec![]), None);
        assert!(verification_cache().is_none_or(|dir| dir.is_absolute()));
    }
}
