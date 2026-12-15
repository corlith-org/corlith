//! Resource limits: hostile input of the largest accepted size ends quickly, with output
//! or a typed error, through every built-in format. A quadratic step anywhere would take
//! minutes on these inputs; the bound is generous for slow, unoptimised test builds.

mod common;

use std::time::{Duration, Instant};

use common::built_in;
use corlith_text::{FilterRegistry, Limits, TextError, TextFormat};

const BOUND: Duration = Duration::from_secs(20);

/// `unit` repeated to just under the default input limit (with `prefix` and `suffix`).
fn fill(prefix: &str, unit: &str, suffix: &str) -> String {
    let room = Limits::DEFAULT.max_input_bytes - prefix.len() - suffix.len();
    let mut out = String::with_capacity(Limits::DEFAULT.max_input_bytes);
    out.push_str(prefix);
    out.push_str(&unit.repeat(room / unit.len()));
    out.push_str(suffix);
    out
}

fn hostile() -> Vec<(&'static str, String)> {
    let mut distinct_formatting = String::from("<p>");
    for i in 0..2_000 {
        distinct_formatting.push_str(&format!("<b data-i={i}>"));
    }
    distinct_formatting.push_str("</p>");
    vec![
        ("deep divs", fill("", "<div>", "")),
        ("deep spans", fill("", "<span>", "")),
        ("deep lists", fill("", "<ul><li>", "")),
        ("deep blockquotes", fill("", "<blockquote>", "")),
        ("deep tables", fill("", "<table><tr><td>", "")),
        ("many paragraphs", fill("", "<p>x</p>", "")),
        ("unclosed formatting", fill("", "<b><i>", "")),
        (
            "formatting reconstruction",
            fill(&distinct_formatting, "<p>x</p>", ""),
        ),
        ("adoption agency", fill("", "<a><p><a>x</a></p>", "")),
        ("foster parenting", fill("<table>", "x<b>y</b>", "</table>")),
        ("end tags in scope", fill(&"<div>".repeat(40), "</p>", "")),
        ("many attributes", fill("<p ", "a=b ", ">")),
        (
            "long attribute",
            fill("<a href=\"https://x.test/", "a", "\">x</a>"),
        ),
        ("long text", fill("", "abc ", "")),
        ("entities", fill("", "&amp;&#106;&lt;", "")),
        ("comments", fill("", "<!--x-->", "")),
        ("unterminated comment", fill("<!--", "-", "")),
        ("brackets", fill("", "<", "")),
        ("ampersands", fill("", "&", "")),
        ("urls", fill("", "http://a.test ", "")),
        ("one long url", fill("http://a.test/", ")", "")),
        ("line breaks", fill("", "\n", "")),
        ("blank-line paragraphs", fill("", "x\n\n", "")),
        ("srcset", fill("<img srcset=\"", "a.png 1x, ", "\">")),
        ("headings", fill("", "<h2>a</h2>", "")),
        ("same headings", fill("", "<h2>section</h2>", "")),
        ("markdown brackets", fill("", "[", "")),
        ("markdown emphasis", fill("", "*a", "")),
        ("markdown nested quotes", fill("", ">", "x")),
        ("markdown nested lists", fill("", "- ", "x")),
        ("markdown backticks", fill("", "`", "")),
        ("markdown link definitions", fill("", "[a]: b\n", "")),
        (
            "markdown references",
            fill("[a]: https://x.test\n", "[a] ", ""),
        ),
        ("markdown tables", fill("|a|\n|-|\n", "|b|\n", "")),
        ("markdown pipes", fill("", "|", "")),
        ("svg", fill("", "<svg><a>", "")),
        ("select", fill("<select>", "<option>x", "")),
    ]
}

#[test]
fn hostile_input_ends_quickly_in_every_format() {
    let formats = built_in();
    for (name, input) in hostile() {
        assert!(input.len() <= Limits::DEFAULT.max_input_bytes, "{name}");
        for format in &formats {
            // Only the rendering is timed; the checks of its output run afterwards.
            let started = Instant::now();
            let rendered = format.render(&input);
            let elapsed = started.elapsed();
            assert!(
                elapsed < BOUND,
                "{name} with {}: {elapsed:?}",
                format.format().name
            );
            match rendered {
                Ok(html) => common::assert_safe(html.as_str(), format, name),
                Err(error) => assert!(error.is_input_error(), "{name}: {error}"),
            }
        }
    }
}

