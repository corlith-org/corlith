//! **The command-line front over the site's tools** (ARCHITECTURE "Tools"): one
//! implementation for every command that is a tool.
//!
//! The command's words, arguments and help come from the tool's definition and its input
//! schema (`corlith_kernel::tools`): a positional argument per field the definition names, an
//! option per other field (`--snake-case` as `--kebab-case`, repeatable for a list, typed for
//! a number, a JSON object for a map), a secret read from standard input or the environment, never from an argument,
//! and a directory for a field the definition says is exchanged as files. Every tool command
//! also takes the conventions: `--format text|table|json|yaml`, `--fields a,b`, `--yes`,
//! `--no-input` and `--dry-run`; it exits with the stable statuses of
//! [`corlith_tools::exit`]. The command runs the tool as the operator through the one executor,
//! which makes every check: this front gathers input and prints output, nothing else. Only the
//! holder of the process's [`OperatorKey`] — the `corlith` binary, which claims it first thing —
//! can run a tool as the operator (thirty-seventh review AD9).

use std::path::PathBuf;

use clap::{Arg, ArgAction, ArgMatches, Command};
use corlith_core::{Error, Result};
use corlith_kernel::AppContext;
use corlith_kernel::config_transfer::{self, Documents};
use corlith_kernel::tools::{self, Described, Effect, Files, Flags, Invoker, OperatorKey};
use corlith_tools::render::{self, Format};
use serde_json::{Map, Value};

use crate::{Environment, Io};

/// The positional argument of a directory a tool's files are read from or written to.
const DIR: &str = "dir";
const FORMAT: &str = "format";
const FIELDS: &str = "fields";
const YES: &str = "yes";
const NO_INPUT: &str = "no-input";
const DRY_RUN: &str = "dry-run";
/// `user create` sets up a site when it makes the first administrator, its time zone included.
pub(crate) const USER_CREATE: &str = "user.create";
const TIME_ZONE: &str = "time-zone";

/// The tools whose command is `group` followed by one word (`group` empty: a top-level
/// command of one word).
fn tools_of(group: &str) -> Vec<Described> {
    let Ok(registry) = tools::registry() else {
        return Vec::new();
    };
    registry
        .described()
        .into_iter()
        .filter(|described| {
            let words = described.definition.cli.command;
            described.definition.on(tools::Front::Cli)
                && match words {
                    [word] => group.is_empty() && !word.is_empty(),
                    [first, _] => *first == group,
                    _ => false,
                }
        })
        .collect()
}

/// The command's last word.
fn word(described: &Described) -> &'static str {
    described
        .definition
        .cli
        .command
        .last()
        .copied()
        .unwrap_or_default()
}

