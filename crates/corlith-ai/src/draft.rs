//! Briefs, drafts, diagnostics and the [`DraftCheck`] chain.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use async_trait::async_trait;
use corlith_core::Result;

use crate::policy::{DependencyRequest, build_problems, path_problems};
use crate::provider::Usage;

/// The capabilities a plugin manifest declares (its top-level `capabilities` strings); empty
/// when it declares none or cannot be read.
pub(crate) fn declared_capabilities(manifest: Option<&String>) -> BTreeSet<String> {
    manifest
        .and_then(|source| source.parse::<toml::Table>().ok())
        .and_then(|table| table.get("capabilities").cloned())
        .and_then(|value| value.as_array().cloned())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Files every plugin draft must contain. `Cargo.toml` and `Cargo.lock` are never part of a
/// draft: they are generated (see [`crate::policy`]).
pub const REQUIRED_FILES: &[&str] = &["plugin.toml", "src/lib.rs"];
/// The manifest file name.
pub const MANIFEST_FILE: &str = "plugin.toml";

/// Text files of a plugin, keyed by relative path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginSource {
    pub files: BTreeMap<String, String>,
}

/// What the developer asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginBrief {
    /// Natural-language request from the developer.
    pub instructions: String,
    /// Source of an existing plugin to customize. Treated as untrusted data.
    pub existing: Option<PluginSource>,
    /// Suggested plugin id for a new plugin.
    pub plugin_id: Option<String>,
}

/// A capability the draft needs, with the model's justification, for a consent screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityRequest {
    pub capability: String,
    pub reason: String,
}

/// A proposed plugin. Nothing has been written, installed or enabled.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginDraft {
    /// Relative path to file contents.
    pub files: BTreeMap<String, String>,
    pub summary: String,
    /// Listed separately so a UI can ask for consent before anything is installed.
    pub requested_capabilities: Vec<CapabilityRequest>,
    /// The dependencies the draft declares, besides the SDK (each on
    /// [`crate::policy::ALLOWED_DEPENDENCIES`]). `Cargo.toml` is generated from them.
    pub dependencies: Vec<DependencyRequest>,
    /// For a customisation: how the requested capabilities differ from the original
    /// package's, for the consent screen. A customisation never requests more.
    pub capability_changes: Option<CapabilityChanges>,
    /// Model turns it took to produce a draft that passed every check.
    pub rounds: u32,
    /// Tokens spent across all rounds.
    pub usage: Usage,
    /// Non-blocking findings from the checks on the final draft.
    pub warnings: Vec<Diagnostic>,
}

impl PluginDraft {
    pub fn capability_names(&self) -> Vec<&str> {
        self.requested_capabilities
            .iter()
            .map(|request| request.capability.as_str())
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Blocks the draft; fed back to the model for repair.
    Error,
    /// Reported with the final draft; does not block.
    Warning,
}

/// One finding about a draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    /// The file concerned, if the finding is about one file.
    pub file: Option<String>,
    pub message: String,
}

impl Diagnostic {
    pub fn error(file: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            file: file.map(str::to_owned),
            message: message.into(),
        }
    }

    pub fn warning(file: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            file: file.map(str::to_owned),
            message: message.into(),
        }
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        match &self.file {
            Some(file) => write!(f, "{level}: {file:?}: {}", self.message),
            None => write!(f, "{level}: {}", self.message),
        }
    }
}

/// A validation step run on every draft the model produces. Error-severity diagnostics are
/// sent back to the model for repair; returning `Err` aborts the whole run (use it for
/// infrastructure failures, not for problems with the draft).
#[async_trait]
pub trait DraftCheck: Send + Sync {
    async fn check(&self, draft: &PluginDraft) -> Result<Vec<Diagnostic>>;
}

/// Path safety (see [`crate::paths`]), the path allow-list ([`crate::paths::classify`]) and
/// the required files.
#[derive(Debug, Clone, Copy, Default)]
pub struct PathCheck;

