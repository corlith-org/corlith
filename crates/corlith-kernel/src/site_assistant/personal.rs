//! A person's conversation with the assistant, as part of what `corlith personal` and the
//! personal data page export and erase: beside what plugins keep ([`crate::plugin_personal`],
//! which checks who may ask and records it, before anything here is read).

use corlith_core::{Error, Result};
use serde::Serialize;
use uuid::Uuid;

use super::store;
use crate::context::AppContext;
use crate::governance::Actor;
use crate::plugin_personal::{self, Erased, PersonalData};

/// What the site exports about one person.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Export {
    #[serde(flatten)]
    pub plugins: PersonalData,
    /// Their conversation with the site assistant, if one is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_assistant: Option<serde_json::Value>,
}

async fn account(ctx: &AppContext, address: &str) -> Result<Option<Uuid>> {
    Ok(ctx
        .users
        .find_by_email(address.trim())
        .await?
        .map(|user| user.id))
}

/// [`plugin_personal::export`], and the conversation.
pub async fn export(ctx: &AppContext, actor: &Actor, address: &str) -> Result<Export> {
    let plugins = plugin_personal::export(ctx, actor, address).await?;
    let conversation = match account(ctx, address).await? {
        Some(id) => store::of_account(&ctx.db, id).await?,
        None => None,
    };
    let site_assistant = conversation
        .map(|kept| {
            serde_json::to_value(&kept.body).map(|body| {
                serde_json::json!({
                    "changed": kept.updated_at,
                    "deleted_after": kept.expires_at,
                    "conversation": body,
                })
            })
        })
        .transpose()
        .map_err(Error::internal)?;
    Ok(Export {
        plugins,
        site_assistant,
    })
}

/// [`plugin_personal::erase`], and the conversation: whether there was one. It is deleted also
/// where a plugin left something.
pub async fn erase(ctx: &AppContext, actor: &Actor, address: &str) -> Result<(Erased, bool)> {
    let account = account(ctx, address).await?;
    let erased = plugin_personal::erase(ctx, actor, address).await?;
    let conversation = match account {
        Some(id) => store::delete(&ctx.db, id).await?,
        None => false,
    };
    Ok((erased, conversation))
}
