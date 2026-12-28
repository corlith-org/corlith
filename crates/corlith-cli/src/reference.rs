//! The reference of the commands that are tools, generated from their definitions
//! (`docs/guide/tool-commands.md`; a test fails when the checked-in file is not current —
//! regenerate it with `cargo run -p corlith-cli --example command_reference`).

use std::fmt::Write as _;

use corlith_kernel::tools::{self, Effect, Front};
use corlith_tools::exit;

/// Where the generated reference is checked in, from the repository's root.
pub const FILE: &str = "docs/guide/tool-commands.md";

fn yes(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

/// The reference, as Markdown.
pub fn command_reference() -> String {
    let mut out = String::new();
    out.push_str(
        "# Tool commands\n\n\
         <!-- Generated from the tool definitions by \
         `cargo run -p corlith-cli --example command_reference`; do not edit by hand. -->\n\n\
         These commands are tools: each is declared once, and the same definition gives its \
         command, its web API route (`POST /api/v1/tools/<name>`, described in \
         `/api/v1/openapi.json`) and its entry in the agent interface (`POST /api/v1/agent`). \
         The command line runs them as the operator, through the same checks as the other \
         fronts (see the agent guide for those).\n\n\
         ## Conventions\n\n\
         Every tool command takes:\n\n\
         | Option | What it does |\n|---|---|\n\
         | `--format text\\|table\\|json\\|yaml` | How to print the output (`text`, for a person, is the default). |\n\
         | `--fields a,b` | Print only these fields (of each row, for a list), in this order. |\n\
         | `--filter field=text` | For a command that lists: print only the rows whose field is this text (`field~text`: has it in it, whatever the case), of those it lists. Repeat it for more conditions. |\n\
         | `--yes` | Confirm a change that cannot be undone, without being asked. |\n\
         | `--no-input` | Never read standard input or ask: what would be asked is refused. |\n\
         | `--dry-run` | Report what would be done, through the same checks, and change nothing (refused by a tool that cannot). |\n\n\
         ## Exit statuses\n\n\
         | Status | Meaning |\n|---|---|\n",
    );
    for (status, meaning) in [
        (exit::SUCCESS, "Done."),
        (
            exit::FAILURE,
            "Something else failed (storage, the database, a plugin).",
        ),
        (exit::USAGE, "The arguments did not parse."),
        (exit::NOT_FOUND, "What was named does not exist."),
        (exit::DENIED, "Not allowed: a permission, a token's scope."),
        (
            exit::INVALID,
            "The input was refused; so is a change of authority without the step-up (never asked of the operator).",
        ),
        (exit::CONFLICT, "It conflicts with the site's state."),
        (
            exit::UNCONFIRMED,
            "A change that cannot be undone was not confirmed.",
        ),
    ] {
        let _ = writeln!(out, "| {status} | {meaning} |");
    }
    let Ok(registry) = tools::registry() else {
        return out;
    };
    let mut described = registry.described();
    described.sort_by_key(|described| described.definition.cli.command.join(" "));
    for tool in described {
        let definition = tool.definition;
        // A tool that is not on the command line has no command to name.
        let heading = if definition.on(Front::Cli) {
            format!("`corlith {}`", definition.cli.command.join(" "))
        } else {
            format!("`{}` (not a command)", definition.name)
        };
        let _ = write!(out, "\n## {heading}\n\n{}\n\n", definition.summary);
        out.push_str("| | |\n|---|---|\n");
        let fronts: Vec<&str> = Front::ALL
            .into_iter()
            .filter(|front| definition.on(*front))
            .map(Front::as_str)
            .collect();
        for (key, value) in [
            ("Tool", format!("`{}`", definition.name)),
            (
                "Needs",
                format!("`{}`", definition.permissions.join("`, `")),
            ),
            (
                "Changes authority (step-up)",
                yes(definition.authority).to_owned(),
            ),
            (
                "Effect",
                format!(
                    "{}{}",
                    definition.effect.as_str(),
                    if definition.effect == Effect::Destructive {
                        " (needs confirmation)"
                    } else {
                        ""
                    }
                ),
            ),
            ("Idempotent", yes(definition.idempotent).to_owned()),
            (
                "Audit action",
                definition.audit.map_or_else(
                    || {
                        if definition.revisions {
                            "none".to_owned()
                        } else {
                            "none (changes nothing)".to_owned()
                        }
                    },
                    |a| format!("`{a}`"),
                ),
            ),
            (
                "Recorded as a revision",
                yes(definition.revisions).to_owned(),
            ),
            ("Dry run", yes(tool.dry_run).to_owned()),
            ("Stability", definition.stability.as_str().to_owned()),
            ("Fronts", fronts.join(", ")),
        ] {
            let _ = writeln!(out, "| {key} | {value} |");
        }
        let command = crate::tool::command(&tool);
        let mut arguments = Vec::new();
        for arg in command.get_arguments() {
            let id = arg.get_id().as_str();
            if crate::tool::CONVENTIONS.contains(&id) {
                continue;
            }
            let spelled = match arg.get_long() {
                Some(long) => format!("--{long}"),
                None => arg
                    .get_value_names()
                    .and_then(|names| names.first())
                    .map_or_else(|| id.to_uppercase(), ToString::to_string),
            };
            // One row of a table is one line.
            let help = arg.get_help().map(ToString::to_string).unwrap_or_default();
            let help = help.replace('\n', " ");
            let required = if arg.is_required_set() {
                " (required)"
            } else {
                ""
            };
            arguments.push(format!("| `{spelled}`{required} | {help} |"));
        }
        if !arguments.is_empty() {
            out.push_str("\n| Argument | |\n|---|---|\n");
            for line in arguments {
                out.push_str(&line);
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The checked-in reference is the one the definitions give.
    #[test]
    fn the_command_reference_is_current() {
        let checked_in = include_str!("../../../docs/guide/tool-commands.md");
        let generated = command_reference();
        if checked_in.replace("\r\n", "\n") != generated {
            let fresh = std::env::temp_dir().join("corlith-tool-commands.md");
            let _ = std::fs::write(&fresh, &generated);
            panic!(
                "{FILE} is not current: run `cargo run -p corlith-cli --example command_reference > {FILE}` (the expected text is in {})",
                fresh.display()
            );
        }
    }
}
