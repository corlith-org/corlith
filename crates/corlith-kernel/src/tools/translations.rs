//! The interface's wording (ARCHITECTURE "Tools"): how much of it each language of the site has,
//! one language's written out for a translator, and a translated file read back as the site's
//! overrides ([`crate::language::exchange`]).

use std::collections::BTreeMap;

use async_trait::async_trait;
use corlith_core::{Error, Result};
use corlith_tools::{CliShape, Definition, Effect, Files, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::defs::said;
use super::{Change, Invoker, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::language::exchange::{self, Changed, Which};
use crate::language::interface::{INTERFACE_OVERRIDE, OVERRIDES_UPDATE};

/// Every tool of this file, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry.with(Status)?.with(Export)?.with_preview(Import)
}

const STATUS_TOOL: Definition = Definition {
    name: "translations.status",
    summary: "How much of the interface each language of the site has wording for, and how much of it the site words itself.",
    permissions: &[INTERFACE_OVERRIDE],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("languages"),
        ..CliShape::words(&["translations", "status"])
    },
    not_on: &[],
};

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct StatusInput {
    /// Only this language, by its code (`fr`).
    language: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct LanguageRow {
    language: String,
    name: String,
    /// The messages of the interface.
    messages: u64,
    /// Those with a wording in the language, installed or the site's own.
    worded: u64,
    /// Those shown in English for want of one.
    missing: u64,
    /// Those the site words itself.
    overrides: u64,
    /// Overrides of messages nothing installed has any more.
    stale: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Languages {
    languages: Vec<LanguageRow>,
}

fn size(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

struct Status;

#[async_trait]
impl Tool<AppContext, Invoker> for Status {
    type Input = StatusInput;
    type Output = Languages;
    type Plan = Languages;

    fn definition(&self) -> &'static Definition {
        &STATUS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: StatusInput) -> Result<Languages> {
        let mut known = site.languages().await?;
        if let Some(only) = &input.language {
            known.retain(|(code, _)| code == only);
            if known.is_empty() {
                return Err(Error::not_found(format!("language `{only}`")));
            }
        }
        let mut languages = Vec::new();
        for (language, name) in known {
            let wording = site.wording(&language).await?;
            let (messages, missing) = (wording.english.len(), wording.missing().count());
            languages.push(LanguageRow {
                language,
                name,
                messages: size(messages),
                worded: size(messages.saturating_sub(missing)),
                missing: size(missing),
                overrides: size(wording.overrides.len()),
                stale: size(wording.stale().count()),
            });
        }
        Ok(Languages { languages })
    }

    async fn commit(&self, _: &Writes<'_>, languages: Languages) -> Result<Languages> {
        Ok(languages)
    }

    fn text(&self, output: &Languages) -> Vec<String> {
        output
            .languages
            .iter()
            .map(|row| {
                format!(
                    "{} ({}): {} of {} messages worded, {} missing, {} by the site{}",
                    row.language,
                    row.name,
                    row.worded,
                    row.messages,
                    row.missing,
                    row.overrides,
                    if row.stale == 0 {
                        String::new()
                    } else {
                        format!(" ({} of messages that are gone)", row.stale)
                    }
                )
            })
            .collect()
    }
}

const EXPORT_TOOL: Definition = Definition {
    name: "translations.export",
    summary: "Write the interface's wording in one language to a file for a translator, each message under its English text.",
    cli: CliShape {
        positional: &["language"],
        files: Files::TextOut("catalogue"),
        ..CliShape::words(&["translations", "export"])
    },
    ..STATUS_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportInput {
    /// The language's code (`fr`).
    language: String,
    /// Which messages: all (unless given), missing or overrides.
    which: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Exported {
    language: String,
    /// How many messages it holds.
    messages: u64,
    /// The file, in Fluent syntax.
    catalogue: String,
}

struct Export;

#[async_trait]
impl Tool<AppContext, Invoker> for Export {
    type Input = ExportInput;
    type Output = Exported;
    type Plan = Exported;

    fn definition(&self) -> &'static Definition {
        &EXPORT_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ExportInput) -> Result<Exported> {
        let which = match &input.which {
            None => Which::All,
            Some(name) => Which::ALL
                .into_iter()
                .find(|which| which.as_str() == name)
                .ok_or_else(|| Error::invalid("which", "it is all, missing or overrides"))?,
        };
        let (catalogue, messages) = site
            .wording(&input.language)
            .await?
            .file(&input.language, which);
        Ok(Exported {
            language: input.language,
            messages,
            catalogue,
        })
    }

    async fn commit(&self, _: &Writes<'_>, exported: Exported) -> Result<Exported> {
        Ok(exported)
    }

    fn text(&self, output: &Exported) -> Vec<String> {
        vec![format!(
            "Wrote {} messages of {}",
            output.messages, output.language
        )]
    }
}

const IMPORT_TOOL: Definition = Definition {
    name: "translations.import",
    summary: "Read a translated file of the interface's wording: what it words otherwise than the installed catalogues becomes the site's own wording.",
    authority: true,
    effect: Effect::Write,
    audit: Some(OVERRIDES_UPDATE.name()),
    cli: CliShape {
        positional: &["language"],
        files: Files::TextIn("catalogue"),
        ..CliShape::words(&["translations", "import"])
    },
    ..STATUS_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportInput {
    /// The language's code (`fr`).
    language: String,
    /// The file, in Fluent syntax, as `translations.export` writes it.
    catalogue: String,
    /// Also drop the site's own wording of messages the file does not have.
    #[serde(default)]
    replace: bool,
}

pub(super) struct ImportPlan {
    language: String,
    texts: BTreeMap<String, String>,
    replace: bool,
    /// What it would change, as the wording is now.
    changed: Changed,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Imported {
    language: String,
    /// Messages the site words itself since (in a dry run: would word).
    added: u64,
    altered: u64,
    /// Messages back at the installed wording.
    removed: u64,
    /// Whether it was only a dry run: the wording is as it was.
    dry_run: bool,
}

fn imported(language: &str, changed: Changed, dry_run: bool) -> Imported {
    Imported {
        language: language.to_owned(),
        added: changed.added,
        altered: changed.altered,
        removed: changed.removed,
        dry_run,
    }
}

struct Import;

#[async_trait]
impl Tool<AppContext, Invoker> for Import {
    type Input = ImportInput;
    type Output = Imported;
    type Plan = ImportPlan;

    fn definition(&self) -> &'static Definition {
        &IMPORT_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ImportInput) -> Result<ImportPlan> {
        let texts = exchange::read(&input.catalogue)?;
        let changed = site
            .wording(&input.language)
            .await?
            .changed_by(&texts, input.replace);
        Ok(ImportPlan {
            language: input.language,
            texts,
            replace: input.replace,
            changed,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: ImportPlan) -> Result<Imported> {
        // Nothing to store, and so nothing to record.
        let changed = if plan.changed.any() {
            site.import_wording(&plan.language, &plan.texts, plan.replace)
                .await?
        } else {
            plan.changed
        };
        Ok(imported(&plan.language, changed, false))
    }

    fn text(&self, output: &Imported) -> Vec<String> {
        said(
            vec![format!(
                "{}: {} added, {} altered, {} back at the installed wording",
                output.language, output.added, output.altered, output.removed
            )],
            output.dry_run,
        )
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for Import {
    fn preview(&self, plan: &ImportPlan) -> Imported {
        imported(&plan.language, plan.changed, true)
    }

    async fn rehearse(&self, site: &Reads<'_>, plan: &ImportPlan) -> Result<()> {
        site.rehearse_change(Change::Wording {
            language: &plan.language,
            texts: &plan.texts,
            replace: plan.replace,
        })
        .await
    }
}
