//! The checks every composition meets on every save (and every working copy when stored).
//!
//! Before anything is parsed: the JSON nesting (at most [`MAX_JSON_DEPTH`]) and the size in
//! bytes (the field's `max_bytes`). Then the strict shape ([`Composition`]: unknown kinds and
//! keys refused), then every rule: the number of parts and the depth of containers, part ids
//! (short, lower case, unique), kinds the field offers with their settings (heading levels,
//! list, table and column counts, code languages, embeddable entity types), the lengths of
//! every text, no control characters, and the inline rules ([`InlineRules`]): marks and links
//! only as the field's text format allows, links only to `http(s)` addresses, `mailto:` or
//! this site's own paths. Messages name positions and limits, never the author's text.

use std::collections::{BTreeSet, HashSet};

use corlith_core::{Message, Text, msg};
use corlith_display::tree::{Mark, Run};
use serde_json::Value;

use crate::MAX_JSON_DEPTH;
use crate::kinds::KindOptions;
use crate::model::{Composition, Part, json_depth_exceeds};
use crate::settings::CompositionSettings;

/// Fixed limits on the pieces of a composition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits;

impl Limits {
    /// Characters of one run.
    pub const RUN_CHARS: usize = 10_000;
    /// Runs in one piece of inline text.
    pub const RUNS: usize = 500;
    /// Bytes of one code part.
    pub const CODE_BYTES: usize = 64 * 1024;
    /// Characters of an alt text, a caption-less description, a citation or a group label.
    pub const SHORT_CHARS: usize = 512;
    /// Characters of a link.
    pub const LINK_CHARS: usize = 2048;
    /// Characters of a part id.
    pub const ID_CHARS: usize = 32;
}

/// What runs may carry, as the field's text format allows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineRules {
    pub strong: bool,
    pub emphasis: bool,
    pub code: bool,
    /// Link schemes allowed (`http`, `https`, `mailto`); empty with `relative` false: no links.
    pub schemes: BTreeSet<String>,
    /// Links to this site's own paths (`/…`).
    pub relative: bool,
}

impl InlineRules {
    /// Every mark and every kind of link: what the field type itself checks (the kernel checks
    /// the field's format on save).
    pub fn all() -> Self {
        Self {
            strong: true,
            emphasis: true,
            code: true,
            schemes: ["http", "https", "mailto"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            relative: true,
        }
    }

    fn allows(&self, mark: Mark) -> bool {
        match mark {
            Mark::Strong => self.strong,
            Mark::Emphasis => self.emphasis,
            Mark::Code => self.code,
        }
    }
}

/// Characters that are invisible or reorder text, refused in links and ids.
fn invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// Text that is fine in a run: no control character but a line break.
fn clean_text(text: &str, allow_tab: bool) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() && c != '\n' && !(allow_tab && c == '\t'))
}

/// What is wrong with one piece of inline text. Ordered as the English wording is, which is
/// the order problems are reported in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum InlineProblem {
    ControlCharacters,
    LinkKind,
    LinkAddress,
    RunTooLong,
    TooManyRuns,
    MarkRepeated,
    MarkForbidden,
}

impl InlineProblem {
    /// The message that names it; its arguments `index` (of the part, from 1) and `kind`
    /// are added by whoever knows the part.
    fn message(self) -> Message {
        match self {
            Self::ControlCharacters => msg!("composition-part-control"),
            Self::LinkKind => msg!("composition-part-link-kind"),
            Self::LinkAddress => msg!("composition-part-link-address"),
            Self::RunTooLong => msg!("composition-part-run-long"),
            Self::TooManyRuns => msg!("composition-part-runs-many"),
            Self::MarkRepeated => msg!("composition-part-mark-repeated"),
            Self::MarkForbidden => msg!("composition-part-mark-forbidden"),
        }
    }
}

