//! `assist`: the site-owner assistant at the terminal. Thin: the plan, its description and its
//! run are the kernel's ([`corlith_kernel::site_assistant`]), as the command-line operator, who
//! has a conversation like any account. A person reads the plan and types `yes`, and before that the
//! number of each step that destroys something: there is no option that answers for them.

use std::collections::{BTreeMap, BTreeSet};

use clap::Args;
use corlith_ai::site_assistant::TurnEvent;
use corlith_core::{Error, Result};
use corlith_kernel::AppContext;
use corlith_kernel::site_assistant::{self, Ended, Shown, StepView, Who};
use corlith_kernel::tools::{Invoker, OperatorKey};
use corlith_tools::Fact;
use serde_json::Value;

use crate::{Environment, Io};

/// `assist`.
#[derive(Debug, Args)]
pub struct AssistArgs {
    /// What the site should have, or what should be different about the plan; without it, the
    /// plan there is.
    wish: Option<String>,
    /// Begin again: forget what was said and the plan there is.
    #[arg(long)]
    new: bool,
    /// Take this step out of the plan (counted from 1).
    #[arg(long, value_name = "STEP", conflicts_with = "wish")]
    remove: Option<usize>,
    /// Put this step in another place (counted from 1): the one given with --to.
    #[arg(long = "move", value_name = "STEP", requires = "to", conflicts_with_all = ["wish", "remove"])]
    moved: Option<usize>,
    /// Where the step given with --move goes.
    #[arg(long, value_name = "STEP", requires = "moved")]
    to: Option<usize>,
    /// Give values of this step others (counted from 1): the ones given with --set.
    #[arg(long, value_name = "STEP", requires = "set", conflicts_with_all = ["wish", "remove", "moved"])]
    edit: Option<usize>,
    /// A value of the step given with --edit, by the name that the plan prints, such as
    /// `label=Events`; repeat it for more.
    #[arg(long, value_name = "NAME=VALUE", requires = "edit")]
    set: Vec<String>,
}

/// `set` (`NAME=VALUE` each) as changes of `step`, each value of the kind that is there.
fn changes(step: &StepView, set: &[String]) -> Result<BTreeMap<String, Value>> {
    let refused = |why: String| Error::invalid("set", corlith_core::Text::plain(why));
    let mut changes = BTreeMap::new();
    for text in set {
        let (name, value) = text
            .split_once('=')
            .ok_or_else(|| refused(format!("`{text}` is not NAME=VALUE")))?;
        let mut named = step.edits.iter().filter(|value| value.name == name);
        let (Some(there), None) = (named.next(), named.next()) else {
            return Err(refused(format!(
                "the step has no value `{name}` that can be changed"
            )));
        };
        let new = match &there.value {
            Value::String(_) => Value::String(value.to_owned()),
            Value::Bool(_) => match value {
                "true" | "yes" => Value::Bool(true),
                "false" | "no" => Value::Bool(false),
                _ => return Err(refused(format!("`{name}` is `true` or `false`"))),
            },
            _ => serde_json::from_str::<Value>(value)
                .ok()
                .filter(Value::is_number)
                .ok_or_else(|| refused(format!("`{name}` is a number")))?,
        };
        changes.insert(there.place.clone(), new);
    }
    Ok(changes)
}

/// Make the change of the plan that `args` asks for, if it asks for one.
async fn change(args: &AssistArgs, ctx: &AppContext, by: &Invoker) -> Result<Shown> {
    let now = site_assistant::show(ctx, by).await?;
    if args.remove.or(args.moved).or(args.edit).is_none() {
        return Ok(now);
    }
    let plan = now
        .plan
        .as_deref()
        .ok_or_else(|| Error::not_found("a plan to change"))?;
    if let Some(number) = args.remove {
        return site_assistant::remove_step(ctx, by, plan, number).await;
    }
    if let (Some(from), Some(to)) = (args.moved, args.to) {
        return site_assistant::move_step(ctx, by, plan, from, to).await;
    }
    let number = args.edit.unwrap_or_default();
    let step = number
        .checked_sub(1)
        .and_then(|index| now.steps.get(index))
        .ok_or_else(|| Error::not_found("step"))?;
    let changes = changes(step, &args.set)?;
    site_assistant::edit_step(ctx, by, plan, number, &changes).await
}

/// Ask one question and read the line that answers it.
fn asked(io: &mut Io<'_>, question: &str) -> Result<String> {
    io.line(question)?;
    let mut answer = String::new();
    io.input
        .read_line(&mut answer)
        .map_err(|error| Error::internal(format!("reading standard input: {error}")))?;
    Ok(answer.trim().to_owned())
}

const NOTHING_DONE: &str = "Nothing was done. `corlith assist` shows the plan again.";

