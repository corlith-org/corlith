//! `audit verify`: recompute the audit log's hash chain; `audit carry-unknown`: carry a stuck
//! content record as invalid.

use corlith_core::{Error, Result};
use corlith_kernel::governance::Actor;
use corlith_kernel::tools::OperatorKey;

use crate::{AuditCommand, Environment, Io};

/// The most breaks of the content chains listed one by one.
const BREAKS_LISTED: usize = 50;

pub async fn run(
    command: AuditCommand,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    match command {
        AuditCommand::CarryUnknown { row, cut, yes } => {
            let setup = env.setup().await?;
            let operator = Actor::operator(operator);
            let found =
                corlith_kernel::revisions::unknown_record(setup.context(), &operator, row).await?;
            for line in shown(&found) {
                io.line(line)?;
            }
            if !yes {
                return Err(Error::invalid(
                    "yes",
                    "the record is carried as invalid and removed: a newer release will not carry it. Nothing was changed; add --yes to go ahead",
                ));
            }
            corlith_kernel::revisions::carry_unknown(setup.context(), &operator, row, cut).await?;
            io.line(format!(
                "Record {row} was carried into the audit log as invalid, and removed."
            ))
        }
        AuditCommand::Verify { content } => {
            let setup = env.setup().await?;
            let report = corlith_kernel::governance::verify_audit_chain(setup.context()).await?;
            if let Some(problem) = report.problem {
                // The content check still runs (forty-second review AI15): a break of the audit
                // log is permanent, and would otherwise hide the content history for good. What
                // it reads of the log after the break is not to be trusted, and it says so.
                if content {
                    io.line(format!(
                        "The audit log is broken ({problem}); the content check below reads \
                         records after the break that cannot be trusted."
                    ))?;
                    let checked = verify_content(setup.context(), io).await;
                    if let Err(error) = checked {
                        io.line(error.to_string())?;
                    }
                }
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
            if content {
                verify_content(setup.context(), io).await?;
            }
            Ok(())
        }
    }
}

/// What the operator reads before a record is carried as invalid (forty-seventh review AN10): what
/// it says, as JSON (whoever wrote the row chose the text: its control characters are escaped),
/// and what would be lost.
fn shown(found: &corlith_kernel::paths::UnknownRecord) -> Vec<String> {
    let mut lines = vec![
        format!(
            "Record {}: action {}, item {}, written at {}{}.",
            found.row,
            serde_json::Value::from(found.action.as_str()),
            found.item,
            found.recorded_at.to_text(),
            if found.stuck {
                ""
            } else {
                " (less than ten minutes ago: not to be carried yet)"
            }
        ),
        format!("It says it was made by {} (unverified).", found.by),
        format!("It says: {} (unverified).", found.summary),
    ];
    lines.extend(found.cut.iter().map(|(part, bytes)| {
        format!("Its `{part}` is {bytes} bytes long: carried cut, and only with --cut; the rest is lost.")
    }));
    lines
}

/// `audit verify --content`: every item's chain of revisions (`corlith_kernel::revisions`).
/// The operator's command, not a tool: it reads every revision of every item, whoever may see
/// them, so as a tool it would tell a caller about items it may not see.
async fn verify_content(ctx: &corlith_kernel::AppContext, io: &mut Io<'_>) -> Result<()> {
    let report = corlith_kernel::revisions::verify(ctx).await?;
    match &report.heads {
        Some((anchor, at)) => io.line(format!(
            "Chain heads checked: {} record(s), the latest {at} ({anchor}).",
            report.anchors
        ))?,
        None => io.line(
            "No chain heads recorded yet: revisions without a hash and the heads were not \
             checked against a baseline (one is recorded at the next start, and daily).",
        )?,
    }
    // Every break is listed before any failure is reported: one problem never hides the others
    // (forty-fourth review AK14).
    for found in report.breaks.iter().take(BREAKS_LISTED) {
        io.line(format!(
            "item {} revision {}: {}",
            found.item,
            found.revision,
            found.problem.as_str()
        ))?;
    }
    let mut problems = Vec::new();
    if report.stuck_records > 0 {
        problems.push(format!(
            "{} content record(s) have waited too long to reach the audit log: they count as \
             recorded no longer (see `corlith db check-paths`)",
            report.stuck_records
        ));
    }
    if report.heads_changed {
        problems.push(
            "the content history was tampered with: the recorded chain heads no longer give \
             their record's digest"
                .to_owned(),
        );
    }
    if !report.breaks.is_empty() {
        problems.push(format!(
            "the content history was tampered with: {} break(s) in the chains of revisions{}",
            report.breaks.len(),
            if report.breaks.len() > BREAKS_LISTED {
                format!(" (the first {BREAKS_LISTED} are listed)")
            } else {
                String::new()
            }
        ));
    }
    if !problems.is_empty() {
        return Err(Error::conflict(problems.join("; ")));
    }
    io.line(format!(
        "Content history intact: {} item(s), {} revision(s){}.",
        report.items,
        report.revisions,
        if report.unchained > 0 {
            format!(", {} written before the chain existed", report.unchained)
        } else {
            String::new()
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Forty-seventh review AN10: before a record is carried as invalid the operator reads what
    /// it says, whether it is old enough, and what would be lost; whoever wrote the row does not
    /// write to the terminal.
    #[test]
    fn a_record_is_shown_before_it_is_carried() {
        let mut found = corlith_kernel::paths::UnknownRecord {
            row: uuid::Uuid::nil(),
            action: "content.new\u{1b}[2J".to_owned(),
            item: uuid::Uuid::nil(),
            recorded_at: corlith_db::Timestamp::from_datetime(chrono::DateTime::UNIX_EPOCH)
                .expect("a time"),
            stuck: true,
            by: serde_json::json!({ "kind": "account" }),
            summary: serde_json::json!({ "said": "a\nb" }),
            cut: Vec::new(),
        };
        let text = shown(&found).join("\n");
        assert!(text.contains("1970-01-01") && text.contains("content.new"));
        assert!(text.contains(r#"{"kind":"account"}"#), "{text}");
        assert!(!text.contains('\u{1b}') && text.contains(r"a\nb"), "{text}");
        assert!(!text.contains("not to be carried yet") && !text.contains("--cut"));
        found.stuck = false;
        found.cut = vec![("summary", 9000)];
        let text = shown(&found).join("\n");
        assert!(text.contains("not to be carried yet"), "{text}");
        assert!(text.contains("`summary` is 9000 bytes") && text.contains("--cut"));
    }
}