/// Why `href` may not be a run's link under `rules`, if it may not.
pub fn check_link(href: &str, rules: &InlineRules) -> Option<InlineProblem> {
    if href.is_empty()
        || href.chars().count() > Limits::LINK_CHARS
        || href
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || invisible(c) || c == '\\')
    {
        return Some(InlineProblem::LinkAddress);
    }
    let lower = href.to_ascii_lowercase();
    let scheme = if lower.starts_with("https://") {
        Some("https")
    } else if lower.starts_with("http://") {
        Some("http")
    } else if lower.starts_with("mailto:") {
        Some("mailto")
    } else {
        None
    };
    match scheme {
        Some(scheme) if !rules.schemes.contains(scheme) => Some(InlineProblem::LinkKind),
        Some("mailto") => {
            let address = &href["mailto:".len()..];
            let valid = address.contains('@') && !address.contains(['/', '<', '>', '"']);
            (!valid).then_some(InlineProblem::LinkAddress)
        }
        Some(_) => {
            (!corlith_display::registry::is_web_address(href)).then_some(InlineProblem::LinkAddress)
        }
        None if href.starts_with('/') && !href.starts_with("//") => {
            (!rules.relative).then_some(InlineProblem::LinkKind)
        }
        None => Some(InlineProblem::LinkAddress),
    }
}

/// The problems of one piece of inline text under `rules` (empty when it is fine).
pub fn inline_problems(runs: &[Run], rules: &InlineRules) -> Vec<InlineProblem> {
    let mut problems = Vec::new();
    if runs.len() > Limits::RUNS {
        problems.push(InlineProblem::TooManyRuns);
    }
    for run in runs {
        if run.text.chars().count() > Limits::RUN_CHARS {
            problems.push(InlineProblem::RunTooLong);
        }
        if !clean_text(&run.text, false) {
            problems.push(InlineProblem::ControlCharacters);
        }
        let mut seen = BTreeSet::new();
        for mark in &run.marks {
            if !seen.insert(*mark) {
                problems.push(InlineProblem::MarkRepeated);
            }
            if !rules.allows(*mark) {
                problems.push(InlineProblem::MarkForbidden);
            }
        }
        if let Some(problem) = run.link.as_deref().and_then(|href| check_link(href, rules)) {
            problems.push(problem);
        }
    }
    problems.sort_unstable();
    problems.dedup();
    problems
}

/// The marks and links of every run of `composition` checked again under `rules` (the
/// kernel's check of the field's text format): problems keyed by part position.
pub fn check_links(composition: &Composition, rules: &InlineRules) -> Vec<Text> {
    let mut out = Vec::new();
    for (index, (part, _)) in composition.walk().into_iter().enumerate() {
        for runs in part.inline() {
            for problem in inline_problems(runs, rules) {
                out.push(
                    problem
                        .message()
                        .arg("index", index + 1)
                        .arg("kind", part.kind())
                        .into(),
                );
            }
        }
    }
    out.dedup();
    out
}

fn short_ok(text: &str) -> bool {
    text.chars().count() <= Limits::SHORT_CHARS && clean_text(text, false)
}

fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= Limits::ID_CHARS
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// `value` checked as a composition of a field with `settings`, its runs under `rules`:
/// the parsed composition, or every problem (never quoting the author's text).
pub fn check(
    value: &Value,
    settings: &CompositionSettings,
    rules: &InlineRules,
) -> Result<Composition, Vec<Text>> {
    if json_depth_exceeds(value, MAX_JSON_DEPTH) {
        return Err(vec![msg!("composition-too-deep").into()]);
    }
    let bytes = serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX);
    if bytes > settings.max_bytes as usize {
        return Err(vec![
            msg!("composition-too-large", max = settings.max_bytes).into(),
        ]);
    }
    let Some(parts) = value.get("parts").and_then(Value::as_array) else {
        return Err(vec![msg!("composition-not-object").into()]);
    };
    // Each top-level part on its own, so the problem can say which one.
    let mut problems = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        if serde_json::from_value::<Part>(part.clone()).is_err() {
            problems.push(msg!("composition-bad-part", index = index + 1).into());
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let Some(composition) = Composition::from_value(value) else {
        return Err(vec![msg!("composition-unknown-key").into()]);
    };
    let walked = composition.walk();
    if walked.len() > settings.max_parts as usize {
        return Err(vec![
            msg!("composition-too-many-parts", max = settings.max_parts).into(),
        ]);
    }
    let mut ids = HashSet::new();
    for (index, (part, depth)) in walked.into_iter().enumerate() {
        let mut say = |problem: Message| {
            problems.push(
                problem
                    .arg("index", index + 1)
                    .arg("kind", part.kind())
                    .into(),
            );
        };
        if depth > settings.max_depth {
            say(msg!("composition-part-nested", max = settings.max_depth));
        }
        if !id_ok(part.id()) {
            say(msg!("composition-part-id-shape"));
        } else if !ids.insert(part.id()) {
            say(msg!("composition-part-id-twice"));
        }
        let Some(options) = settings.kind(part.kind()) else {
            say(msg!("composition-part-kind-not-offered"));
            continue;
        };
        for runs in part.inline() {
            for problem in inline_problems(runs, rules) {
                say(problem.message());
            }
        }
        match (part, options) {
            (Part::Heading { level, .. }, KindOptions::Heading(heading)) => {
                if !heading.levels.contains(level) {
                    say(msg!("composition-part-heading-level"));
                }
            }
            (Part::List { items, .. }, KindOptions::List(list)) => {
                if items.is_empty() || items.len() > usize::from(list.max_items) {
                    say(msg!("composition-part-list-items", max = list.max_items));
                }
            }
            (Part::Quote { citation, .. }, _) => {
                if citation.as_deref().is_some_and(|text| !short_ok(text)) {
                    say(msg!("composition-part-citation"));
                }
            }
            (Part::Code { text, language, .. }, KindOptions::Code(code)) => {
                if text.len() > Limits::CODE_BYTES || !clean_text(text, true) {
                    say(msg!("composition-part-code"));
                }
                if let Some(language) = language
                    && !code.languages.is_empty()
                    && !code.languages.contains(language)
                {
                    say(msg!("composition-part-code-language"));
                }
            }
            (Part::Image { alt, .. }, _) => {
                if alt.trim().is_empty() || !short_ok(alt) {
                    say(msg!("composition-part-image-alt"));
                }
            }
            (Part::File { description, .. }, _) => {
                if description.as_deref().is_some_and(|text| !short_ok(text)) {
                    say(msg!("composition-part-file-description"));
                }
            }
            (Part::Embed { entity_type, .. }, KindOptions::Embed(embed)) => {
                if !embed.types.contains(entity_type) {
                    say(msg!("composition-part-embed-type"));
                }
            }
            (Part::Table { rows, .. }, KindOptions::Table(table)) => {
                if rows.is_empty() || rows.len() > usize::from(table.max_rows) {
                    say(msg!("composition-part-table-rows", max = table.max_rows));
                }
                if rows
                    .iter()
                    .any(|row| row.is_empty() || row.len() > usize::from(table.max_columns))
                {
                    say(msg!(
                        "composition-part-table-cells",
                        max = table.max_columns
                    ));
                }
            }
            (Part::Columns { columns, .. }, KindOptions::Columns(options)) => {
                if columns.len() < 2 || columns.len() > usize::from(options.max) {
                    say(msg!("composition-part-columns", max = options.max));
                }
            }
            (Part::Group { label, .. }, _)
                if label.as_deref().is_some_and(|text| !short_ok(text)) =>
            {
                say(msg!("composition-part-group-label"));
            }
            _ => {}
        }
    }
    if problems.is_empty() {
        Ok(composition)
    } else {
        problems.dedup();
        Err(problems)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    fn defaults() -> CompositionSettings {
        CompositionSettings::parse(&Value::Null).expect("defaults")
    }

    fn problems(value: Value) -> Vec<Text> {
        check(&value, &defaults(), &InlineRules::all()).expect_err("refused")
    }

    fn paragraph(runs: Value) -> Value {
        json!({ "parts": [{ "kind": "paragraph", "id": "p", "text": runs }] })
    }

    #[test]
    fn a_valid_composition_passes() {
        let value = json!({ "parts": [
            { "kind": "heading", "id": "h", "level": 2, "text": [{ "text": "Title" }] },
            { "kind": "paragraph", "id": "p", "text": [
                { "text": "Hello " },
                { "text": "world", "marks": ["strong", "emphasis"], "link": "https://example.com/x?y=1" },
                { "text": " and ", "link": "/about" },
                { "text": "mail", "link": "mailto:a@example.com" }
            ] },
            { "kind": "list", "id": "l", "ordered": true, "items": [[{ "text": "one" }], [{ "text": "two" }]] },
            { "kind": "quote", "id": "q", "text": [{ "text": "Said" }], "citation": "Someone" },
            { "kind": "code", "id": "c", "text": "fn main() {\n\tprintln!(\"<b>\");\n}", "language": "rust" },
            { "kind": "separator", "id": "s" },
            { "kind": "table", "id": "t", "header": true, "rows": [[[{ "text": "a" }], [{ "text": "b" }]]] },
            { "kind": "columns", "id": "cols", "columns": [
                { "parts": [{ "kind": "image", "id": "i", "file": Uuid::now_v7(), "alt": "A cat" }] },
                { "parts": [{ "kind": "file", "id": "f", "file": Uuid::now_v7() }] }
            ] },
            { "kind": "group", "id": "g", "label": "Aside", "parts": [
                { "kind": "embed", "id": "e", "entity_type": "content", "item": Uuid::now_v7() }
            ] }
        ] });
        let composition = check(&value, &defaults(), &InlineRules::all()).expect("valid");
        assert_eq!(composition.walk().len(), 12);
    }

    #[test]
    fn unknown_kinds_and_attributes_are_refused() {
        for value in [
            json!({ "parts": [{ "kind": "script", "id": "x", "text": "alert(1)" }] }),
            json!({ "parts": [{ "kind": "paragraph", "id": "x", "text": [], "onclick": "alert(1)" }] }),
            json!({ "parts": [{ "kind": "paragraph", "id": "x", "text": [{ "text": "a", "html": "<img src=x onerror=alert(1)>" }] }] }),
            json!({ "parts": [{ "kind": "paragraph", "id": "x", "text": [{ "text": "a", "marks": ["underline"] }] }] }),
            json!({ "parts": [{ "kind": "image", "id": "x", "file": Uuid::now_v7(), "alt": "a", "src": "javascript:alert(1)" }] }),
            json!({ "parts": [{ "kind": "columns", "id": "x", "columns": [{ "parts": [], "style": "x" }, { "parts": [] }] }] }),
            json!({ "parts": [{ "kind": "group", "id": "x", "parts": [{ "kind": "raw_html", "id": "y" }] }] }),
            json!({ "parts": [], "version": 2 }),
            json!({ "parts": "<p>x</p>" }),
            json!("<p>x</p>"),
        ] {
            let found = problems(value.clone());
            assert!(!found.is_empty(), "{value}");
            // Never quoting what was sent.
            let all = found.join(" ");
            for secret in ["alert", "onerror", "javascript", "<p>"] {
                assert!(!all.contains(secret), "{all}");
            }
        }
    }

    #[test]
    fn markup_and_scripts_cannot_hide_in_links_or_text() {
        for link in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            " javascript:alert(1)",
            "java\u{0}script:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:x",
            "//evil.example/x",
            "/\\evil.example",
            "https://",
            "https://exa mple.com",
            "https://example.com/\u{202E}gpj.exe",
            "mailto:<script>@x",
            "",
            "#top",
        ] {
            let found = problems(paragraph(json!([{ "text": "x", "link": link }])));
            assert!(
                found.iter().any(|p| p.contains("link")),
                "{link:?}: {found:?}"
            );
        }
        // Text is text: markup in it is stored as typed and rendered escaped, but control
        // characters are refused.
        assert!(
            check(
                &paragraph(json!([{ "text": "<script>alert(1)</script>" }])),
                &defaults(),
                &InlineRules::all()
            )
            .is_ok()
        );
        assert!(!problems(paragraph(json!([{ "text": "a\u{0}b" }]))).is_empty());
        assert!(
            !problems(paragraph(
                json!([{ "text": "a", "marks": ["strong", "strong"] }])
            ))
            .is_empty()
        );
    }

    #[test]
    fn marks_and_links_follow_the_inline_rules() {
        let plain = InlineRules {
            strong: false,
            emphasis: true,
            code: false,
            schemes: BTreeSet::from(["https".to_owned()]),
            relative: false,
        };
        let value = paragraph(json!([
            { "text": "a", "marks": ["strong"] },
            { "text": "b", "link": "/about" },
            { "text": "c", "link": "http://example.com" },
            { "text": "d", "link": "https://example.com", "marks": ["emphasis"] }
        ]));
        let found = check(&value, &defaults(), &plain).expect_err("refused");
        assert!(
            found
                .iter()
                .any(|p| p.contains("mark its text format does not allow"))
        );
        assert!(found.iter().any(|p| p.contains("link of a kind")));
        let composition = Composition::from_value(&value).expect("shape");
        assert!(!check_links(&composition, &plain).is_empty());
        assert!(check_links(&composition, &InlineRules::all()).is_empty());
    }

    #[test]
    fn size_depth_and_count_are_bounded() {
        // Deep JSON is refused before it is parsed.
        let mut deep = json!({ "kind": "separator", "id": "s" });
        for level in 0..60 {
            deep = json!({ "kind": "group", "id": format!("g{level}"), "parts": [deep] });
        }
        assert_eq!(
            problems(json!({ "parts": [deep] })),
            ["is nested too deeply"]
        );
        // Containers deeper than the field allows.
        let mut nested = json!({ "kind": "separator", "id": "s" });
        for level in 0..4 {
            nested = json!({ "kind": "group", "id": format!("g{level}"), "parts": [nested] });
        }
        assert!(
            problems(json!({ "parts": [nested] }))
                .iter()
                .any(|p| p.contains("nested deeper than 3"))
        );
        // Too many parts.
        let many: Vec<Value> = (0..201)
            .map(|i| json!({ "kind": "separator", "id": format!("s{i}") }))
            .collect();
        assert_eq!(
            problems(json!({ "parts": many })),
            ["has more than 200 parts"]
        );
        // Too many bytes.
        let long = "x".repeat(9000);
        let big: Vec<Value> = (0..40)
            .map(|i| json!({ "kind": "paragraph", "id": format!("p{i}"), "text": [{ "text": long }] }))
            .collect();
        assert_eq!(
            problems(json!({ "parts": big })),
            ["is larger than 262144 bytes"]
        );
        // A run too long, too many runs, a list too long.
        assert!(!problems(paragraph(json!([{ "text": "y".repeat(10_001) }]))).is_empty());
        let runs: Vec<Value> = (0..501).map(|_| json!({ "text": "z" })).collect();
        assert!(!problems(paragraph(Value::Array(runs))).is_empty());
    }

    #[test]
    fn ids_kinds_and_kind_settings_are_enforced() {
        let narrow = CompositionSettings::parse(&json!({
            "kinds": { "paragraph": {}, "heading": { "levels": [2] }, "columns": { "max": 2 },
                       "embed": { "types": ["term"] }, "code": { "languages": ["rust"] } }
        }))
        .expect("valid");
        let check_narrow = |value: Value| check(&value, &narrow, &InlineRules::all());
        let refused = |value: Value, needle: &str| {
            let found = check_narrow(value.clone()).expect_err("refused");
            assert!(
                found.iter().any(|p| p.contains(needle)),
                "{value}: {found:?}"
            );
        };
        refused(
            json!({ "parts": [{ "kind": "separator", "id": "s" }] }),
            "not a kind of part this field offers",
        );
        refused(
            json!({ "parts": [{ "kind": "heading", "id": "h", "level": 1, "text": [] }] }),
            "heading level",
        );
        refused(
            json!({ "parts": [{ "kind": "columns", "id": "c", "columns": [{ "parts": [] }, { "parts": [] }, { "parts": [] }] }] }),
            "2 to 2 columns",
        );
        refused(
            json!({ "parts": [{ "kind": "embed", "id": "e", "entity_type": "content", "item": Uuid::now_v7() }] }),
            "type this field does not offer",
        );
        refused(
            json!({ "parts": [{ "kind": "code", "id": "c", "text": "x", "language": "python" }] }),
            "language",
        );
        refused(
            json!({ "parts": [{ "kind": "paragraph", "id": "a", "text": [] }, { "kind": "paragraph", "id": "a", "text": [] }] }),
            "same id",
        );
        refused(
            json!({ "parts": [{ "kind": "paragraph", "id": "Bad Id", "text": [] }] }),
            "has an id",
        );
        assert!(
            problems(json!({ "parts": [{ "kind": "image", "id": "i", "file": Uuid::now_v7(), "alt": " " }] }))
                .iter()
                .any(|p| p.contains("text alternative"))
        );
        assert!(
            problems(json!({ "parts": [{ "kind": "table", "id": "t", "rows": [[]] }] }))
                .iter()
                .any(|p| p.contains("cells"))
        );
    }
}
