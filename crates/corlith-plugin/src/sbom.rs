//! The optional software bill of materials a package carries (`sbom.cdx.json`).
//!
//! A package may include one CycloneDX JSON document listing the components (crates,
//! libraries) its `plugin.wasm` was built from. It is covered by the package signature
//! (signature version 2, see [`crate::package`]), so the list an administrator sees is the
//! one the publisher signed. How to produce it is in `docs/plugins/supply-chain.md`.
//!
//! The host does not trust the document's contents beyond its shape: it is size-capped,
//! must be a CycloneDX BOM of a supported spec version, every component must have a
//! plain-text name, and if it names the component it describes (`metadata.component`) that
//! must be this package's id and version. Only the summary in [`Sbom`] is kept; unknown
//! CycloneDX keys are ignored.

use corlith_core::{Error, Result};
use serde::Serialize;
use serde_json::Value;

use crate::manifest::Manifest;

/// Largest accepted SBOM file.
pub const MAX_SBOM_BYTES: usize = 2 * 1024 * 1024;
/// Most components one SBOM may list.
pub const MAX_COMPONENTS: usize = 10_000;
/// CycloneDX spec versions accepted.
pub const SPEC_VERSIONS: &[&str] = &["1.4", "1.5", "1.6"];
const MAX_TEXT: usize = 512;
const MAX_LICENSES: usize = 16;

/// What the host keeps of a package's SBOM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Sbom {
    /// CycloneDX spec version, e.g. `1.5`.
    pub spec_version: String,
    pub components: Vec<SbomComponent>,
}

/// One listed component.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SbomComponent {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Package URL, e.g. `pkg:cargo/serde@1.0.200`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purl: Option<String>,
    /// SPDX license ids, names or expressions, as listed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub licenses: Vec<String>,
}

fn invalid(message: impl Into<corlith_core::Text>) -> Error {
    Error::invalid("sbom", message)
}

/// A bounded, control-character-free string (so it cannot spoof an admin screen).
fn text(value: Option<&Value>, what: &str) -> Result<Option<String>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            if text.len() > MAX_TEXT
                || text.chars().any(|c| {
                    c.is_control()
                        || ('\u{202a}'..='\u{202e}').contains(&c)
                        || ('\u{2066}'..='\u{2069}').contains(&c)
                })
            {
                Err(invalid(format!(
                    "{what} must be at most {MAX_TEXT} bytes of plain text"
                )))
            } else {
                Ok(Some(text.clone()))
            }
        }
        Some(_) => Err(invalid(format!("{what} must be a string"))),
    }
}

impl Sbom {
    /// Validate SBOM bytes for the package described by `manifest`.
    pub fn parse(bytes: &[u8], manifest: &Manifest) -> Result<Self> {
        if bytes.len() > MAX_SBOM_BYTES {
            return Err(invalid(format!("the SBOM exceeds {MAX_SBOM_BYTES} bytes")));
        }
        let document: Value = serde_json::from_slice(bytes)
            .map_err(|error| invalid(format!("the SBOM is not valid JSON: {error}")))?;
        let Value::Object(document) = document else {
            return Err(invalid("the SBOM must be a JSON object"));
        };
        if document.get("bomFormat").and_then(Value::as_str) != Some("CycloneDX") {
            return Err(invalid(
                "the SBOM must be a CycloneDX document (`bomFormat`)",
            ));
        }
        let spec_version = document
            .get("specVersion")
            .and_then(Value::as_str)
            .filter(|version| SPEC_VERSIONS.contains(version))
            .ok_or_else(|| {
                invalid(format!(
                    "`specVersion` must be one of {}",
                    SPEC_VERSIONS.join(", ")
                ))
            })?
            .to_owned();
        if let Some(subject) = document.get("metadata").and_then(|m| m.get("component")) {
            let name = text(subject.get("name"), "metadata.component.name")?;
            let version = text(subject.get("version"), "metadata.component.version")?;
            if name.as_deref() != Some(manifest.id.as_str())
                || version.as_deref() != Some(manifest.version.to_string().as_str())
            {
                return Err(invalid(format!(
                    "the SBOM describes {} {}, not this package ({} {})",
                    name.unwrap_or_default(),
                    version.unwrap_or_default(),
                    manifest.id,
                    manifest.version
                )));
            }
        }
        let listed = match document.get("components") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) if items.len() <= MAX_COMPONENTS => items.clone(),
            Some(Value::Array(_)) => {
                return Err(invalid(format!(
                    "the SBOM lists more than {MAX_COMPONENTS} components"
                )));
            }
            Some(_) => return Err(invalid("`components` must be a list")),
        };
        let mut components = Vec::with_capacity(listed.len());
        for (index, item) in listed.iter().enumerate() {
            let what = format!("components[{index}]");
            if !item.is_object() {
                return Err(invalid(format!("{what} must be an object")));
            }
            let name = text(item.get("name"), &format!("{what}.name"))?
                .filter(|name| !name.trim().is_empty())
                .ok_or_else(|| invalid(format!("{what} has no name")))?;
            let version = text(item.get("version"), &format!("{what}.version"))?;
            let purl = text(item.get("purl"), &format!("{what}.purl"))?;
            if purl.as_ref().is_some_and(|purl| !purl.starts_with("pkg:")) {
                return Err(invalid(format!(
                    "{what}.purl must be a package URL (`pkg:`)"
                )));
            }
            components.push(SbomComponent {
                name,
                version,
                purl,
                licenses: licenses(item.get("licenses"), &what)?,
            });
        }
        Ok(Self {
            spec_version,
            components,
        })
    }
}

