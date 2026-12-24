//! Content types as whoever writes content needs them, and made-up items to try a site out with
//! (ARCHITECTURE "Content tools", [`crate::describe`]).

use async_trait::async_trait;
use corlith_core::{Error, Result};
use corlith_entity::Subtype;
use corlith_tools::{CliShape, Definition, Effect, Front, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::defs::said;
use super::{Invoker, NewItemRequest, Reads, Tools, Writes};
use crate::context::AppContext;

/// What writing items needs beside each item's own permissions.
const ADMIN_ACCESS: &str = crate::items::ADMIN_ACCESS;
/// The most items one call makes.
const MAX_SAMPLES: u32 = 50;
/// Items it makes unless asked.
const DEFAULT_SAMPLES: u32 = 5;

/// Every tool of this file, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry.with(ContentDescribe)?.with_preview(ContentSample)
}

const CONTENT_DESCRIBE_TOOL: Definition = Definition {
    name: "content.describe",
    summary: "Describe the content types and term sets you may write in: each field your entry form offers, with the JSON schema of its value and an example, as content.create and content.update take them.",
    permissions: &[ADMIN_ACCESS],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        rows: Some("types"),
        ..CliShape::words(&["content", "describe"])
    },
    not_on: &[],
};

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DescribeInput {
    /// Only this content type or term set, e.g. `article`.
    #[serde(rename = "type")]
    item_type: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct TypeDescription {
    /// The content type or term set, as `type` takes it.
    #[serde(rename = "type")]
    name: String,
    /// `content` (the `content` tools) or `term` (the `term` tools).
    kind: String,
    label: String,
    description: String,
    /// Whether you may create items of it.
    may_create: bool,
    /// Whether its items move through review stages before they are published.
    staged: bool,
    /// The fields `fields` may name. The title is beside them, always required.
    fields: Vec<FieldDescription>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct FieldDescription {
    name: String,
    label: String,
    field_type: String,
    /// What the form says about it.
    help: String,
    required: bool,
    /// Whether each translation has its own value.
    per_language: bool,
    /// The JSON schema of its value.
    value: Value,
    /// A value of that shape; `null` for one that names something of the site.
    example: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Descriptions {
    types: Vec<TypeDescription>,
}

struct ContentDescribe;

#[async_trait]
impl Tool<AppContext, Invoker> for ContentDescribe {
    type Input = DescribeInput;
    type Output = Descriptions;
    type Plan = Descriptions;

    fn definition(&self) -> &'static Definition {
        &CONTENT_DESCRIBE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: DescribeInput) -> Result<Descriptions> {
        let mut types = Vec::new();
        for kind in [crate::CONTENT, crate::terms::TERM] {
            for subtype in site.item_types(kind).await? {
                if input
                    .item_type
                    .as_ref()
                    .is_some_and(|only| only != subtype.name.as_str())
                {
                    continue;
                }
                let described = site.described_type(&subtype).await?;
                types.push(TypeDescription {
                    name: described.name,
                    kind: described.entity_type,
                    label: described.label,
                    description: described.description,
                    may_create: described.may_create,
                    staged: described.staged,
                    fields: described
                        .fields
                        .into_iter()
                        .map(|field| FieldDescription {
                            name: field.name,
                            label: field.label,
                            field_type: field.field_type,
                            help: field.help,
                            required: field.required,
                            per_language: field.per_language,
                            value: field.value,
                            example: field.example,
                        })
                        .collect(),
                });
            }
        }
        match input.item_type {
            Some(name) if types.is_empty() => {
                Err(Error::not_found(format!("content type `{name}`")))
            }
            _ => Ok(Descriptions { types }),
        }
    }

    async fn commit(&self, _: &Writes<'_>, types: Descriptions) -> Result<Descriptions> {
        Ok(types)
    }

    fn text(&self, output: &Descriptions) -> Vec<String> {
        let mut lines = Vec::new();
        for found in &output.types {
            lines.push(format!(
                "{} ({}, {}){}{}",
                found.name,
                found.label,
                found.kind,
                if found.staged {
                    ", with review stages"
                } else {
                    ""
                },
                if found.may_create {
                    ""
                } else {
                    ", you may not create"
                },
            ));
            for field in &found.fields {
                lines.push(format!(
                    "  {} ({}){}: {}",
                    field.name,
                    field.field_type,
                    if field.required { ", required" } else { "" },
                    if field.example.is_null() {
                        field.label.clone()
                    } else {
                        format!("{}, such as {}", field.label, field.example)
                    }
                ));
            }
        }
        lines
    }
}

/// Why made-up items are made from the command line only.
const DEVELOPERS_OWN: &str = "it fills a site under development with made-up items, which whoever develops it does on its machine";

const CONTENT_SAMPLE_TOOL: Definition = Definition {
    name: "content.sample",
    summary: "Create made-up items of a content type, to try a site under development out (refused in production unless --allow-production is given).",
    effect: Effect::Write,
    idempotent: false,
    revisions: true,
    cli: CliShape {
        positional: &["type"],
        ..CliShape::words(&["content", "sample"])
    },
    not_on: &[(Front::Api, DEVELOPERS_OWN), (Front::Agent, DEVELOPERS_OWN)],
    ..CONTENT_DESCRIBE_TOOL
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SampleInput {
    /// The content type, e.g. `article`.
    #[serde(rename = "type")]
    item_type: String,
    /// How many (5 unless given, 50 at most).
    count: Option<u32>,
    /// Publish them (not for a type with review stages).
    #[serde(default)]
    published: bool,
    /// Also on a site that runs in production.
    #[serde(default)]
    allow_production: bool,
}

pub(super) struct SamplePlan {
    subtype: Subtype,
    published: bool,
    /// Each item's title and values.
    items: Vec<(String, Map<String, Value>)>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Sampled {
    #[serde(rename = "type")]
    item_type: String,
    /// The ids of the items made (none in a dry run).
    items: Vec<String>,
    /// How many were (in a dry run: would be) made.
    count: u64,
    published: bool,
    /// Whether it was only a dry run: nothing was made.
    dry_run: bool,
}

struct ContentSample;

#[async_trait]
impl Tool<AppContext, Invoker> for ContentSample {
    type Input = SampleInput;
    type Output = Sampled;
    type Plan = SamplePlan;

    fn definition(&self) -> &'static Definition {
        &CONTENT_SAMPLE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: SampleInput) -> Result<SamplePlan> {
        if site.in_production() && !input.allow_production {
            return Err(Error::invalid(
                "allow_production",
                "this site runs in production, where made-up items are not made unless you say so",
            ));
        }
        let count = input.count.unwrap_or(DEFAULT_SAMPLES);
        if !(1..=MAX_SAMPLES).contains(&count) {
            return Err(Error::invalid(
                "count",
                format!("it is from 1 to {MAX_SAMPLES}"),
            ));
        }
        let subtype = site.item_type(crate::CONTENT, &input.item_type).await?;
        if input.published && site.staged(&subtype).await? {
            return Err(Error::invalid("published", crate::stages::needs_a_move()));
        }
        let mut items = Vec::new();
        for number in 1..=count {
            let title = format!("{} {number} (sample)", subtype.label);
            let values = site
                .sample_values(&subtype, usize::try_from(number).unwrap_or(1))
                .await?;
            // Every check of the save, nothing written.
            site.new_item(&subtype, title.clone(), values.clone(), input.published)
                .await?;
            items.push((title, values));
        }
        Ok(SamplePlan {
            subtype,
            published: input.published,
            items,
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: SamplePlan) -> Result<Sampled> {
        let mut items = Vec::new();
        for (title, fields) in plan.items {
            let made = site
                .create_item(NewItemRequest {
                    entity_type: plan.subtype.entity_type.to_string(),
                    subtype: plan.subtype.name.to_string(),
                    title,
                    fields,
                    published: plan.published,
                    key: None,
                })
                .await?;
            items.push(made.id.to_string());
        }
        Ok(Sampled {
            item_type: plan.subtype.name.to_string(),
            count: u64::try_from(items.len()).unwrap_or(u64::MAX),
            items,
            published: plan.published,
            dry_run: false,
        })
    }

    fn text(&self, output: &Sampled) -> Vec<String> {
        let state = if output.published {
            "published"
        } else {
            "unpublished"
        };
        let verb = if output.dry_run {
            "would be made"
        } else {
            "made"
        };
        said(
            vec![format!(
                "{} {state} items of {} {verb}",
                output.count, output.item_type
            )],
            output.dry_run,
        )
        .into_iter()
        .chain(output.items.iter().cloned())
        .collect()
    }
}

impl Preview<AppContext, Invoker> for ContentSample {
    fn preview(&self, plan: &SamplePlan) -> Sampled {
        Sampled {
            item_type: plan.subtype.name.to_string(),
            items: Vec::new(),
            count: u64::try_from(plan.items.len()).unwrap_or(u64::MAX),
            published: plan.published,
            dry_run: true,
        }
    }
}
