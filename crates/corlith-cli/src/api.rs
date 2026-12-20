//! `api token create|list|revoke`: the operator's view of the web API's tokens. Thin: the
//! authority gate (`corlith_kernel::governance::api_tokens`) makes and revokes them, audited
//! as the command-line operator. A new token's text is printed once, on its own line.

use corlith_core::{Error, Result};
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::api_tokens::{self, NewToken};
use uuid::Uuid;

use crate::{ApiCommand, Environment, Io, TokenCommand};
use corlith_kernel::tools::OperatorKey;

pub async fn run(
    command: ApiCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let setup = env.setup().await?;
    let ctx = setup.context();
    let ApiCommand::Token(command) = command;
    match command {
        TokenCommand::Create {
            user,
            name,
            scopes,
            expires_in_days,
        } => {
            let owner = find_user(ctx, &user).await?;
            let created = api_tokens::create(
                ctx,
                &Actor::operator(operator),
                NewToken {
                    owner,
                    name,
                    scopes: (!scopes.is_empty()).then_some(scopes),
                    expires_in_days,
                },
            )
            .await?;
            io.line(format!(
                "Made token {} ({}) for {user}, expiring {}. It is shown only now:",
                created.record.prefix,
                created.record.name,
                created.record.expires_at.to_rfc3339()
            ))?;
            io.line(created.token.expose())
        }
        TokenCommand::List { user } => {
            let owner = match user {
                Some(user) => Some(find_user(ctx, &user).await?),
                None => None,
            };
            let (tokens, total) = api_tokens::list(ctx, owner, 0, 500).await?;
            let now = chrono::Utc::now();
            for token in &tokens {
                io.line(format!(
                    "{}  {}  {:<8} owner={} expires={} scopes={} name={}",
                    token.id,
                    token.prefix,
                    token.state(now),
                    token.owner.as_deref().unwrap_or("?"),
                    token.expires_at.to_rfc3339(),
                    token
                        .scopes
                        .as_ref()
                        .map_or_else(|| "(owner's)".to_owned(), |scopes| scopes.join(",")),
                    token.name,
                ))?;
            }
            io.line(format!("{} token(s), {total} in all.", tokens.len()))
        }
        TokenCommand::Revoke { token } => {
            let id = match Uuid::try_parse(&token) {
                Ok(id) => id,
                Err(_) => api_tokens::id_by_prefix(ctx, &token)
                    .await?
                    .ok_or_else(|| Error::not_found(format!("API token `{token}`")))?,
            };
            let revoked = api_tokens::revoke(ctx, &Actor::operator(operator), id).await?;
            io.line(format!(
                "Revoked token {} ({}).",
                revoked.prefix, revoked.name
            ))
        }
    }
}

async fn find_user(ctx: &AppContext, username: &str) -> Result<Uuid> {
    Ok(ctx
        .users
        .find_by_username(username)
        .await?
        .ok_or_else(|| Error::not_found(format!("user `{username}`")))?
        .id)
}
