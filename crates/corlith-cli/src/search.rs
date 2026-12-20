//! `search rebuild`: index every searched item again in this process (audited, as the
//! operator). `search status` is a tool ([`crate::tool`]).

use corlith_core::Result;
use corlith_kernel::governance::Actor;
use corlith_kernel::search;

use crate::{Environment, Io, SearchCommand};
use corlith_kernel::tools::OperatorKey;

pub async fn run(
    command: SearchCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let setup = env.setup().await?;
    let ctx = setup.context();
    match command {
        SearchCommand::Rebuild => {
            let indexed = search::rebuild_as(ctx, &Actor::operator(operator)).await?;
            io.line(format!(
                "Indexed {indexed} item row(s) with the {} index.",
                ctx.search.index().name()
            ))
        }
        SearchCommand::Tool(_) => Err(corlith_core::Error::internal(
            "a tool command runs through the tool front",
        )),
    }
}