#[async_trait]
impl DraftCheck for PathCheck {
    async fn check(&self, draft: &PluginDraft) -> Result<Vec<Diagnostic>> {
        Ok(path_problems(draft))
    }
}

/// File count and size caps.
#[derive(Debug, Clone, Copy)]
pub struct SizeCheck {
    pub max_files: usize,
    pub max_file_bytes: usize,
    pub max_total_bytes: usize,
}

#[async_trait]
impl DraftCheck for SizeCheck {
    async fn check(&self, draft: &PluginDraft) -> Result<Vec<Diagnostic>> {
        let mut diagnostics = Vec::new();
        if draft.files.len() > self.max_files {
            diagnostics.push(Diagnostic::error(
                None,
                format!(
                    "the draft has {} files; at most {} are allowed",
                    draft.files.len(),
                    self.max_files
                ),
            ));
        }
        let mut total = 0usize;
        for (path, contents) in &draft.files {
            total = total.saturating_add(contents.len());
            if contents.len() > self.max_file_bytes {
                diagnostics.push(Diagnostic::error(
                    Some(path),
                    format!(
                        "file is {} bytes; at most {} are allowed per file",
                        contents.len(),
                        self.max_file_bytes
                    ),
                ));
            }
        }
        if total > self.max_total_bytes {
            diagnostics.push(Diagnostic::error(
                None,
                format!(
                    "the draft is {total} bytes in total; at most {} are allowed",
                    self.max_total_bytes
                ),
            ));
        }
        Ok(diagnostics)
    }
}

/// Nothing in a draft may decide what a build runs (security review T3): the declared
/// dependencies must be on the allow-list and every Rust file must pass the source checks
/// (see [`crate::policy`] and [`crate::source`]). Together with [`PathCheck`], this is
/// [`crate::policy::verify_draft`], which `write_draft` and the compile sandbox run again
/// themselves.
#[derive(Debug, Clone, Copy, Default)]
pub struct BuildCheck;

#[async_trait]
impl DraftCheck for BuildCheck {
    async fn check(&self, draft: &PluginDraft) -> Result<Vec<Diagnostic>> {
        Ok(build_problems(draft))
    }
}

/// How a customisation's capabilities compare with the original package's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CapabilityChanges {
    /// Requested by the original and by the draft.
    pub kept: Vec<String>,
    /// Requested by the original, no longer by the draft.
    pub removed: Vec<String>,
    /// Requested by the draft but not by the original. A draft with any is refused.
    pub added: Vec<String>,
}

/// Every requested capability is named once and comes with a reason, so the consent screen
/// can explain it.
#[derive(Debug, Clone, Copy, Default)]
pub struct CapabilityCheck;

#[async_trait]
impl DraftCheck for CapabilityCheck {
    async fn check(&self, draft: &PluginDraft) -> Result<Vec<Diagnostic>> {
        let mut diagnostics = Vec::new();
        let mut seen = BTreeSet::new();
        for request in &draft.requested_capabilities {
            let name = request.capability.trim();
            if name.is_empty() {
                diagnostics.push(Diagnostic::error(
                    None,
                    "a requested capability has an empty name",
                ));
            } else if !seen.insert(name) {
                diagnostics.push(Diagnostic::error(
                    None,
                    format!("capability {name:?} is requested more than once"),
                ));
            }
            if request.reason.trim().is_empty() {
                diagnostics.push(Diagnostic::error(
                    None,
                    format!("capability {name:?} needs a reason the administrator can judge"),
                ));
            }
        }
        Ok(diagnostics)
    }
}

/// `plugin.toml` parses as TOML and has a non-empty string `id`. When the manifest has a
/// top-level `capabilities` array of strings, it must match the capabilities the draft asks
/// consent for, so the consent screen cannot under-report what the manifest declares.
/// Full manifest validation belongs to the plugin host and is added by the caller.
#[derive(Debug, Clone, Copy, Default)]
pub struct ManifestCheck;

