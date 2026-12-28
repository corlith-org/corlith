//! Links that share a preview of a content item (ARCHITECTURE "Tools"): the item's live links,
//! making one, and withdrawing one or all of them, by the rules of its page in the
//! administration ([`crate::editorial::share`]).

use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use corlith_core::{Error, Result};
use corlith_entity::Subtype;
use corlith_tools::{CliShape, Definition, Effect, Front, Preview, Stability, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::defs::said;
use super::{Invoker, Reads, Tools, Writes};
use crate::context::AppContext;
use crate::editorial::share::{Link, PUBLISHING_SHARE_PREVIEWS};
use crate::governance::actions;

/// Every tool of this file, added to `registry`.
pub(super) fn register(registry: Tools) -> Result<Tools> {
    registry
        .with(Links)?
        .with_preview(Share)?
        .with_preview(Withdraw)
}

/// Why no link is made on the command line.
const NEEDS_AN_ACCOUNT: &str =
    "a link ends with the account that made it, and the command line acts as none";

const LINKS_TOOL: Definition = Definition {
    name: "content.preview_links",
    summary: "The links that share a preview of an item now: who made each, until when it works, and whether anybody opened it. Never their addresses.",
    permissions: &[crate::items::ADMIN_ACCESS, PUBLISHING_SHARE_PREVIEWS],
    authority: false,
    effect: Effect::Read,
    idempotent: true,
    audit: None,
    revisions: false,
    stability: Stability::Experimental,
    cli: CliShape {
        positional: &["type", "id"],
        rows: Some("links"),
        ..CliShape::words(&["content", "preview-links"])
    },
    not_on: &[],
};

const SHARE_TOOL: Definition = Definition {
    name: "content.share_preview",
    summary: "Make a link that shows an item's newest version, which is not public, to anybody who has the link, until it ends, is withdrawn, or the version is published. It follows later saves. The address is answered this once.",
    effect: Effect::Write,
    idempotent: false,
    audit: Some(actions::CONTENT_PREVIEW_LINK.name()),
    cli: CliShape {
        positional: &["type", "id"],
        ..CliShape::words(&["content", "share-preview"])
    },
    not_on: &[(Front::Cli, NEEDS_AN_ACCOUNT)],
    ..LINKS_TOOL
};

const WITHDRAW_TOOL: Definition = Definition {
    name: "content.withdraw_preview_links",
    summary: "Withdraw one link that shares a preview of an item, or all of them, whoever made them. They show nothing from then on.",
    effect: Effect::Write,
    audit: Some(actions::CONTENT_PREVIEW_LINK.name()),
    cli: CliShape {
        positional: &["type", "id"],
        ..CliShape::words(&["content", "withdraw-preview-links"])
    },
    ..LINKS_TOOL
};

fn time(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// The item or translation the input names.
async fn named(
    site: &Reads<'_>,
    item_type: &str,
    id: &str,
    language: Option<&str>,
) -> Result<(Subtype, Uuid)> {
    let subtype = site.item_type(crate::CONTENT, item_type).await?;
    let item = site.item_id(&subtype, id).await?;
    let item = match language {
        Some(language) => site.version_in(&subtype, item, language).await?,
        None => item,
    };
    Ok((subtype, item))
}

// ---------------------------------------------------------------------------------------
// content.preview_links
// ---------------------------------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct LinksInput {
    /// The content type.
    #[serde(rename = "type")]
    item_type: String,
    /// The item's id, or `key:<its key>`.
    id: String,
    /// Its translation in this language instead of the item itself.
    #[serde(default)]
    language: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub(super) struct LinkRow {
    id: String,
    /// The account that made it.
    made_by: Option<String>,
    /// Whether it was made with an API token (an agent's, or the account's own).
    by_token: bool,
    made_at: String,
    until: String,
    /// When it was opened for the first time.
    first_opened_at: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct LinkRows {
    links: Vec<LinkRow>,
}

fn row(link: &Link, made_by: Option<String>) -> LinkRow {
    LinkRow {
        id: link.id.to_string(),
        made_by,
        by_token: link.made_with.is_some(),
        made_at: time(link.made_at),
        until: time(link.until),
        first_opened_at: link.first_used_at.map(time),
    }
}

struct Links;

#[async_trait]
impl Tool<AppContext, Invoker> for Links {
    type Input = LinksInput;
    type Output = LinkRows;
    type Plan = LinkRows;

    fn definition(&self) -> &'static Definition {
        &LINKS_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: LinksInput) -> Result<LinkRows> {
        let (subtype, id) =
            named(site, &input.item_type, &input.id, input.language.as_deref()).await?;
        let links = site.preview_links(&subtype, id).await?;
        let makers: Vec<Uuid> = links.iter().map(|link| link.made_by).collect();
        let names = site.usernames(&makers).await?;
        Ok(LinkRows {
            links: links
                .iter()
                .map(|link| row(link, names.get(&link.made_by).cloned()))
                .collect(),
        })
    }

    async fn commit(&self, _: &Writes<'_>, links: LinkRows) -> Result<LinkRows> {
        Ok(links)
    }

    fn text(&self, output: &LinkRows) -> Vec<String> {
        if output.links.is_empty() {
            return vec!["No link shares a preview of this item.".to_owned()];
        }
        output
            .links
            .iter()
            .map(|link| {
                format!(
                    "{}: by {}, until {}, {}",
                    link.id,
                    link.made_by.as_deref().unwrap_or("a deleted account"),
                    link.until,
                    match &link.first_opened_at {
                        Some(at) => format!("first opened {at}"),
                        None => "not opened yet".to_owned(),
                    }
                )
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------
// content.share_preview
// ---------------------------------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ShareInput {
    /// The content type.
    #[serde(rename = "type")]
    item_type: String,
    /// The item's id, or `key:<its key>`.
    id: String,
    /// Its translation in this language instead of the item itself.
    #[serde(default)]
    language: Option<String>,
    /// Days the link works: 7 unless given, at most what the site allows.
    #[serde(default)]
    days: Option<i64>,
}

pub(super) struct SharePlan {
    subtype: Subtype,
    id: Uuid,
    days: i64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct SharedLink {
    /// The link's id, to withdraw it by (none in a dry run).
    link: Option<String>,
    /// Its address, shown this once (none in a dry run). Whoever has it sees the item.
    address: Option<String>,
    until: Option<String>,
    days: i64,
    dry_run: bool,
}

struct Share;

#[async_trait]
impl Tool<AppContext, Invoker> for Share {
    type Input = ShareInput;
    type Output = SharedLink;
    type Plan = SharePlan;

    fn definition(&self) -> &'static Definition {
        &SHARE_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: ShareInput) -> Result<SharePlan> {
        let (subtype, id) =
            named(site, &input.item_type, &input.id, input.language.as_deref()).await?;
        let days = site.shareable_for(&subtype, id, input.days).await?;
        Ok(SharePlan { subtype, id, days })
    }

    async fn commit(&self, site: &Writes<'_>, plan: SharePlan) -> Result<SharedLink> {
        let made = site
            .share_preview(&plan.subtype, plan.id, plan.days)
            .await?;
        Ok(SharedLink {
            link: Some(made.link.id.to_string()),
            address: Some(made.address().to_owned()),
            until: Some(time(made.link.until)),
            days: plan.days,
            dry_run: false,
        })
    }

    fn text(&self, output: &SharedLink) -> Vec<String> {
        match (&output.address, &output.until) {
            (Some(address), Some(until)) => vec![
                format!("Shows the item to whoever has it, until {until}:"),
                address.clone(),
            ],
            _ => said(
                vec![format!(
                    "a link that works for {} days would be made.",
                    output.days
                )],
                true,
            ),
        }
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for Share {
    fn preview(&self, plan: &SharePlan) -> SharedLink {
        SharedLink {
            link: None,
            address: None,
            until: None,
            days: plan.days,
            dry_run: true,
        }
    }
}

// ---------------------------------------------------------------------------------------
// content.withdraw_preview_links
// ---------------------------------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct WithdrawInput {
    /// The content type.
    #[serde(rename = "type")]
    item_type: String,
    /// The item's id, or `key:<its key>`.
    id: String,
    /// Its translation in this language instead of the item itself.
    #[serde(default)]
    language: Option<String>,
    /// Only this link, by its id (every link of the item unless given).
    #[serde(default)]
    link: Option<String>,
}

pub(super) struct WithdrawPlan {
    subtype: Subtype,
    id: Uuid,
    link: Option<Uuid>,
    /// Live links it would withdraw.
    live: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Withdrawn {
    withdrawn: u64,
    dry_run: bool,
}

struct Withdraw;

#[async_trait]
impl Tool<AppContext, Invoker> for Withdraw {
    type Input = WithdrawInput;
    type Output = Withdrawn;
    type Plan = WithdrawPlan;

    fn definition(&self) -> &'static Definition {
        &WITHDRAW_TOOL
    }

    async fn plan(&self, site: &Reads<'_>, input: WithdrawInput) -> Result<WithdrawPlan> {
        let link = input
            .link
            .map(|link| {
                Uuid::try_parse(link.trim())
                    .map_err(|_| Error::invalid("link", "it is not the id of a link"))
            })
            .transpose()?;
        let (subtype, id) =
            named(site, &input.item_type, &input.id, input.language.as_deref()).await?;
        let links = site.preview_links(&subtype, id).await?;
        let live = links
            .iter()
            .filter(|live| link.is_none_or(|link| live.id == link))
            .count();
        Ok(WithdrawPlan {
            subtype,
            id,
            link,
            live: u64::try_from(live).unwrap_or(u64::MAX),
        })
    }

    async fn commit(&self, site: &Writes<'_>, plan: WithdrawPlan) -> Result<Withdrawn> {
        let withdrawn = site
            .withdraw_previews(&plan.subtype, plan.id, plan.link)
            .await?;
        Ok(Withdrawn {
            withdrawn: u64::try_from(withdrawn).unwrap_or(u64::MAX),
            dry_run: false,
        })
    }

    fn text(&self, output: &Withdrawn) -> Vec<String> {
        said(
            vec![format!("{} links withdrawn", output.withdrawn)],
            output.dry_run,
        )
    }
}

#[async_trait]
impl Preview<AppContext, Invoker> for Withdraw {
    fn preview(&self, plan: &WithdrawPlan) -> Withdrawn {
        Withdrawn {
            withdrawn: plan.live,
            dry_run: true,
        }
    }
}
