//! `search rebuild`: index every searched item again in this process (audited, as the
//! operator); `search status`: the index in use, its documents and the last rebuild.

use corlith_core::Result;
use corlith_kernel::governance::Actor;
use corlith_kernel::search;
use serde_json::Value;

use crate::{Environment, Io, SearchCommand};

pub async fn run(command: SearchCommand, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    let setup = env.setup().await?;
    let ctx = setup.context();
    match command {
        SearchCommand::Rebuild => {
            let indexed = search::rebuild_as(ctx, &Actor::operator()).await?;
            io.line(format!(
                "Indexed {indexed} item row(s) with the {} index.",
                ctx.search.index().name()
            ))
        }
        SearchCommand::Status => {
            let status = search::status(ctx).await?;
            io.line(format!(
                "Index: {}",
                status["index"].as_str().unwrap_or_default()
            ))?;
            io.line(format!(
                "Documents: {}",
                status["documents"].as_u64().unwrap_or_default()
            ))?;
            match &status["rebuild"] {
                Value::Null => io.line("Last rebuild: none"),
                rebuild => io.line(format!(
                    "Last rebuild: {} ({} of {} rows){}",
                    rebuild["state"].as_str().unwrap_or("unknown"),
                    rebuild["done"].as_u64().unwrap_or_default(),
                    rebuild["total"].as_u64().unwrap_or_default(),
                    rebuild["finished_at"]
                        .as_str()
                        .map(|at| format!(", finished {at}"))
                        .unwrap_or_default(),
                )),
            }
        }
    }
}
