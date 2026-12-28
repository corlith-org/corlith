//! The tools of the image renditions (ARCHITECTURE "Tools"): the renditions in force and where
//! each is used, one added, changed and removed — what the administration's page **Image
//! renditions** does, through the same function ([`crate::renditions::change`]) and the same
//! permission (`media.administer`), which asks for no step-up there and asks for none here. Each
//! change is recorded as `media.renditions.update` and can be undone from the audit log.
//!
//! A change is made to the rendition as the plan read it: one changed meanwhile is a conflict.

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result, msg};
use corlith_media::rendition::{ImageRendition, Operation};
use corlith_tools::{CliShape, Definition, Effect, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::defs::{Nothing, said};
use super::{Invoker, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::governance::actions;
use crate::media::MEDIA_ADMINISTER;
use crate::renditions::{Change, Use};

/// Every tool of this file, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry
        .with(RenditionList)?
        .with_preview(RenditionAdd)?
        .with_preview(RenditionChange)?
        .with_preview(RenditionRemove)
}

const ADD_TOOL: Definition = Definition {
    name: "media.add_rendition",
    summary: "Add an image rendition: a copy of every picture in another size or format, made in the background. Refused when the name is in use, or where the server's settings file decides the renditions.",
    permissions: &[MEDIA_ADMINISTER],
    authority: false,
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::MEDIA_RENDITIONS_UPDATE.name()),
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["name"],
        renamed: &[("operations", "operation")],
        ..CliShape::words(&["media", "renditions", "add"])
    },
    not_on: &[],
};

const CHANGE_TOOL: Definition = Definition {
    name: "media.change_rendition",
    summary: "Change an image rendition: what is given replaces what it has, and everything else stays. The copies made before are removed and made anew.",
    idempotent: true,
    cli: CliShape {
        command: &["media", "renditions", "change"],
        ..ADD_TOOL.cli
    },
    ..ADD_TOOL
};

const REMOVE_TOOL: Definition = Definition {
    name: "media.remove_rendition",
    summary: "Remove an image rendition and the copies made with it; the pictures stay. Refused while a presentation or an entry form names it. Destructive: confirmed, never run for an API token and not offered to agents.",
    effect: Effect::Destructive,
    cli: CliShape {
        positional: &["name"],
        ..CliShape::words(&["media", "renditions", "remove"])
    },
    ..ADD_TOOL
};

const LIST_TOOL: Definition = Definition {
    name: "media.list_renditions",
    summary: "The site's image renditions: how each is made, and which presentations and entry forms name it.",
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    cli: CliShape {
        rows: Some("renditions"),
        ..CliShape::words(&["media", "renditions", "list"])
    },
    ..ADD_TOOL
};

