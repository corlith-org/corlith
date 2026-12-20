//! `user password|two-step-reset|two-step-enrolment-code` (`user create`, `user block` and
//! `user unblock` are tools: [`crate::tool`]).

use corlith_auth::User;
use corlith_core::{Error, Result};
use corlith_kernel::AppContext;
use corlith_kernel::governance::{self, Actor};

use crate::{Environment, Io, PASSWORD_ENV, PasswordArgs, UserCommand};
use corlith_kernel::tools::OperatorKey;

pub async fn run(
    command: UserCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    // Read the password before touching the database, so a missing one fails fast.
    let password = match &command {
        UserCommand::Password { password, .. } => Some(read_password(password, env, io)?),
        _ => None,
    };
    let setup = env.setup().await?;
    let ctx = setup.context();
    match (command, password) {
        (UserCommand::Password { username, .. }, Some(password)) => {
            set_password(ctx, &username, &password, io, operator).await
        }
        (UserCommand::TwoStepReset { username }, _) => {
            reset_two_step(ctx, &username, io, operator).await
        }
        (UserCommand::TwoStepEnrolmentCode { username }, _) => {
            enrolment_code(ctx, &username, io, operator).await
        }
        (UserCommand::Tool(_), _) => Err(Error::internal(
            "a tool command runs through the tool front",
        )),
        (UserCommand::Password { .. }, None) => Err(Error::internal("password was not read")),
    }
}

/// The password from standard input (`--password-stdin`, first line) or
/// [`PASSWORD_ENV`]. Never echoed.
pub fn read_password(args: &PasswordArgs, env: &Environment, io: &mut Io<'_>) -> Result<String> {
    let password = if args.password_stdin {
        let mut line = String::new();
        io.input
            .read_line(&mut line)
            .map_err(|error| Error::internal(format!("reading standard input: {error}")))?;
        line.trim_end_matches(['\r', '\n']).to_owned()
    } else {
        env.password_env.clone().unwrap_or_default()
    };
    if password.is_empty() {
        return Err(Error::invalid(
            "password",
            format!("no password given: pipe it to --password-stdin or set {PASSWORD_ENV}"),
        ));
    }
    Ok(password)
}

async fn find(ctx: &AppContext, username: &str) -> Result<User> {
    ctx.users
        .find_by_username(username)
        .await?
        .ok_or_else(|| Error::not_found(format!("user `{username}`")))
}

pub async fn set_password(
    ctx: &AppContext,
    username: &str,
    password: &str,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let user = find(ctx, username).await?;
    governance::set_password(ctx, &Actor::operator(operator), user.id, password).await?;
    io.line(format!("Password changed for {}", user.username))
}

/// Remove an account's two-step sign-in (the operator: no password needed; audited).
pub async fn reset_two_step(
    ctx: &AppContext,
    username: &str,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let user = find(ctx, username).await?;
    let (user, had) =
        governance::two_step::reset(ctx, &Actor::operator(operator), user.id, None, None).await?;
    if had {
        io.line(format!(
            "Two-step sign-in of {} was reset: the next sign-in needs the password only (or sets up a new authenticator where a role requires one).",
            user.username
        ))
    } else {
        io.line(format!("{} had no two-step sign-in.", user.username))
    }
}

/// Issue an account its enrolment code (the operator: no password needed; audited). The code
/// is printed once: hand it to the account's owner by a channel you trust.
pub async fn enrolment_code(
    ctx: &AppContext,
    username: &str,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let user = find(ctx, username).await?;
    let (user, code) = governance::two_step::issue_enrolment_code(
        ctx,
        &Actor::operator(operator),
        user.id,
        None,
        None,
    )
    .await?;
    io.line(format!(
        "Enrolment code of {}: {} (works once, for 24 hours, at the sign-in that sets up the \
         authenticator a role requires).",
        user.username,
        code.shown()
    ))
}