#[async_trait]
impl DraftCheck for ManifestCheck {
    async fn check(&self, draft: &PluginDraft) -> Result<Vec<Diagnostic>> {
        let file = Some(MANIFEST_FILE);
        // A missing manifest is reported by `PathCheck`.
        let Some(source) = draft.files.get(MANIFEST_FILE) else {
            return Ok(Vec::new());
        };
        let manifest: toml::Table = match source.parse() {
            Ok(table) => table,
            Err(error) => {
                return Ok(vec![Diagnostic::error(
                    file,
                    format!("is not valid TOML: {}", error.message()),
                )]);
            }
        };
        let mut diagnostics = Vec::new();
        match manifest.get("id") {
            Some(toml::Value::String(id)) if !id.trim().is_empty() => {}
            _ => diagnostics.push(Diagnostic::error(
                file,
                "must have a non-empty string `id` at the top level",
            )),
        }
        if let Some(toml::Value::Array(items)) = manifest.get("capabilities") {
            let declared: Option<BTreeSet<&str>> = items.iter().map(toml::Value::as_str).collect();
            if let Some(declared) = declared {
                let requested: BTreeSet<&str> = draft.capability_names().into_iter().collect();
                for missing in declared.difference(&requested) {
                    diagnostics.push(Diagnostic::error(
                        file,
                        format!("declares capability {missing:?} but the draft does not request it with a reason"),
                    ));
                }
                for extra in requested.difference(&declared) {
                    diagnostics.push(Diagnostic::error(
                        file,
                        format!("the draft requests capability {extra:?} but the manifest does not declare it"),
                    ));
                }
            }
        }
        Ok(diagnostics)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(files: &[(&str, &str)]) -> PluginDraft {
        PluginDraft {
            files: files
                .iter()
                .map(|(path, contents)| ((*path).to_owned(), (*contents).to_owned()))
                .collect(),
            ..PluginDraft::default()
        }
    }

    fn valid() -> PluginDraft {
        draft(&[
            ("plugin.toml", "id = \"hello\""),
            ("src/lib.rs", "// hi"),
            ("README.md", "# Hello"),
        ])
    }

    fn messages(diagnostics: &[Diagnostic]) -> Vec<String> {
        diagnostics.iter().map(ToString::to_string).collect()
    }

    #[tokio::test]
    async fn valid_draft_passes_every_builtin() {
        let draft = valid();
        assert!(PathCheck.check(&draft).await.expect("ok").is_empty());
        assert!(BuildCheck.check(&draft).await.expect("ok").is_empty());
        let sizes = SizeCheck {
            max_files: 3,
            max_file_bytes: 100,
            max_total_bytes: 100,
        };
        assert!(sizes.check(&draft).await.expect("ok").is_empty());
        assert!(ManifestCheck.check(&draft).await.expect("ok").is_empty());
    }

    #[tokio::test]
    async fn path_check_reports_each_problem() {
        let mut draft = valid();
        draft.files.remove("src/lib.rs");
        draft.files.insert("../evil.rs".into(), String::new());
        draft.files.insert("notes.txt".into(), String::new());
        draft.files.insert("Cargo.toml".into(), String::new());
        let found = messages(&PathCheck.check(&draft).await.expect("ok"));
        for needle in [
            "\"../evil.rs\": path must not contain '.' or '..'",
            "\"notes.txt\": is not a file a draft may contain",
            "\"Cargo.toml\": Cargo.toml is generated by Corlith",
            "\"src/lib.rs\": required file is missing",
        ] {
            assert!(
                found.iter().any(|m| m.contains(needle)),
                "{needle}: {found:?}"
            );
        }
        assert_eq!(
            found.len(),
            4,
            "an invalid path is reported once: {found:?}"
        );
    }

    #[tokio::test]
    async fn size_check_reports_each_cap() {
        let draft = draft(&[("plugin.toml", "id = \"hello\""), ("src/lib.rs", "// hi")]);
        let sizes = SizeCheck {
            max_files: 1,
            max_file_bytes: 11,
            max_total_bytes: 15,
        };
        let found = messages(&sizes.check(&draft).await.expect("ok"));
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found[0].contains("2 files"));
        assert!(found[1].contains("\"plugin.toml\""));
        assert!(found[2].contains("in total"));
    }