/// One step of the making of a copy.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Step {
    /// `scale` (fit inside the size, keeping the shape; `width`, `height` or both),
    /// `scale_and_crop` (fill the size, keeping the shape, and cut off the rest), `crop` (cut
    /// out at most the size) or `resize` (exactly the size, whatever the shape).
    op: String,
    /// In pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    /// In pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
    /// `scale` only: also enlarge a smaller picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    upscale: Option<bool>,
    /// `crop` only, what is kept: `center` (unless given), `top_left`, `top` or `bottom`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AddInput {
    /// Its key, e.g. `card`.
    name: String,
    /// What the administration calls it (the name unless given).
    #[serde(default)]
    label: Option<String>,
    /// How a copy is made, step by step.
    operations: Vec<Step>,
    /// `jpeg`, `png`, `gif` or `webp` (the picture's own unless given).
    #[serde(default)]
    image_format: Option<String>,
    /// Of a JPEG, 1 to 100 (82 unless given).
    #[serde(default)]
    quality: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ChangeInput {
    /// The rendition, by its key.
    name: String,
    /// What the administration calls it.
    #[serde(default)]
    label: Option<String>,
    /// How a copy is made: these steps in place of the ones it has.
    #[serde(default)]
    operations: Option<Vec<Step>>,
    /// `jpeg`, `png`, `gif` or `webp`.
    #[serde(default)]
    image_format: Option<String>,
    /// Keep each picture's own format.
    #[serde(default)]
    own_format: bool,
    /// Of a JPEG, 1 to 100.
    #[serde(default)]
    quality: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct NameInput {
    /// The rendition, by its key.
    name: String,
}

/// `value` as the stored form reads it, else what is wrong with it, under `field`.
fn read<T: serde::de::DeserializeOwned>(field: &str, value: serde_json::Value) -> Result<T> {
    serde_json::from_value(value)
        .map_err(|error| Error::invalid(field, msg!("tools-bad-input", detail = error.to_string())))
}

fn operations(steps: &[Step]) -> Result<Vec<Operation>> {
    read("operations", json!(steps))
}

impl AddInput {
    fn rendition(self) -> Result<ImageRendition> {
        let name: Identifier = read("name", json!(self.name.trim()))?;
        let mut made = ImageRendition::new(name, operations(&self.operations)?);
        if let Some(label) = self.label {
            label.trim().clone_into(&mut made.label);
        }
        made.format = read("image_format", json!(self.image_format))?;
        if let Some(quality) = self.quality {
            made.quality = quality;
        }
        Ok(made)
    }
}

impl ChangeInput {
    /// `base` with what is given in place of what it has.
    fn changed(self, base: &ImageRendition) -> Result<ImageRendition> {
        let mut after = base.clone();
        if self.own_format && self.image_format.is_some() {
            return Err(Error::invalid(
                "own_format",
                "not together with an `image_format`",
            ));
        }
        if let Some(label) = self.label {
            label.trim().clone_into(&mut after.label);
        }
        if let Some(steps) = &self.operations {
            after.operations = operations(steps)?;
        }
        if self.own_format {
            after.format = None;
        } else if self.image_format.is_some() {
            after.format = read("image_format", json!(self.image_format))?;
        }
        if let Some(quality) = self.quality {
            after.quality = quality;
        }
        Ok(after)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RenditionRow {
    name: String,
    label: String,
    /// How a copy is made, step by step.
    operations: Vec<Step>,
    /// `null`: the picture's own.
    image_format: Option<String>,
    quality: u8,
    /// The presentations and entry forms that name it: `type.subtype: name (field)`.
    used: Vec<String>,
}

fn step(operation: &Operation) -> Step {
    let (op, width, height, upscale, anchor) = match *operation {
        Operation::Scale {
            width,
            height,
            upscale,
        } => ("scale", width, height, Some(upscale), None),
        Operation::Resize { width, height } => ("resize", Some(width), Some(height), None, None),
        Operation::ScaleAndCrop { width, height } => {
            ("scale_and_crop", Some(width), Some(height), None, None)
        }
        Operation::Crop {
            width,
            height,
            anchor,
        } => ("crop", Some(width), Some(height), None, word(anchor)),
    };
    Step {
        op: op.to_owned(),
        width,
        height,
        upscale,
        anchor,
    }
}

/// How the stored form spells `value`.
fn word(value: impl Serialize) -> Option<String> {
    json!(value).as_str().map(ToOwned::to_owned)
}

fn row(rendition: &ImageRendition, uses: &[Use]) -> RenditionRow {
    RenditionRow {
        name: rendition.name.to_string(),
        label: rendition.label.clone(),
        operations: rendition.operations.iter().map(step).collect(),
        image_format: rendition.format.and_then(word),
        quality: rendition.quality,
        used: uses.iter().map(Use::place).collect(),
    }
}

/// The steps in words: `scale 800×auto`.
fn steps_text(steps: &[Step]) -> String {
    let side = |side: Option<u32>| side.map_or_else(|| "auto".to_owned(), |side| side.to_string());
    steps
        .iter()
        .map(|step| format!("{} {}×{}", step.op, side(step.width), side(step.height)))
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RenditionRows {
    renditions: Vec<RenditionRow>,
    /// The server's settings file decides them, so they are not changed here.
    fixed: bool,
}

struct RenditionList;

#[async_trait]
impl Tool<AppContext, Invoker> for RenditionList {
    type Input = Nothing;
    type Output = RenditionRows;
    type Plan = RenditionRows;

    fn definition(&self) -> &'static Definition {
        &LIST_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<RenditionRows> {
        let held = site.renditions_in_force().await?;
        Ok(RenditionRows {
            renditions: held
                .renditions
                .iter()
                .map(|one| {
                    let uses = held.uses.get(one.name.as_str());
                    row(one, uses.map_or(&[], Vec::as_slice))
                })
                .collect(),
            fixed: held.fixed,
        })
    }

    async fn commit(&self, _: &Writes<'_>, rows: RenditionRows) -> Result<RenditionRows> {
        Ok(rows)
    }

    fn text(&self, output: &RenditionRows) -> Vec<String> {
        let mut lines: Vec<String> = output
            .renditions
            .iter()
            .map(|row| {
                let used = if row.used.is_empty() {
                    "not used".to_owned()
                } else {
                    format!("used by {}", row.used.join("; "))
                };
                format!(
                    "{} ({}): {}, {used}",
                    row.name,
                    row.label,
                    steps_text(&row.operations)
                )
            })
            .collect();
        if lines.is_empty() {
            lines.push("No image renditions.".to_owned());
        }
        if output.fixed {
            lines.push("The server's settings file decides them.".to_owned());
        }
        lines
    }
}

/// What was added, changed or removed, or — in a dry run — would be.
#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RenditionMade {
    /// `added`, `changed` or `removed`.
    outcome: String,
    /// Nothing was changed: this is what would be.
    dry_run: bool,
    name: String,
    label: String,
    /// How a copy is made, step by step.
    operations: Vec<Step>,
    /// `null`: the picture's own.
    image_format: Option<String>,
    quality: u8,
}

fn made(rendition: &ImageRendition, outcome: &str, dry_run: bool) -> RenditionMade {
    let row = row(rendition, &[]);
    RenditionMade {
        outcome: outcome.to_owned(),
        dry_run,
        name: row.name,
        label: row.label,
        operations: row.operations,
        image_format: row.image_format,
        quality: row.quality,
    }
}

fn made_text(output: &RenditionMade) -> Vec<String> {
    said(
        vec![format!(
            "Rendition {} ({}), {}: {}",
            output.name,
            output.label,
            steps_text(&output.operations),
            output.outcome
        )],
        output.dry_run,
    )
}

struct RenditionAdd;

#[async_trait]
impl Tool<AppContext, Invoker> for RenditionAdd {
    type Input = AddInput;
    type Output = RenditionMade;
    type Plan = ImageRendition;

    fn definition(&self) -> &'static Definition {
        &ADD_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: AddInput) -> Result<ImageRendition> {
        let rendition = input.rendition()?;
        site.rendition_change_fits(Change::Add(rendition.clone()))
            .await?;
        Ok(rendition)
    }

    async fn commit(&self, site: &Writes<'_>, rendition: ImageRendition) -> Result<RenditionMade> {
        site.change_renditions(None, Change::Add(rendition.clone()))
            .await?;
        Ok(made(&rendition, "added", false))
    }

    fn text(&self, output: &RenditionMade) -> Vec<String> {
        made_text(output)
    }
}

impl Preview<AppContext, Invoker> for RenditionAdd {
    fn preview(&self, rendition: &ImageRendition) -> RenditionMade {
        made(rendition, "added", true)
    }
}

/// What a change of `rendition` stands on: the whole of it.
fn stands_on(rendition: &ImageRendition) -> String {
    format!("rendition {}", super::digest(&json!(rendition).to_string()))
}

/// A rendition to change: as the plan read it, and as it would be.
pub(super) struct ChangePlan {
    base: ImageRendition,
    after: ImageRendition,
}

struct RenditionChange;

#[async_trait]
impl Tool<AppContext, Invoker> for RenditionChange {
    type Input = ChangeInput;
    type Output = RenditionMade;
    type Plan = ChangePlan;

    fn definition(&self) -> &'static Definition {
        &CHANGE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ChangeInput) -> Result<ChangePlan> {
        let base = site.rendition(&input.name).await?;
        let after = input.changed(&base)?;
        site.rendition_change_fits(Change::Replace(after.clone()))
            .await?;
        Ok(ChangePlan { base, after })
    }

    async fn commit(&self, site: &Writes<'_>, plan: ChangePlan) -> Result<RenditionMade> {
        site.change_renditions(Some(&plan.base), Change::Replace(plan.after.clone()))
            .await?;
        Ok(made(&plan.after, "changed", false))
    }

    fn text(&self, output: &RenditionMade) -> Vec<String> {
        made_text(output)
    }
}

impl Preview<AppContext, Invoker> for RenditionChange {
    fn preview(&self, plan: &ChangePlan) -> RenditionMade {
        made(&plan.after, "changed", true)
    }

    fn footing(&self, plan: &ChangePlan) -> String {
        stands_on(&plan.base)
    }
}

struct RenditionRemove;

#[async_trait]
impl Tool<AppContext, Invoker> for RenditionRemove {
    type Input = NameInput;
    type Output = RenditionMade;
    type Plan = ImageRendition;

    fn definition(&self) -> &'static Definition {
        &REMOVE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: NameInput) -> Result<ImageRendition> {
        let base = site.rendition(&input.name).await?;
        site.rendition_change_fits(Change::Remove(base.name.clone()))
            .await?;
        Ok(base)
    }

    async fn commit(&self, site: &Writes<'_>, base: ImageRendition) -> Result<RenditionMade> {
        site.change_renditions(Some(&base), Change::Remove(base.name.clone()))
            .await?;
        Ok(made(&base, "removed", false))
    }

    fn text(&self, output: &RenditionMade) -> Vec<String> {
        made_text(output)
    }
}

impl Preview<AppContext, Invoker> for RenditionRemove {
    fn preview(&self, base: &ImageRendition) -> RenditionMade {
        made(base, "removed", true)
    }

    fn footing(&self, base: &ImageRendition) -> String {
        stands_on(base)
    }
}
