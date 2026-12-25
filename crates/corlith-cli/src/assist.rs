//! `assist`: the site-owner assistant at the terminal. Thin: the plan, its description and its
//! run are the kernel's ([`corlith_kernel::site_assistant`]), as the command-line operator, who
//! has a conversation like any account. A person reads the plan and types `yes`: there is no
//! option that answers for them.

use clap::Args;
use corlith_ai::site_assistant::TurnEvent;
use corlith_core::{Error, Result};
use corlith_kernel::site_assistant::{self, Ended, Shown, StepView, Who};
use corlith_kernel::tools::{Invoker, OperatorKey};
use corlith_tools::Fact;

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
}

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
    let shown = match (&args.wish, args.remove) {
        (Some(wish), _) => {
            io.line("Asking the language model. It may take a few minutes.")?;
            let mut quiet = |_: TurnEvent| {};
            site_assistant::ask(ctx, &by, wish, &mut quiet).await?
        }
        (None, Some(step)) => {
            let now = site_assistant::show(ctx, &by).await?;
            let plan = now
                .plan
                .ok_or_else(|| Error::not_found("a plan to change"))?;
            site_assistant::remove_step(ctx, &by, &plan, step).await?
        }
        (None, None) => site_assistant::show(ctx, &by).await?,
    };
    say(io, &shown)?;
    let Some(digest) = &shown.digest else {
        return Ok(());
    };
    io.line("Type `yes` to carry out this plan, anything else to leave it for later:")?;
    let mut answer = String::new();
    io.input
        .read_line(&mut answer)
        .map_err(|error| Error::internal(format!("reading standard input: {error}")))?;
    if answer.trim() != "yes" {
        return io.line("Nothing was done. `corlith assist` shows the plan again.");
    }
    let run = site_assistant::carry_out(ctx, &by, digest).await?;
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
        io.line("A step cannot be carried out: take it out with --remove, or say what to change.")?;
    }
    Ok(())
}

fn describe(io: &mut Io<'_>, number: usize, step: &StepView) -> Result<()> {
    io.line(format!(
        "{number}. {} [{}]",
        printed(&step.sentence),
        step.tool
    ))?;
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
