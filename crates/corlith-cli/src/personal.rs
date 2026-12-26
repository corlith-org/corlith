//! `personal export|erase`: what plugins and the site assistant keep about one person.
//! Thin: the kernel's [`corlith_kernel::site_assistant::personal`] does the work, audited as the command-line operator.

use corlith_core::{Error, Result};
use corlith_kernel::governance::Actor;
use corlith_kernel::plugin_personal::{Left, Unreached, Why};
use corlith_kernel::site_assistant::personal;
use corlith_kernel::tools::OperatorKey;

use crate::{Environment, Io, PersonalCommand};

pub async fn run(
    command: PersonalCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let setup = env.setup().await?;
    let ctx = setup.context();
    let actor = Actor::operator(operator);
    match command {
        PersonalCommand::Export { address } => {
            let found = personal::export(ctx, &actor, &address).await?;
            io.line(serde_json::to_string_pretty(&found).map_err(Error::internal)?)
        }
        PersonalCommand::Erase {
            address,
            yes: false,
        } => {
            let export = personal::export(ctx, &actor, &address).await?;
            let found = export.plugins;
            io.line(format!(
                "Plugins keep {} records, {} queued messages, {} jobs, {} files, {} links to \
                 private files, {} notes of forms sent and {} other values about {address}. \
                 Nothing was deleted: add --yes to erase them for good.",
                found.records.len(),
                found.messages.len(),
                found.jobs.len(),
                found.files.len(),
                found.grants.len(),
                found.submissions.len(),
                found.values.len()
            ))?;
            if export.site_assistant.is_some() {
                io.line("Their conversation with the site assistant would be deleted too.")?;
            }
            io.line("The site's own queued mail to the address, not counted here, would go too.")?;
            if !found.addresses.is_empty() {
                io.line(format!(
                    "Addresses that wait to be confirmed, which would go with their links: {}.",
                    found.addresses.len()
                ))?;
            }
            if found.sender.is_some() {
                io.line("The site's mail may be from the address; that would end.")?;
            }
            say_unreached(io, &found.unreached)
        }
        PersonalCommand::Erase { address, yes: true } => {
            let (erased, conversation) = personal::erase(ctx, &actor, &address).await?;
            io.line(format!(
                "Erased {} records, {} queued messages, {} jobs, {} files, {} links to private \
                 files, {} notes of forms sent and {} other values.",
                erased.records,
                erased.messages,
                erased.jobs,
                erased.files,
                erased.grants,
                erased.submissions,
                erased.values
            ))?;
            if conversation {
                io.line("Their conversation with the site assistant was deleted.")?;
            }
            if erased.addresses > 0 {
                io.line(format!(
                    "Addresses that waited to be confirmed, deleted with their links: {}.",
                    erased.addresses
                ))?;
            }
            if erased.sender {
                io.line("The site's mail can no longer be from the address.")?;
            }
            if erased.no_mail_kept {
                io.line(
                    "Kept: the address stays in the list of those that get no mail, so that \
                     nothing is sent to it again.",
                )?;
            }
            if erased.running > 0 {
                io.line(format!(
                    "{} messages or jobs were running and are still in the queue: erase again \
                     in a few minutes.",
                    erased.running
                ))?;
            }
            say_left(io, &erased.left)?;
            say_unreached(io, &erased.unreached)?;
            if erased.is_complete() {
                Ok(())
            } else {
                Err(Error::conflict("not everything was erased; see above"))
            }
        }
    }
}

fn say_left(io: &mut Io<'_>, left: &[Left]) -> Result<()> {
    for Left { plugin, text } in left {
        io.line(format!("Left: `{plugin}` says: {text}"))?;
    }
    Ok(())
}

fn say_unreached(io: &mut Io<'_>, unreached: &[Unreached]) -> Result<()> {
    for Unreached {
        plugin,
        why,
        collection,
    } in unreached
    {
        let collection = collection.as_deref().unwrap_or_default();
        io.line(match why {
            Why::CannotSay => format!(
                "Not certain: `{plugin}` takes data from people but cannot say what its own \
                 values hold about them."
            ),
            Why::NotRunning => format!(
                "Not reached: `{plugin}` does not run, so it could not be asked for its own \
                 values. Enable it and try again."
            ),
            Why::Failed => {
                format!("Not reached: `{plugin}` failed when asked for its own values.")
            }
            Why::Unfinished => format!(
                "Not finished: `{plugin}` had more to go through than it may at once. Try again."
            ),
            Why::MoreLeft => format!("Left: `{plugin}` says it left more than is shown here."),
            Why::ValuesNameThem => format!("Left: values of `{plugin}` name the person."),
            Why::MailNamesThem => format!(
                "Left: messages of `{plugin}` to others, in the person's name until now, still speak \
                 of them. Try again once they are sent and gone from the queue."
            ),
            Why::RecordsNameThem => format!(
                "Left: records `{collection}` of `{plugin}` still name the person: the plugin left them, \
                 or does not declare that they are about people."
            ),
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_plugin_left_is_said_as_its_own_words() {
        let plugin = corlith_core::Identifier::new("forms").expect("an id");
        let left = Left {
            plugin: plugin.clone(),
            text: "Choose another address.".into(),
        };
        let unreached = [Why::Unfinished, Why::MoreLeft].map(|why| Unreached {
            plugin: plugin.clone(),
            why,
            collection: None,
        });
        let mut out = Vec::new();
        let mut io = Io {
            out: &mut out,
            input: &mut "".as_bytes(),
        };
        say_left(&mut io, &[left]).expect("written");
        say_unreached(&mut io, &unreached).expect("written");
        let out = String::from_utf8(out).expect("utf-8");
        assert!(
            out.contains("Left: `forms` says: Choose another address.\n"),
            "{out}"
        );
        assert!(out.contains("Not finished: `forms`"), "{out}");
        assert!(out.contains("`forms` says it left more"), "{out}");
    }
}
