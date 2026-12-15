//! `user create|password|block|unblock|two-step-reset|two-step-enrolment-code`.

use corlith_auth::{User, UserStatus};
use corlith_core::{Error, Result};
use corlith_kernel::AppContext;
use corlith_kernel::governance::{self, Actor, UserChange};

use crate::{Environment, Io, PASSWORD_ENV, PasswordArgs, UserCommand};

pub async fn run(command: UserCommand, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    // Read the password before touching the database, so a missing one fails fast.
    let password = match &command {
        UserCommand::Create { password, .. } | UserCommand::Password { password, .. } => {
            Some(read_password(password, env, io)?)
        }
        UserCommand::Block { .. }
        | UserCommand::Unblock { .. }
        | UserCommand::TwoStepReset { .. }
        | UserCommand::TwoStepEnrolmentCode { .. } => None,
    };
    let setup = env.setup().await?;
    let ctx = setup.context();
    match (command, password) {
        (
            UserCommand::Create {
                username,
                email,
                roles,
                ..
            },
            Some(password),
        ) => create(ctx, &username, &email, &roles, password, io).await,
        (UserCommand::Password { username, .. }, Some(password)) => {
            set_password(ctx, &username, &password, io).await
        }
        (UserCommand::Block { username }, _) => {
            set_status(ctx, &username, UserStatus::Blocked, io).await
        }
        (UserCommand::Unblock { username }, _) => {
            set_status(ctx, &username, UserStatus::Active, io).await
        }
        (UserCommand::TwoStepReset { username }, _) => reset_two_step(ctx, &username, io).await,
        (UserCommand::TwoStepEnrolmentCode { username }, _) => {
            enrolment_code(ctx, &username, io).await
        }
        (_, None) => Err(Error::internal("password was not read")),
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

/// Create an active user with `roles` (checked before the account is created).
pub async fn create(
    ctx: &AppContext,
    username: &str,
    email: &str,
    roles: &[String],
    password: String,
    io: &mut Io<'_>,
) -> Result<()> {
    for role in roles {
        ctx.roles.get(role).await?;
    }
    let user = governance::create_user(
        ctx,
        &Actor::operator(),
        UserChange {
            username: username.to_owned(),
            email: email.to_owned(),
            status: UserStatus::Active,
            roles: roles.to_vec(),
            password: Some(password),
        },
    )
    .await?;
    let roles = if roles.is_empty() {
        String::new()
    } else {
        format!(" with roles {}", roles.join(", "))
    };
    io.line(format!(
        "Created user {} ({}){roles}",
        user.username, user.id
    ))
}

pub async fn set_password(
    ctx: &AppContext,
    username: &str,
    password: &str,
    io: &mut Io<'_>,
) -> Result<()> {
    let user = find(ctx, username).await?;
    governance::set_password(ctx, &Actor::operator(), user.id, password).await?;
    io.line(format!("Password changed for {}", user.username))
}

/// Block or unblock. The last active administrator cannot be blocked.
pub async fn set_status(
    ctx: &AppContext,
    username: &str,
    status: UserStatus,
    io: &mut Io<'_>,
) -> Result<()> {
    let user = find(ctx, username).await?;
    // Under the site-wide lock: the last active administrator cannot be blocked.
    let user = governance::set_user_status(ctx, &Actor::operator(), user.id, status).await?;
    io.line(format!("{} is now {}", user.username, user.status.as_str()))
}

/// Remove an account's two-step sign-in (the operator: no password needed; audited).
pub async fn reset_two_step(ctx: &AppContext, username: &str, io: &mut Io<'_>) -> Result<()> {
    let user = find(ctx, username).await?;
    let (user, had) =
        governance::two_step::reset(ctx, &Actor::operator(), user.id, None, None).await?;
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
pub async fn enrolment_code(ctx: &AppContext, username: &str, io: &mut Io<'_>) -> Result<()> {
    let user = find(ctx, username).await?;
    let (user, code) =
        governance::two_step::issue_enrolment_code(ctx, &Actor::operator(), user.id, None, None)
            .await?;
    io.line(format!(
        "Enrolment code of {}: {} (works once, for 24 hours, at the sign-in that sets up the \
         authenticator a role requires).",
        user.username,
        code.shown()
    ))
}
