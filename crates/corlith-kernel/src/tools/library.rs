//! The tool that reads the media library (ARCHITECTURE "Tools"): which files there are to use in an
//! item, as the library page shows them to the same person — every file with `media.administer`,
//! otherwise one's own. A file is named in a value by its id (`{"file_id": …}`), and whether an
//! item may use it is checked when the item is saved. Who a file belongs to is not said: that is
//! an account's.

use async_trait::async_trait;
use corlith_core::Result;
use corlith_tools::{CliShape, Definition, Effect, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Invoker, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::media::{LIBRARY_PAGE_SIZE, LibraryFile, MEDIA_UPLOAD};

/// The tool of this file, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry.with(MediaList)
}

const MEDIA_LIST_TOOL: Definition = Definition {
    name: "media.list",
    summary: "The files of the media library, newest first, 50 at a time: your own, or every file with `media.administer`. A value of an image field names one as `{\"file_id\": id, \"alt\": text}`, of a file field as `{\"file_id\": id, \"description\": text}`.",
    permissions: &[MEDIA_UPLOAD],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("files"),
        ..CliShape::words(&["media", "list"])
    },
    not_on: &[],
};

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct LibraryInput {
    /// Leave out this many of the newest: the `next_offset` of the page before.
    #[serde(default)]
    offset: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct FileRow {
    /// What a value names it by.
    id: String,
    filename: String,
    /// Its media type, e.g. `image/jpeg`.
    mime: String,
    /// In bytes.
    size: u64,
    /// Whether an image field takes it.
    image: bool,
    width: Option<u32>,
    height: Option<u32>,
    /// `public` or `private`.
    visibility: String,
}

impl From<LibraryFile> for FileRow {
    fn from(LibraryFile { file, .. }: LibraryFile) -> Self {
        Self {
            id: file.id.to_string(),
            filename: file.filename,
            mime: file.mime,
            size: file.size,
            image: file.image,
            width: file.width,
            height: file.height,
            visibility: file.visibility.as_str().to_owned(),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct FileRows {
    files: Vec<FileRow>,
    /// How many there are in all.
    total: u64,
    /// Where the next page begins (none: this is the last).
    next_offset: Option<u64>,
}

struct MediaList;

#[async_trait]
impl Tool<AppContext, Invoker> for MediaList {
    type Input = LibraryInput;
    type Output = FileRows;
    type Plan = FileRows;

    fn definition(&self) -> &'static Definition {
        &MEDIA_LIST_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: LibraryInput) -> Result<FileRows> {
        let offset = u64::from(input.offset.unwrap_or_default());
        let (files, total) = site.library(offset).await?;
        let next = offset + LIBRARY_PAGE_SIZE;
        Ok(FileRows {
            files: files.into_iter().map(FileRow::from).collect(),
            total,
            next_offset: (next < total).then_some(next),
        })
    }

    async fn commit(&self, _: &Writes<'_>, files: FileRows) -> Result<FileRows> {
        Ok(files)
    }

    fn text(&self, output: &FileRows) -> Vec<String> {
        if output.files.is_empty() {
            return vec!["No files.".to_owned()];
        }
        let mut lines: Vec<String> = output
            .files
            .iter()
            .map(|file| {
                let measures = match (file.width, file.height) {
                    (Some(width), Some(height)) => format!(", {width} x {height}"),
                    _ => String::new(),
                };
                format!(
                    "{} {} ({}{measures}, {} bytes, {})",
                    file.id, file.filename, file.mime, file.size, file.visibility
                )
            })
            .collect();
        if let Some(next) = output.next_offset {
            lines.push(format!(
                "{} in all; more with --offset {next}",
                output.total
            ));
        }
        lines
    }
}
