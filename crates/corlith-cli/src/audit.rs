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

/// `value` as JSON that a terminal shows as it is: besides the control characters JSON itself
/// escapes, every character that is not seen or that changes the direction of the text around it
/// ([`corlith_i18n::catalogue::unseen_char`], the one list of them), and every space but the
/// ordinary one, is written as its `\u` escape (forty-ninth review AP17, fiftieth review AQ13). So
/// is a code point `unicode-properties` does not know as a character, which no font shows as what
/// it is, and an accent that would be drawn on a quotation mark or on an escape, not on a letter
/// of the text (fifty-second review AS7). Letters that look like others are shown as they are, and so are
/// those written from right to left, though they turn the order of what stands beside them: text
/// in those scripts could not be read otherwise.
fn escaped(value: &serde_json::Value) -> String {
    use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory};
    let mut out = String::new();
    // Whether the character before is one of the text, shown as it is.
    let mut carries = false;
    // Characters left of an escape JSON itself wrote: the letter that ends `\n` is none of the
    // text's (fifty-fifth review AV5).
    let mut escape = 0_u8;
    for c in value.to_string().chars() {
        let escaping = escape > 0;
        escape = match (escape, c) {
            (0, '\\') => 1,
            (1, 'u') => 4,
            (left, _) => left.saturating_sub(1),
        };
        let hidden = corlith_i18n::catalogue::unseen_char(c)
            || (c.is_whitespace() && c != ' ')
            || c.general_category() == GeneralCategory::Unassigned
            || (c.general_category_group() == GeneralCategoryGroup::Mark && !carries);
        carries = !hidden && !escaping && !matches!(c, '"' | '\\');
        if hidden {
            let mut units = [0; 2];
            for unit in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// What the operator reads before a record is carried as invalid (forty-seventh review AN10): what
/// it says, as JSON (whoever wrote the row chose the text: see [`escaped`]), and what would be
/// lost.
fn shown(found: &corlith_kernel::paths::UnknownRecord) -> Vec<String> {
    let mut lines = vec![
        format!(
            "Record {}: action {}, item {}, written at {}{}.",
            found.row,
            escaped(&serde_json::Value::from(found.action.as_str())),
            found.item,
            found.recorded_at.to_text(),
            if found.stuck {
                ""
            } else {
                " (less than ten minutes ago: not to be carried yet)"
            }
        ),
        format!(
            "It says it was made by {} (unverified).",
            escaped(&found.by)
        ),
        format!("It says: {} (unverified).", escaped(&found.summary)),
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
    for (run, at) in &report.unfinished_imports {
        io.line(format!(
            "content import {run}, started {at}, has no record of its end: it was cut short, \
             or is still running (see its items' latest revisions)"
        ))?;
    }
    let mut problems = Vec::new();
    for run in &report.changed_imports {
        problems.push(format!(
            "the content history was tampered with: the revisions content import {run} wrote no \
             longer give its record's digest"
        ));
    }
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
    use serde_json::json;

    /// Fiftieth review AQ13: every character that is not seen, and every space that is not the
    /// ordinary one, is written as its escape; what is seen is not.
    #[test]
    fn nothing_unseen_is_shown_as_it_is() {
        // Unicode 16: `Default_Ignorable_Code_Point`, then `White_Space` but U+0020, then blanks.
        let ranges = [
            (0x00AD, 0x00AD),
            (0x034F, 0x034F),
            (0x061C, 0x061C),
            (0x115F, 0x1160),
            (0x17B4, 0x17B5),
            (0x180B, 0x180F),
            (0x200B, 0x200F),
            (0x202A, 0x202E),
            (0x2060, 0x206F),
            (0x3164, 0x3164),
            (0xFE00, 0xFE0F),
            (0xFEFF, 0xFEFF),
            (0xFFA0, 0xFFA0),
            (0xFFF0, 0xFFF8),
            (0x1BCA0, 0x1BCA3),
            (0x1D173, 0x1D17A),
            (0xE0000, 0xE0FFF),
            (0x0009, 0x000D),
            (0x0085, 0x0085),
            (0x00A0, 0x00A0),
            (0x1680, 0x1680),
            (0x2000, 0x200A),
            (0x2028, 0x2029),
            (0x202F, 0x202F),
            (0x205F, 0x205F),
            (0x3000, 0x3000),
            (0x2800, 0x2800),
            (0xFFFC, 0xFFFC),
        ];
        for c in ranges
            .into_iter()
            .flat_map(|(first, last)| (first..=last).filter_map(char::from_u32))
        {
            let said = serde_json::Value::from(format!("a{c}b"));
            let shown = escaped(&said);
            assert!(shown.is_ascii(), "U+{:04X} is shown: {shown}", u32::from(c));
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&shown).expect("JSON"),
                said
            );
        }
        for seen in ["a b", "שלום é", "日本語", "नमस्ते", "a👍🏽b", "\u{FFFD}"]
        {
            assert_eq!(escaped(&json!(seen)), format!("\"{seen}\""));
        }
    }

    /// Fifty-second review AS7: what no font shows as what it is, and an accent on something that
    /// is not the text's; accents and vowel signs on letters are shown.
    #[test]
    fn unknown_characters_and_stray_accents_are_escaped() {
        for (said, expected) in [
            ("a\u{378}b", r#""a\u0378b""#),
            ("a\u{13440}", r#""a\ud80d\udc40""#),
            ("\u{301}a", r#""\u0301a""#),
            ("\\\u{338}", r#""\\\u0338""#),
            ("a\u{200b}\u{338}\u{338}", r#""a\u200b\u0338\u0338""#),
            // Fifty-fifth review AV5: after an escape of JSON's own, short or long.
            ("a\n\u{301}", r#""a\n\u0301""#),
            ("\t\u{301}\u{301}", r#""\t\u0301\u0301""#),
            ("\u{1b}\u{301}", r#""\u001b\u0301""#),
            ("\"\u{301}", r#""\"\u0301""#),
            // A letter after one is the text's again, an accent on it too.
            ("\\ne\u{301}", "\"\\\\ne\u{301}\""),
            ("\u{1b}u\u{301}", "\"\\u001bu\u{301}\""),
        ] {
            let shown = escaped(&json!(said));
            assert_eq!(shown, expected);
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&shown).expect("JSON"),
                json!(said)
            );
        }
        for seen in [
            "e\u{301}",
            "กำลัง",
            "தமிழ்",
            "မြန်မာ",
            "עִבְרִית",
            "العَرَبِيَّة",
            "ខ្មែរ",
        ] {
            assert_eq!(escaped(&json!(seen)), format!("\"{seen}\""));
        }
    }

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
        // Forty-ninth review AP17 (exploit): nor does it turn the line around, hide a character
        // or send a control character JSON leaves as it is; other scripts stay readable.
        for hidden in [
            '\u{202E}',
            '\u{2066}',
            '\u{200F}',
            '\u{061C}',
            '\u{200B}',
            '\u{9B}',
            '\u{7F}',
            '\u{E0041}',
        ] {
            let said = json!({ "said": format!("a{hidden}b שלום é") });
            found.action = format!("content.{hidden}new");
            found.by = said.clone();
            found.summary = said.clone();
            let lines = shown(&found);
            assert!(!lines.iter().any(|line| line.contains(hidden)), "{lines:?}");
            assert!(lines[2].contains("b שלום é"), "{lines:?}");
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&escaped(&said)).expect("JSON"),
                said,
                "the same text, escaped"
            );
        }
        found.stuck = false;
        found.cut = vec![("summary", 9000)];
        let text = shown(&found).join("\n");
        assert!(text.contains("not to be carried yet"), "{text}");
        assert!(text.contains("`summary` is 9000 bytes") && text.contains("--cut"));
    }
}