pub async fn run(
    args: AssistArgs,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let setup = env.setup().await?;
    let ctx = setup.context();
    let by = Invoker::operator(operator);
    if args.new && site_assistant::clear(ctx, &by).await? {
        return Err(Error::conflict(
            "a plan is being carried out: it stops after the step it is at",
        ));
    }
    let shown = match &args.wish {
        Some(wish) => {
            io.line("Asking the language model. It may take a few minutes.")?;
            let mut quiet = |_: TurnEvent| {};
            site_assistant::ask(ctx, &by, wish, &mut quiet).await?
        }
        None => change(&args, ctx, &by).await?,
    };
    say(io, &shown)?;
    let Some(digest) = &shown.digest else {
        return Ok(());
    };
    // What destroys something is confirmed by itself, before the plan as a whole.
    let mut confirmed = BTreeSet::new();
    for (at, step) in shown.steps.iter().enumerate() {
        let Some(destroys) = &step.destroys else {
            continue;
        };
        let number = at + 1;
        io.line(format!(
            "Step {number}: {}. {}",
            printed(&step.sentence),
            printed(destroys)
        ))?;
        let question = format!(
            "Type the number of this step, {number}, to confirm it, anything else to leave the plan for later:"
        );
        if asked(io, &question)? != number.to_string() {
            return io.line(NOTHING_DONE);
        }
        confirmed.insert(number);
    }
    let question = "Type `yes` to carry out this plan, anything else to leave it for later:";
    if asked(io, question)? != "yes" {
        return io.line(NOTHING_DONE);
    }
    let run = site_assistant::carry_out(ctx, &by, digest, &confirmed).await?;
    let ended = run.await.map_err(Error::internal)?;
    let after = site_assistant::show(ctx, &by).await?;
    for (at, step) in after.steps.iter().enumerate() {
        io.line(format!(
            "{}. {}: {}",
            at + 1,
            printed(&step.sentence),
            match step.progress {
                "done" => "done",
                "failed" => "FAILED",
                "not_run" => "not run",
                _ => "not known",
            }
        ))?;
        lines(io, &step.result)?;
    }
    match ended {
        Ended::Done => Ok(()),
        _ => Err(Error::conflict(
            "the plan was not carried out to its end; what is marked as done stays done",
        )),
    }
}

/// `text` for a terminal: nothing in it moves the cursor or hides a word.
fn printed(text: &str) -> String {
    corlith_tools::render::printable_text(text)
}

fn lines(io: &mut Io<'_>, lines: &[String]) -> Result<()> {
    for line in lines.iter().flat_map(|line| line.lines()) {
        io.line(format!("     {}", printed(line)))?;
    }
    Ok(())
}

fn facts(io: &mut Io<'_>, title: &str, facts: &[Fact]) -> Result<()> {
    if !facts.is_empty() {
        io.line(format!("   {title}:"))?;
    }
    for Fact { name, value } in facts {
        // Every further line of a value is indented below it, so none looks like a step.
        let value = printed(value).replace('\n', "\n       ");
        io.line(format!("     {}: {value}", printed(name)))?;
    }
    Ok(())
}

fn say(io: &mut Io<'_>, shown: &Shown) -> Result<()> {
    if let Some(last) = shown.said.last().filter(|said| said.who == Who::Model) {
        io.line("The language model writes (its own words, which may be wrong):")?;
        for line in last.text.lines() {
            io.line(format!("  | {}", printed(line)))?;
        }
    }
    if let Some(note) = &shown.note {
        io.line(note)?;
    }
    if shown.steps.is_empty() {
        return io.line("There is no plan.");
    }
    io.line("The plan, as the site describes it:")?;
    for (at, step) in shown.steps.iter().enumerate() {
        describe(io, at + 1, step)?;
    }
    if shown.digest.is_none() && shown.plan.is_some() {
        io.line(
            "A step cannot be carried out: take it out with --remove, move it with --move and --to, \
             change it with --edit and --set, or say what to change.",
        )?;
    }
    Ok(())
}

fn describe(io: &mut Io<'_>, number: usize, step: &StepView) -> Result<()> {
    io.line(format!(
        "{number}. {} [{}]",
        printed(&step.sentence),
        step.tool
    ))?;
    if let Some(destroys) = &step.destroys {
        io.line(format!("   DESTROYS: {}", printed(destroys)))?;
    }
    facts(io, "Values", &step.input)?;
    facts(io, "The item now", &step.about)?;
    match step.check {
        "later" => io.line("   Checked when an earlier step is done."),
        "again" => io.line(
            "   Checked, and once more at its turn: an earlier step changes what it works on.",
        ),
        "refused" => io.line("   CANNOT BE CARRIED OUT:"),
        _ => io.line("   Checked:"),
    }?;
    lines(io, &step.lines)
}
