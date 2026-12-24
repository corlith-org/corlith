//! `preview.changes` (ARCHITECTURE "Preview environments"): asked at a preview, what was changed
//! there since it was made. An agent that works in one reads its own changes with it. Comparing
//! with the live site, and bringing anything there, is the operator's and is no tool.

use async_trait::async_trait;
use corlith_core::Result;
use corlith_tools::{CliShape, Definition, Effect, Stability, Tool};
use schemars::JsonSchema;
use serde::Serialize;

use super::defs::Nothing;
use super::{Invoker, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::preview::compare::Change;

/// Who reads content; configuration is told to who administers it.
const CONTENT_VIEW: &str = "content.view_published";

/// The tool of this file, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry.with(PreviewChanges)
}

const PREVIEW_CHANGES_TOOL: Definition = Definition {
    name: "preview.changes",
    summary: "What was changed in this preview since it was made: which items the caller may view, which of their fields it may see, and which configuration it administers. Names only, no values. At a site that is no preview `preview` is null and nothing is named. An item deleted in the preview is not named here.",
    permissions: &[CONTENT_VIEW],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("changes"),
        ..CliShape::words(&["preview", "changes"])
    },
    not_on: &[],
};

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Changes {
    /// What the preview is called (`null`: this site is none).
    preview: Option<String>,
    changes: Vec<Change>,
}

struct PreviewChanges;

#[async_trait]
impl Tool<AppContext, Invoker> for PreviewChanges {
    type Input = Nothing;
    type Output = Changes;
    type Plan = Changes;

    fn definition(&self) -> &'static Definition {
        &PREVIEW_CHANGES_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, _: Nothing) -> Result<Changes> {
        let (preview, changes) = site.preview_changes().await?.unzip();
        Ok(Changes {
            preview,
            changes: changes.unwrap_or_default(),
        })
    }

    async fn commit(&self, _: &Writes<'_>, changes: Changes) -> Result<Changes> {
        Ok(changes)
    }

    fn text(&self, output: &Changes) -> Vec<String> {
        if output.preview.is_none() {
            return vec!["This site is not a preview.".to_owned()];
        }
        if output.changes.is_empty() {
            return vec!["Nothing was changed since this preview was made.".to_owned()];
        }
        output.changes.iter().map(ToString::to_string).collect()
    }
}
