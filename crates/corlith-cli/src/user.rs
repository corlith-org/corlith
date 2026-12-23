//! `user password|two-step-reset|two-step-enrolment-code` (`user create`, `user block` and
//! `user unblock` are tools: [`crate::tool`]).

use corlith_auth::User;
use corlith_core::{Error, Result};
use corlith_kernel::AppContext;
use corlith_kernel::editorial;
use corlith_kernel::governance::{self, Actor};

use crate::tool::{self, ToolCommand};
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

/// How often a time zone that is none is asked for again.
const TRIES: usize = 3;

/// `user create|block|unblock`. Creating an administrator is how a site is set up: the site is
/// given its time zone then (`--time-zone`, or asked at a terminal), or told that it has none.
pub async fn tool(
    command: &ToolCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    // Before the account is made: a zone that is none stops here.
    if let Some(zone) = command.time_zone() {
        zoned(zone).problems().into_result()?;
    }
    tool::run(command, env, io, operator).await?;
    if command.time_zone().is_none() && !(command.makes_administrator() && command.talks()) {
        return Ok(());
    }
    let setup = env.setup().await?;
    let ctx = setup.context();
    let zone = match command.time_zone() {
        Some(zone) => Some(zone.to_owned()),
        None if editorial::chosen_zone(ctx).await?.is_some() => return Ok(()),
        None if env.terminal && command.may_ask() => ask_zone(env, io)?,
        None => None,
    };
    let Some(zone) = zone else {
        return io.line(
            "The site has no time zone yet: times are shown in each reader's own. Choose one with \
             --time-zone, or in the administration under Configuration.",
        );
    };
    let saved = editorial::save_settings(ctx, &Actor::operator(operator), zoned(&zone)).await?;
    if command.talks() {
        io.line(format!("The site's time zone is {}.", saved.time_zone))?;
    }
    Ok(())
}

fn zoned(zone: &str) -> editorial::Settings {
    editorial::Settings {
        time_zone: zone.trim().to_owned(),
    }
}

/// The zone somebody at the terminal names, this machine's when they only press Enter. UTC is not
/// suggested: a server is often set to it, and few people live there.
fn ask_zone(env: &Environment, io: &mut Io<'_>) -> Result<Option<String>> {
    let own = env
        .time_zone
        .as_deref()
        .filter(|zone| !zone.contains("UTC") && zoned(zone).problems().is_empty());
    for _ in 0..TRIES {
        io.line(match own {
            Some(zone) => format!("Time zone of the site (press Enter for {zone}):"),
            None => "Time zone of the site, such as Europe/Berlin (press Enter to choose later):"
                .to_owned(),
        })?;
        let mut answer = String::new();
        io.input
            .read_line(&mut answer)
            .map_err(|error| Error::internal(format!("reading standard input: {error}")))?;
        let answer = answer.trim();
        if answer.is_empty() {
            return Ok(own.map(str::to_owned));
        }
        if zoned(answer).problems().is_empty() {
            return Ok(Some(answer.to_owned()));
        }
        io.line(format!("{answer} is not the name of a time zone."))?;
    }
    Ok(None)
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
