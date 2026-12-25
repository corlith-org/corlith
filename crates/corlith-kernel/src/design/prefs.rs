//! How an account likes the designer: a small document of the editor's own, kept for the account
//! on every device it uses. Only the account itself reads or writes it.

use corlith_auth::Principal;
use corlith_core::{Error, Identifier, Result, msg};
use serde_json::{Map, Value};

use crate::context::AppContext;

const NAMESPACE: &str = "design_prefs";
/// Largest one, as JSON.
pub const BYTES: usize = 32 * 1024;

fn key(principal: &Principal) -> Result<String> {
    let account = principal.user_id();
    account
        .map(|account| account.hyphenated().to_string())
        .ok_or_else(|| Error::not_found("page"))
}

/// What the account kept; empty when nothing.
pub async fn get(ctx: &AppContext, principal: &Principal) -> Result<Map<String, Value>> {
    let kv = ctx.kv.namespace(Identifier::new(NAMESPACE)?);
    Ok(match kv.get(&key(principal)?).await? {
        Some(Value::Object(kept)) => kept,
        _ => Map::new(),
    })
}

/// Keep `prefs` for the account; none forgets them.
pub async fn set(ctx: &AppContext, principal: &Principal, prefs: Map<String, Value>) -> Result<()> {
    let kv = ctx.kv.namespace(Identifier::new(NAMESPACE)?);
    let key = key(principal)?;
    if prefs.is_empty() {
        kv.delete(&key).await?;
        return Ok(());
    }
    let prefs = Value::Object(prefs);
    if serde_json::to_vec(&prefs).map_err(Error::internal)?.len() > BYTES {
        let most = BYTES / 1024;
        return Err(Error::invalid(
            "prefs",
            msg!("kernel-design-starter-large", most = most),
        ));
    }
    kv.set(&key, &prefs).await
}
