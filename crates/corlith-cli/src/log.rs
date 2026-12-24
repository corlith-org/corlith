//! `log follow`: the records of a log as they come (`log list` and `log show` are tools:
//! [`crate::tool`]). It asks the tool `log.list` again and again as the operator, so it reads by
//! the same rules, and prints what it has not printed yet.

use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::time::Duration;

use clap::Args;
use corlith_core::{Error, Result};
use corlith_kernel::AppContext;
use corlith_kernel::tools::{self, Flags, Invoker, OperatorKey};
use corlith_tools::render::printable;
use serde_json::{Map, Value, json};

use crate::{Environment, Io, LogCommand};

/// The tool that reads both logs.
const LOG_LIST: &str = "log.list";
/// Records asked for at once (the tool's most).
const PAGE: usize = 200;
/// Pages read back at most to find what was printed last: beyond them it says so and goes on.
const MOST_PAGES: usize = 10;
/// Records remembered as printed.
const REMEMBERED: usize = 2 * PAGE * MOST_PAGES;

/// Which records to follow, as `log list` chooses them.
#[derive(Debug, Clone, Default, Args)]
pub struct Follow {
    /// Which log: application (unless given) or audit.
    #[arg(long)]
    pub log: Option<String>,
    /// Only records of this severity: info, warning or error (the application log).
    #[arg(long)]
    pub severity: Option<String>,
    /// Only records from this source.
    #[arg(long)]
    pub source: Option<String>,
    /// Only records of this action or family of actions (the audit log).
    #[arg(long)]
    pub action: Option<String>,
    /// Only records with this in their text.
    #[arg(long)]
    pub search: Option<String>,
    /// Print this many records that are there already first (at most 200).
    #[arg(long, default_value_t = 10)]
    pub lines: usize,
    /// Look for new records this often, in seconds.
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u64).range(1..=3600))]
    pub every: u64,
    /// Print each record as one line of JSON.
    #[arg(long)]
    pub json: bool,
}

impl Follow {
    fn input(&self, offset: usize) -> Value {
        let mut input = Map::from_iter([
            ("limit".to_owned(), json!(PAGE)),
            ("offset".to_owned(), json!(offset)),
        ]);
        for (field, given) in [
            ("log", &self.log),
            ("severity", &self.severity),
            ("source", &self.source),
            ("action", &self.action),
            ("search", &self.search),
        ] {
            if let Some(value) = given {
                input.insert(field.to_owned(), json!(value));
            }
        }
        Value::Object(input)
    }
}

/// The ids of the records printed last.
#[derive(Debug, Default)]
struct Printed {
    ids: HashSet<String>,
    order: VecDeque<String>,
}

impl Printed {
    fn remember(&mut self, id: String) {
        if self.ids.insert(id.clone()) {
            self.order.push_back(id);
        }
        while self.order.len() > REMEMBERED {
            if let Some(oldest) = self.order.pop_front() {
                self.ids.remove(&oldest);
            }
        }
    }
}

pub async fn run(
    command: LogCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    match command {
        LogCommand::Tool(_) => Err(Error::internal(
            "a tool command runs through the tool front",
        )),
        LogCommand::Follow(follow) => {
            let setup = env.setup().await?;
            follow_until(
                setup.context(),
                &follow,
                io,
                &Invoker::operator(operator),
                crate::serve::shutdown_signal(),
            )
            .await
        }
    }
}

fn id(record: &Value) -> String {
    record["id"].as_str().unwrap_or_default().to_owned()
}

async fn page(
    ctx: &AppContext,
    invoker: &Invoker,
    follow: &Follow,
    offset: usize,
) -> Result<Vec<Value>> {
    let mut ran = tools::run(
        ctx,
        invoker,
        LOG_LIST,
        follow.input(offset),
        Flags::default(),
    )
    .await?;
    match ran.output["records"].take() {
        Value::Array(records) => Ok(records),
        _ => Err(Error::internal("a page of a log without its records")),
    }
}

/// Print the last records and then each new one, until `stop`.
pub async fn follow_until(
    ctx: &AppContext,
    follow: &Follow,
    io: &mut Io<'_>,
    invoker: &Invoker,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let mut printed = Printed::default();
    let first = page(ctx, invoker, follow, 0).await?;
    let shown = follow.lines.min(first.len());
    for record in first.iter().rev() {
        printed.remember(id(record));
    }
    for record in first.iter().take(shown).rev() {
        print(record, follow.json, io)?;
    }
    tokio::pin!(stop);
    loop {
        tokio::select! {
            () = &mut stop => return Ok(()),
            () = tokio::time::sleep(Duration::from_secs(follow.every)) => {}
        }
        for record in news(ctx, invoker, follow, &printed, io).await? {
            printed.remember(id(&record));
            print(&record, follow.json, io)?;
        }
    }
}

/// What came since what was `printed`, oldest first.
async fn news(
    ctx: &AppContext,
    invoker: &Invoker,
    follow: &Follow,
    printed: &Printed,
    io: &mut Io<'_>,
) -> Result<Vec<Value>> {
    let mut news: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    for number in 0..MOST_PAGES {
        let records = page(ctx, invoker, follow, number * PAGE).await?;
        let full = records.len() >= PAGE;
        let before = news.len();
        // A record written while the pages are read moves the others on: each is taken once.
        news.extend(records.into_iter().filter(|record| {
            let id = id(record);
            !printed.ids.contains(&id) && seen.insert(id)
        }));
        if !full || news.len() - before < PAGE {
            news.reverse();
            return Ok(news);
        }
    }
    io.line(format!(
        "(more than {} records came at once: some are not shown; `corlith log list` has them)",
        news.len()
    ))?;
    news.reverse();
    Ok(news)
}

fn print(record: &Value, json: bool, io: &mut Io<'_>) -> Result<()> {
    if json {
        return io.line(record);
    }
    let member = |name: &str| record[name].as_str().unwrap_or_default().to_owned();
    let severity = match member("severity") {
        none if none.is_empty() => none,
        severity => format!("{severity} "),
    };
    io.line(printable(&format!(
        "{} {severity}{} {} {}",
        member("at"),
        member("source"),
        member("what"),
        member("message")
    )))
}
