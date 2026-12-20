//! `mail test|suppress|unsuppress|suppressions`: the operator's view of outbound mail.
//! Thin: the kernel's [`corlith_kernel::mail::MailService`] does the work, and every change
//! is audited (as the command-line operator).

use corlith_core::{Error, Result};
use corlith_kernel::governance::{self, Actor, MAIL_SUPPRESS, MAIL_TEST, MAIL_UNSUPPRESS};
use corlith_mail::{Email, Mailbox, SuppressionReason};
use serde_json::json;

use crate::{Environment, Io, MailCommand};
use corlith_kernel::tools::OperatorKey;

pub async fn run(
    command: MailCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let setup = env.setup().await?;
    let ctx = setup.context();
    let mail = &ctx.mail;
    match command {
        MailCommand::Test { address } => {
            let to = Mailbox::parse(&address)?;
            let site = &ctx.settings.app.name;
            let email = Email::builder(mail.mailer().config().from.clone())
                .to(to)
                .subject(format!("{site}: mail test"))
                .text(format!(
                    "This is a test message from {site}. If you can read it, outbound mail works."
                ))
                .build()?;
            // Straight through the configured transport (not the queue), so a failure is
            // reported here and now.
            governance::run_mail_action(
                ctx,
                &Actor::operator(operator),
                MAIL_TEST,
                &address,
                json!({ "transport": mail.transport_kind() }),
                || async {
                    mail.transport()
                        .send(&email)
                        .await
                        .map_err(|error| Error::internal(format!("sending failed: {error}")))
                },
                |()| json!({}),
            )
            .await?;
            if mail.transport_kind() == "log" {
                io.line(format!(
                    "The log transport accepted the message to {address}: it was only logged, \
                     not sent (set mail.transport = \"smtp\" to send mail)."
                ))
            } else {
                io.line(format!(
                    "The {} transport accepted the message to {address}.",
                    mail.transport_kind()
                ))
            }
        }
        MailCommand::Suppress { address } => {
            Mailbox::parse(&address)?;
            governance::run_mail_action(
                ctx,
                &Actor::operator(operator),
                MAIL_SUPPRESS,
                &address,
                json!({ "reason": SuppressionReason::Manual.as_str() }),
                || mail.mailer().suppress(&address, SuppressionReason::Manual),
                |()| json!({}),
            )
            .await?;
            io.line(format!("No more mail will be sent to {address}."))
        }
        MailCommand::Unsuppress { address } => {
            Mailbox::parse(&address)?;
            let removed = governance::run_mail_action(
                ctx,
                &Actor::operator(operator),
                MAIL_UNSUPPRESS,
                &address,
                json!({}),
                || mail.mailer().unsuppress(&address),
                |removed| json!({ "was_suppressed": removed }),
            )
            .await?;
            if removed {
                io.line(format!("Mail to {address} is allowed again."))
            } else {
                io.line(format!("{address} was not suppressed."))
            }
        }
        MailCommand::Suppressions { limit } => {
            let rows = mail.mailer().suppressions(limit, 0).await?;
            if rows.is_empty() {
                return io.line("No suppressed addresses.");
            }
            for row in rows {
                io.line(format!(
                    "{}  {:9}  {}",
                    row.address,
                    row.reason.as_str(),
                    row.created_at.to_rfc3339()
                ))?;
            }
            Ok(())
        }
    }
}