/// The JSON types a schema allows (`type` as a string or a list).
fn types(schema: &Value) -> Vec<&str> {
    match &schema["type"] {
        Value::String(kind) => vec![kind.as_str()],
        Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

fn option_name(described: &Described, field: &str) -> String {
    described
        .definition
        .cli
        .renamed
        .iter()
        .find(|(from, _)| *from == field)
        .map_or_else(|| field.replace('_', "-"), |(_, to)| (*to).to_owned())
}

fn secret_flag(field: &str) -> String {
    format!("{}-stdin", field.replace('_', "-"))
}

/// The input fields, in the schema's order.
fn fields(described: &Described) -> Vec<(String, Value)> {
    described.input["properties"]
        .as_object()
        .map(|properties| {
            properties
                .iter()
                .map(|(name, schema)| (name.clone(), schema.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn required(described: &Described, field: &str) -> bool {
    described.input["required"]
        .as_array()
        .is_some_and(|required| required.iter().any(|name| name == field))
}

/// The clap command of one tool.
pub fn command(described: &Described) -> Command {
    let definition = described.definition;
    let shape = &definition.cli;
    let mut about = definition.summary.to_owned();
    if definition.effect == Effect::Destructive {
        about.push_str(" Cannot be undone: asks for confirmation unless --yes is given.");
    }
    let mut command = Command::new(word(described)).about(about);
    let files = shape.files.field();
    if files.is_some() {
        command = command.arg(
            Arg::new(DIR)
                .value_name("DIR")
                .value_parser(clap::value_parser!(PathBuf))
                .required(true)
                .help(match shape.files {
                    Files::DirectoryIn(_) => "The directory of `<name>.yml` files to read.",
                    Files::TreeIn(_) => "The directory of content files to read (a link, or anything outside it, is refused).",
                    Files::TreeOut(_) => "The directory to write content files to (created if needed; the content files there that this export does not write again are removed, and nothing else).",
                    _ => "The directory to write `<name>.yml` files to (other `.yml` files there are removed).",
                }),
        );
    }
    for field in shape.positional {
        let schema = &described.input["properties"][*field];
        command = command.arg(
            Arg::new(*field)
                .value_name(field.to_uppercase())
                .required(true)
                .help(
                    schema["description"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                ),
        );
    }
    for (field, schema) in fields(described) {
        if shape.positional.contains(&field.as_str()) || files == Some(field.as_str()) {
            continue;
        }
        let help = schema["description"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if shape.secret.is_some_and(|(secret, _)| secret == field) {
            let env = shape.secret.map(|(_, env)| env).unwrap_or_default();
            command = command.arg(
                Arg::new(secret_flag(&field))
                    .long(secret_flag(&field))
                    .action(ArgAction::SetTrue)
                    .help(format!(
                        "Read the {field} from the first line of standard input (otherwise `{env}` is used)."
                    )),
            );
            continue;
        }
        let name = option_name(described, &field);
        let kinds = types(&schema);
        let mut arg = Arg::new(field.clone())
            .long(name.clone())
            .value_name(name.to_uppercase().replace('-', "_"))
            .help(help);
        if kinds.contains(&"array") {
            arg = arg.action(ArgAction::Append);
        } else if kinds.contains(&"object") {
            arg = arg.value_name("JSON");
        } else if kinds.contains(&"boolean") {
            arg = arg.action(ArgAction::SetTrue);
        } else if kinds.contains(&"integer") {
            arg = arg.value_parser(clap::value_parser!(i64));
        }
        if required(described, &field) && !kinds.contains(&"boolean") {
            arg = arg.required(true);
        }
        command = command.arg(arg);
    }
    if definition.name == USER_CREATE {
        command = command.arg(
            Arg::new(TIME_ZONE)
                .long(TIME_ZONE)
                .value_name("ZONE")
                .help("Also set the site's time zone, such as `Europe/Berlin`. Without it, and while the site has none, a terminal is asked for it when an administrator is created."),
        );
    }
    command
        .arg(
            Arg::new(FORMAT)
                .long(FORMAT)
                .value_name("FORMAT")
                .value_parser(Format::ALL.map(Format::as_str))
                .default_value(Format::Text.as_str())
                .help("How to print the output: text (for a person), table, json or yaml."),
        )
        .arg(
            Arg::new(FIELDS)
                .long(FIELDS)
                .value_name("FIELD,…")
                .value_delimiter(',')
                .action(ArgAction::Append)
                .help("Print only these fields (of each row, for a list), in this order."),
        )
        .arg(
            Arg::new(YES)
                .long(YES)
                .action(ArgAction::SetTrue)
                .help("Confirm a change that cannot be undone, without being asked."),
        )
        .arg(
            Arg::new(NO_INPUT)
                .long(NO_INPUT)
                .action(ArgAction::SetTrue)
                .help("Never read standard input or ask anything: what would be asked is refused."),
        )
        .arg(
            Arg::new(DRY_RUN)
                .long(DRY_RUN)
                .action(ArgAction::SetTrue)
                .help(if described.dry_run {
                    "Report what would be done, through the same checks, and change nothing."
                } else {
                    "Refused: this command cannot report what it would do without doing it."
                }),
        )
}

/// A tool command, parsed: the tool and its arguments.
#[derive(Debug, Clone)]
pub struct ToolCommand {
    pub name: &'static str,
    matches: ArgMatches,
}

impl ToolCommand {
    /// `--time-zone` of `user create`.
    pub(crate) fn time_zone(&self) -> Option<&str> {
        let given = self.matches.try_get_one::<String>(TIME_ZONE).ok().flatten();
        given.map(String::as_str)
    }

    /// Whether it makes an administrator.
    pub(crate) fn makes_administrator(&self) -> bool {
        let roles = self.matches.try_get_many::<String>("roles").ok().flatten();
        roles.is_some_and(|mut roles| roles.any(|role| role == corlith_auth::ADMINISTRATOR_ROLE))
    }

    /// Whether its output is for a person, who may also be asked something.
    pub(crate) fn talks(&self) -> bool {
        let conventions = Conventions::of(&self.matches);
        conventions.format == Format::Text && conventions.fields.is_empty()
    }

    pub(crate) fn may_ask(&self) -> bool {
        self.talks() && !self.matches.get_flag(NO_INPUT)
    }
}

/// Add the commands of the tools of `group` to `command`.
fn augment(group: &str, mut command: Command) -> Command {
    for described in tools_of(group) {
        command = command.subcommand(self::command(&described));
    }
    command
}

fn has(group: &str, name: &str) -> bool {
    tools_of(group)
        .iter()
        .any(|described| word(described) == name)
}

fn parse(group: &str, matches: &ArgMatches) -> std::result::Result<ToolCommand, clap::Error> {
    let (name, sub) = matches
        .subcommand()
        .ok_or_else(|| clap::Error::new(clap::error::ErrorKind::MissingSubcommand))?;
    tools_of(group)
        .into_iter()
        .find(|described| word(described) == name)
        .map(|described| ToolCommand {
            name: described.definition.name,
            matches: sub.clone(),
        })
        .ok_or_else(|| clap::Error::new(clap::error::ErrorKind::InvalidSubcommand))
}

/// The tool commands of one command group, flattened into its clap enum: `$group` is the
/// group's word (empty: top-level commands).
macro_rules! tool_group {
    ($(#[$doc:meta])* $name:ident, $group:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone)]
        pub struct $name(pub ToolCommand);

        impl clap::FromArgMatches for $name {
            fn from_arg_matches(matches: &ArgMatches) -> std::result::Result<Self, clap::Error> {
                parse($group, matches).map(Self)
            }

            fn update_from_arg_matches(
                &mut self,
                matches: &ArgMatches,
            ) -> std::result::Result<(), clap::Error> {
                self.0 = parse($group, matches)?;
                Ok(())
            }
        }

        impl clap::Subcommand for $name {
            fn augment_subcommands(command: Command) -> Command {
                augment($group, command)
            }

            fn augment_subcommands_for_update(command: Command) -> Command {
                augment($group, command)
            }

            fn has_subcommand(name: &str) -> bool {
                has($group, name)
            }
        }
    };
}

tool_group!(
    /// Top-level tool commands (`status`, `routes`).
    TopTools,
    ""
);
tool_group!(
    /// `user …` tool commands.
    UserTools,
    "user"
);
tool_group!(
    /// `role …` tool commands.
    RoleTools,
    "role"
);
tool_group!(
    /// `config …` tool commands.
    ConfigTools,
    "config"
);
tool_group!(
    /// `cache …` tool commands.
    CacheTools,
    "cache"
);
tool_group!(
    /// `content …` tool commands.
    ContentTools,
    "content"
);
tool_group!(
    /// `term …` tool commands.
    TermTools,
    "term"
);
tool_group!(
    /// `menu …` tool commands.
    MenuTools,
    "menu"
);
tool_group!(
    /// `search …` tool commands.
    SearchTools,
    "search"
);
tool_group!(
    /// `jobs …` tool commands.
    JobsTools,
    "jobs"
);

/// The conventions every tool command takes.
#[derive(Debug, Clone)]
struct Conventions {
    format: Format,
    fields: Vec<String>,
    yes: bool,
    no_input: bool,
    dry_run: bool,
}

impl Conventions {
    fn of(matches: &ArgMatches) -> Self {
        let format = matches
            .get_one::<String>(FORMAT)
            .and_then(|asked| Format::ALL.into_iter().find(|f| f.as_str() == asked))
            .unwrap_or_default();
        Self {
            format,
            fields: matches
                .get_many::<String>(FIELDS)
                .map(|fields| fields.cloned().collect())
                .unwrap_or_default(),
            yes: matches.get_flag(YES),
            no_input: matches.get_flag(NO_INPUT),
            dry_run: matches.get_flag(DRY_RUN),
        }
    }
}

/// The tool's input from the arguments (and standard input or the environment for a secret,
/// and a directory for files).
fn input(
    described: &Described,
    matches: &ArgMatches,
    conventions: &Conventions,
    env: &Environment,
    io: &mut Io<'_>,
) -> Result<Value> {
    let shape = &described.definition.cli;
    let mut input = Map::new();
    if let Files::DirectoryIn(field) = shape.files
        && let Some(dir) = matches.get_one::<PathBuf>(DIR)
    {
        let documents = Documents::from_dir(dir)?.into_values();
        input.insert(
            field.to_owned(),
            serde_json::to_value(documents).map_err(Error::internal)?,
        );
    }
    if let Files::TreeIn(field) = shape.files
        && let Some(dir) = matches.get_one::<PathBuf>(DIR)
    {
        let files = crate::files::read_tree(dir)?;
        input.insert(
            field.to_owned(),
            serde_json::to_value(files).map_err(Error::internal)?,
        );
    }
    for (field, schema) in fields(described) {
        if let Some((secret, env_var)) = shape.secret
            && secret == field
        {
            let from_stdin = matches.get_flag(&secret_flag(&field));
            if from_stdin && conventions.no_input {
                return Err(Error::invalid(
                    field.as_str(),
                    corlith_core::Text::plain(format!(
                        "--{} reads standard input, which --no-input forbids",
                        secret_flag(&field)
                    )),
                ));
            }
            let value = if from_stdin {
                let mut line = String::new();
                io.input
                    .read_line(&mut line)
                    .map_err(|error| Error::internal(format!("reading standard input: {error}")))?;
                line.trim_end_matches(['\r', '\n']).to_owned()
            } else {
                env.secret(env_var).unwrap_or_default()
            };
            if value.is_empty() {
                return Err(Error::invalid(
                    field.as_str(),
                    corlith_core::Text::plain(format!(
                        "no {field} given: pipe it to --{} or set {env_var}",
                        secret_flag(&field)
                    )),
                ));
            }
            input.insert(field, Value::String(value));
            continue;
        }
        let kinds = types(&schema);
        let value = if kinds.contains(&"array") {
            matches
                .try_get_many::<String>(&field)
                .ok()
                .flatten()
                .map(|values| Value::Array(values.cloned().map(Value::String).collect()))
        } else if kinds.contains(&"boolean") {
            matches
                .try_get_one::<bool>(&field)
                .ok()
                .flatten()
                .copied()
                .filter(|set| *set)
                .map(Value::Bool)
        } else if kinds.contains(&"integer") {
            matches
                .try_get_one::<i64>(&field)
                .ok()
                .flatten()
                .map(|number| Value::from(*number))
        } else if kinds.contains(&"object") {
            // A map (field values by name) is one option holding a JSON object.
            match matches.try_get_one::<String>(&field).ok().flatten() {
                Some(text) => Some(json_object(&field, text)?),
                None => None,
            }
        } else {
            matches
                .try_get_one::<String>(&field)
                .ok()
                .flatten()
                .map(|text| Value::String(text.clone()))
        };
        if let Some(value) = value {
            input.insert(field, value);
        }
    }
    Ok(Value::Object(input))
}

/// `text`, an option's value, as the JSON object field `field` holds; anything else is refused on
/// `field`.
fn json_object(field: &str, text: &str) -> Result<Value> {
    match serde_json::from_str::<Value>(text) {
        Ok(value @ Value::Object(_)) => Ok(value),
        _ => Err(Error::invalid(
            field,
            corlith_core::Text::plain(format!("--{} takes a JSON object", field.replace('_', "-"))),
        )),
    }
}

/// Whether the operator confirms a change that cannot be undone: `--yes`, else asked on the
/// terminal (`yes` or `y`) unless `--no-input`.
fn confirmed(described: &Described, conventions: &Conventions, io: &mut Io<'_>) -> Result<bool> {
    if described.definition.effect != Effect::Destructive || conventions.dry_run {
        return Ok(false);
    }
    if conventions.yes {
        return Ok(true);
    }
    if conventions.no_input {
        return Ok(false);
    }
    io.line(format!(
        "{} This cannot be undone. Type `yes` to go on:",
        described.definition.summary
    ))?;
    let mut answer = String::new();
    io.input
        .read_line(&mut answer)
        .map_err(|error| Error::internal(format!("reading standard input: {error}")))?;
    Ok(matches!(answer.trim(), "yes" | "y"))
}

/// Run a tool command as the operator, whose key the caller holds.
pub async fn run(
    command: &ToolCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    // Read before touching the database, so a missing secret or directory fails fast.
    let prepared = prepare(command, env, io)?;
    let setup = env.setup().await?;
    execute(
        setup.context(),
        command,
        prepared,
        io,
        &Invoker::operator(operator),
    )
    .await
}

/// Run a tool command as `invoker` on the site of `ctx` (tests that compare the fronts on one
/// site). An invoker is made only by a front from a request, by the operator's key, or by the
/// `testing` feature.
pub async fn run_in(
    ctx: &AppContext,
    command: &ToolCommand,
    env: &Environment,
    io: &mut Io<'_>,
    invoker: &Invoker,
) -> Result<()> {
    let prepared = prepare(command, env, io)?;
    execute(ctx, command, prepared, io, invoker).await
}

/// A tool command ready to run: its tool, conventions, input and flags.
struct Prepared {
    described: Described,
    conventions: Conventions,
    input: Value,
    flags: Flags,
}

/// The tool, the input, and the flags asked (confirmation gathered here: `--yes`, or asked).
fn prepare(command: &ToolCommand, env: &Environment, io: &mut Io<'_>) -> Result<Prepared> {
    let described = tools::registry()?
        .get(command.name)
        .ok_or_else(|| Error::not_found(format!("tool `{}`", command.name)))?;
    let conventions = Conventions::of(&command.matches);
    let input = input(&described, &command.matches, &conventions, env, io)?;
    let flags = Flags {
        confirmed: confirmed(&described, &conventions, io)?,
        dry_run: conventions.dry_run,
    };
    Ok(Prepared {
        described,
        conventions,
        input,
        flags,
    })
}

/// Run the tool through the one executor and print what it returned.
async fn execute(
    ctx: &AppContext,
    command: &ToolCommand,
    prepared: Prepared,
    io: &mut Io<'_>,
    invoker: &Invoker,
) -> Result<()> {
    let Prepared {
        described,
        conventions,
        input,
        flags,
    } = prepared;
    let ran = tools::run(ctx, invoker, command.name, input, flags).await?;
    let shape = &described.definition.cli;
    let (output, text) = match shape.files {
        Files::DirectoryOut(field) | Files::TreeOut(field) => {
            let dir = command
                .matches
                .get_one::<PathBuf>(DIR)
                .ok_or_else(|| Error::internal("no directory"))?;
            let count = if let Files::TreeOut(_) = shape.files {
                let files =
                    serde_json::from_value(ran.output[field].clone()).map_err(Error::internal)?;
                crate::files::write_tree(dir, &files)?
            } else {
                let documents =
                    serde_json::from_value(ran.output[field].clone()).map_err(Error::internal)?;
                config_transfer::write_dir(dir, &documents)?
            };
            let mut output = ran.output.clone();
            output[field] = Value::from(count);
            let text = ran
                .text
                .iter()
                .enumerate()
                .map(|(at, line)| {
                    if at == 0 {
                        format!("{line} to {}", dir.display())
                    } else {
                        line.clone()
                    }
                })
                .collect();
            (output, text)
        }
        _ => (ran.output, ran.text),
    };
    let printed = render::render(
        &output,
        &text,
        conventions.format,
        shape.rows,
        &conventions.fields,
    )?;
    if !printed.is_empty() {
        io.line(printed)?;
    }
    Ok(())
}

/// The exit status of a tool command that failed with `error` ([`corlith_tools::exit`]).
pub fn exit_status(error: &Error) -> u8 {
    corlith_tools::exit_code(error)
}
