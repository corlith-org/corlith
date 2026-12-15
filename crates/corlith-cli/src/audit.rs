//! `audit verify`: recompute the audit log's hash chain.

use corlith_core::{Error, Result};

use crate::{AuditCommand, Environment, Io};

pub async fn run(command: AuditCommand, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    match command {
        AuditCommand::Verify => {
            let setup = env.setup().await?;
            let report = corlith_kernel::governance::verify_audit_chain(setup.context()).await?;
            if let Some(problem) = report.problem {
                return Err(Error::conflict(format!(
                    "the audit log was tampered with: {problem}"
                )));
            }
            io.line(format!(
                "Audit log intact: {} chained record(s){}.",
                report.records,
                if report.unchained > 0 {
                    format!(" and {} written before the chain existed", report.unchained)
                } else {
                    String::new()
                }
            ))?;
            if let (Some(seq), Some(hash)) = (report.head_seq, report.head_hash) {
                io.line(format!(
                    "Head: record {seq}, hash {hash} (note it outside the database to detect \
                     a rewrite of the whole log later)."
                ))?;
            }
            Ok(())
        }
    }
}