    #[tokio::test]
    async fn build_check_refuses_dependencies_and_sources_outside_the_policy() {
        let mut draft = valid();
        draft.dependencies = vec![DependencyRequest {
            name: "serde_jsom".into(),
            features: vec![],
        }];
        draft
            .files
            .insert("src/lib.rs".into(), "const K: &str = env!(\"K\");".into());
        draft
            .files
            .insert("tests/t.rs".into(), "unsafe fn f() {}".into());
        let found = BuildCheck.check(&draft).await.expect("ok");
        let found = messages(&found);
        assert!(
            found
                .iter()
                .any(|m| m.contains("\"serde_jsom\" is not on the allow-list")),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|m| m.contains("\"src/lib.rs\"") && m.contains("`env`")),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|m| m.contains("\"tests/t.rs\"") && m.contains("`unsafe`")),
            "{found:?}"
        );
    }

    #[tokio::test]
    async fn manifest_check() {
        let mut draft = valid();
        draft.files.remove("plugin.toml");
        assert!(ManifestCheck.check(&draft).await.expect("ok").is_empty());

        for bad in ["id = ", "name = \"x\"", "id = \" \"", "id = 3"] {
            draft.files.insert("plugin.toml".into(), bad.into());
            let found = ManifestCheck.check(&draft).await.expect("ok");
            assert_eq!(found.len(), 1, "{bad}: {found:?}");
            assert!(found[0].is_error());
        }

        draft.files.insert(
            "plugin.toml".into(),
            "id = \"x\"\ncapabilities = [\"log\", \"kv\"]".into(),
        );
        draft.requested_capabilities = vec![
            CapabilityRequest {
                capability: "log".into(),
                reason: "r".into(),
            },
            CapabilityRequest {
                capability: "config:read".into(),
                reason: "r".into(),
            },
        ];
        let found = messages(&ManifestCheck.check(&draft).await.expect("ok"));
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("declares capability \"kv\""));
        assert!(found[1].contains("requests capability \"config:read\""));
        assert_eq!(draft.capability_names(), ["log", "config:read"]);

        // A differently shaped `capabilities` is left to the real manifest validation.
        draft.files.insert(
            "plugin.toml".into(),
            "id = \"x\"\ncapabilities = [1]".into(),
        );
        assert!(ManifestCheck.check(&draft).await.expect("ok").is_empty());
    }

    #[tokio::test]
    async fn capability_check() {
        let request = |capability: &str, reason: &str| CapabilityRequest {
            capability: capability.into(),
            reason: reason.into(),
        };
        let mut draft = valid();
        draft.requested_capabilities = vec![request("log", "writes log lines")];
        assert!(CapabilityCheck.check(&draft).await.expect("ok").is_empty());
        draft.requested_capabilities =
            vec![request("log", "a"), request(" log", " "), request("", "b")];
        let found = messages(&CapabilityCheck.check(&draft).await.expect("ok"));
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found[0].contains("more than once"));
        assert!(found[1].contains("needs a reason"));
        assert!(found[2].contains("empty name"));
    }

    #[test]
    fn diagnostics_display() {
        assert_eq!(
            Diagnostic::error(Some("a.rs"), "bad").to_string(),
            "error: \"a.rs\": bad"
        );
        let warning = Diagnostic::warning(None, "meh");
        assert_eq!(warning.to_string(), "warning: meh");
        assert!(!warning.is_error());
    }
}