/// CycloneDX `licenses`: `[{"license": {"id" | "name"}}, {"expression": "..."}]`.
fn licenses(value: Option<&Value>, what: &str) -> Result<Vec<String>> {
    let items = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) if items.len() <= MAX_LICENSES => items,
        Some(_) => {
            return Err(invalid(format!(
                "{what}.licenses must be a list of at most {MAX_LICENSES}"
            )));
        }
    };
    let mut found = Vec::new();
    for item in items {
        let license = item.get("license");
        let named = text(item.get("expression"), &format!("{what}.licenses"))?
            .or(text(
                license.and_then(|l| l.get("id")),
                &format!("{what}.licenses"),
            )?)
            .or(text(
                license.and_then(|l| l.get("name")),
                &format!("{what}.licenses"),
            )?);
        found.extend(named);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn manifest() -> Manifest {
        Manifest::parse(
            b"id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\napi_version = \"0.2\"\n",
        )
        .expect("valid")
    }

    fn parse(document: &Value) -> Result<Sbom> {
        Sbom::parse(&serde_json::to_vec(document).expect("json"), &manifest())
    }

    fn valid() -> Value {
        json!({
            "bomFormat": "CycloneDX",
            "specVersion": "1.5",
            "metadata": { "component": { "type": "application", "name": "demo", "version": "1.0.0" } },
            "components": [
                { "type": "library", "name": "serde", "version": "1.0.200",
                  "purl": "pkg:cargo/serde@1.0.200",
                  "licenses": [ { "expression": "MIT OR Apache-2.0" } ] },
                { "type": "library", "name": "wit-bindgen",
                  "licenses": [ { "license": { "id": "Apache-2.0" } }, { "license": { "name": "Custom" } } ] }
            ],
            "unknownCycloneDxKey": { "ignored": true }
        })
    }

    #[test]
    fn a_cyclonedx_document_is_summarised() {
        let sbom = parse(&valid()).expect("valid");
        assert_eq!(sbom.spec_version, "1.5");
        assert_eq!(sbom.components.len(), 2);
        assert_eq!(sbom.components[0].licenses, ["MIT OR Apache-2.0"]);
        assert_eq!(sbom.components[1].licenses, ["Apache-2.0", "Custom"]);
        assert_eq!(sbom.components[1].version, None);
        assert!(
            serde_json::to_string(&sbom)
                .expect("json")
                .contains("serde")
        );
        // No component list at all is fine.
        assert!(
            parse(&json!({"bomFormat": "CycloneDX", "specVersion": "1.6"}))
                .expect("valid")
                .components
                .is_empty()
        );
    }

    #[test]
    fn malformed_or_misleading_documents_are_refused() {
        let with = |pointer: &str, value: Value| {
            let mut document = valid();
            *document.pointer_mut(pointer).expect("pointer") = value;
            document
        };
        for (document, needle) in [
            (json!([1]), "object"),
            (with("/bomFormat", json!("SPDX")), "CycloneDX"),
            (with("/specVersion", json!("1.2")), "specVersion"),
            (
                with("/metadata/component/name", json!("other")),
                "describes",
            ),
            (
                with("/metadata/component/version", json!("2.0.0")),
                "describes",
            ),
            (with("/components", json!({})), "list"),
            (with("/components/0", json!("serde")), "object"),
            (with("/components/0/name", json!("")), "no name"),
            (with("/components/0/name", json!(7)), "string"),
            (
                with("/components/0/name", json!("a\u{202e}b")),
                "plain text",
            ),
            (
                with("/components/0/name", json!("x".repeat(600))),
                "plain text",
            ),
            (
                with("/components/0/purl", json!("https://x")),
                "package URL",
            ),
            (with("/components/0/licenses", json!("MIT")), "licenses"),
        ] {
            let error = parse(&document).expect_err("refused").to_string();
            assert!(error.contains(needle), "{error} lacks {needle:?}");
        }
        let many: Vec<Value> = (0..=MAX_COMPONENTS).map(|_| json!({"name": "x"})).collect();
        assert!(parse(&with("/components", Value::Array(many))).is_err());
        assert!(Sbom::parse(b"{", &manifest()).is_err());
        assert!(Sbom::parse(&vec![b' '; MAX_SBOM_BYTES + 1], &manifest()).is_err());
    }
}