#[test]
fn depth_and_element_limits_are_typed_errors() {
    let rich = common::compiled(TextFormat::rich().expect("built in"));
    assert_eq!(
        rich.render(&"<div>".repeat(Limits::DEFAULT.max_depth + 1))
            .err(),
        Some(TextError::TooDeep {
            limit: Limits::DEFAULT.max_depth
        })
    );
    assert!(
        rich.render(&"<div>".repeat(Limits::DEFAULT.max_depth - 1))
            .is_ok()
    );
    assert_eq!(
        rich.render(&"<b></b>".repeat(Limits::DEFAULT.max_elements + 1))
            .err(),
        Some(TextError::TooManyElements {
            limit: Limits::DEFAULT.max_elements
        })
    );
    assert_eq!(
        rich.render(&"x".repeat(Limits::DEFAULT.max_input_bytes + 1))
            .err(),
        Some(TextError::InputTooLarge {
            size: Limits::DEFAULT.max_input_bytes + 1,
            limit: Limits::DEFAULT.max_input_bytes
        })
    );
    // Escaping can grow text fivefold, past the output budget.
    assert_eq!(
        common::compiled(TextFormat::plain().expect("built in"))
            .render(&"&".repeat(Limits::DEFAULT.max_input_bytes))
            .err(),
        Some(TextError::OutputTooLarge {
            limit: Limits::DEFAULT.max_output_bytes
        })
    );
}

#[test]
fn the_formatting_reconstruction_bomb_is_refused_before_it_grows() {
    // Distinct formatting elements stay "active" after their paragraph closes, and every
    // later paragraph recreates all of them: N of them and M paragraphs would make N*M
    // elements. Parsing stops at the element budget instead.
    let mut input = String::from("<p>");
    for i in 0..5_000 {
        input.push_str(&format!("<b data-i={i}>"));
    }
    input.push_str("</p>");
    input.push_str(&"<p>x</p>".repeat(5_000));
    let rich = common::compiled(TextFormat::rich().expect("built in"));
    let started = Instant::now();
    // The formatting elements nest, so the depth budget is what stops it here; with a
    // larger depth budget the element budget does.
    assert_eq!(
        rich.render(&input).err(),
        Some(TextError::TooDeep {
            limit: Limits::DEFAULT.max_depth
        })
    );
    assert!(started.elapsed() < BOUND);
    let mut deep = TextFormat::rich().expect("built in");
    deep.limits.max_depth = Limits::CEILING.max_depth;
    let deep = deep.compile(&FilterRegistry::new()).expect("ok");
    let mut input = String::from("<p>");
    for i in 0..200 {
        input.push_str(&format!("<b data-i={i}>"));
    }
    input.push_str("</p>");
    input.push_str(&"<p>x</p>".repeat(5_000));
    let started = Instant::now();
    assert_eq!(
        deep.render(&input).err(),
        Some(TextError::TooManyElements {
            limit: Limits::DEFAULT.max_elements
        })
    );
    assert!(started.elapsed() < BOUND);
}

#[test]
fn custom_limits_apply_to_every_stage() {
    let mut format = TextFormat::markdown().expect("built in");
    format.limits = Limits {
        max_input_bytes: 1_000,
        max_output_bytes: 2_000,
        max_depth: 4,
        max_elements: 50,
    };
    let format = format.compile(&FilterRegistry::new()).expect("ok");
    assert_eq!(
        format.render(&"> ".repeat(10)).err(),
        Some(TextError::TooDeep { limit: 4 })
    );
    assert_eq!(
        format.render(&"- a\n".repeat(60)).err(),
        Some(TextError::TooManyElements { limit: 50 })
    );
    assert_eq!(
        format.render(&"x".repeat(1_001)).err(),
        Some(TextError::InputTooLarge {
            size: 1_001,
            limit: 1_000
        })
    );
    assert!(format.render("*fine*").is_ok());
}
