//! Resource limits: hostile input of the largest accepted size ends quickly, with output
//! or a typed error, through every built-in format. The bound is generous for slow,
//! unoptimised test builds, so a quadratic step can stay under it. Unit tests find those: they
//! count the steps charged for each kind of work, which no slow machine changes (`src/dom.rs`), and
//! measure the serializer, the filters and the whole parser at two sizes (`growth.rs`).

mod common;

use std::time::{Duration, Instant};

use common::built_in;
use corlith_text::{CompiledFormat, FilterRegistry, Limits, SafeHtml, TextError, TextFormat};

/// The longest a hostile input may take on a machine as fast as a desktop computer.
const BOUND: Duration = Duration::from_secs(20);
/// On a slower or busier one: as many times what ordinary text takes there at that moment. The
/// slowest input takes nine times as long; thirty times is about [`BOUND`] on a desktop computer.
const TIMES: u32 = 30;
/// The longest it may take however slow the machine is, so that a change that slows ordinary text
/// as much as hostile text is found, too. The slowest input takes 6 s on a desktop computer.
const LONGEST: Duration = Duration::from_secs(120);
/// Tries before an input counts as too slow: other work on the machine only ever adds time.
const TRIES: usize = 3;

/// Whether a rendering that `took` so long is too slow where ordinary text takes `control`.
fn too_slow(took: Duration, control: Duration) -> bool {
    took >= LONGEST || took >= BOUND && took >= control * TIMES
}

#[test]
fn no_machine_is_slow_enough_for_any_duration() {
    let seconds = Duration::from_secs;
    assert!(!too_slow(seconds(19), Duration::ZERO));
    assert!(too_slow(seconds(20), seconds(0)));
    // Thirty times the ordinary text of a slow machine.
    assert!(!too_slow(seconds(59), seconds(2)));
    assert!(too_slow(seconds(60), seconds(2)));
    // Fifty-fourth review, AU7: whatever ordinary text takes.
    assert!(!too_slow(seconds(119), seconds(60)));
    assert!(too_slow(seconds(120), seconds(60)));
}

/// `input` rendered, which must not take too long.
fn render_quickly(format: &CompiledFormat, name: &str, input: &str) -> Result<SafeHtml, TextError> {
    let timed = |text: &str| {
        let started = Instant::now();
        let rendered = format.render(text);
        (rendered, started.elapsed())
    };
    let mut took = Vec::new();
    for _ in 0..TRIES {
        let (rendered, elapsed) = timed(input);
        if elapsed < BOUND {
            return rendered;
        }
        let ordinary = "<p>Some words, a <b>few</b> of them bold, and then more.</p>\n";
        let (accepted, control) = timed(&fill("", ordinary, ""));
        assert!(accepted.is_ok(), "ordinary text is accepted");
        if !too_slow(elapsed, control) {
            return rendered;
        }
        took.push((elapsed, control));
    }
    let format = &format.format().name;
    panic!("{name} with {format}, and ordinary text: {took:?}");
}

/// `unit` repeated to just under the default input limit (with `prefix` and `suffix`).
fn fill(prefix: &str, unit: &str, suffix: &str) -> String {
    let room = Limits::DEFAULT.max_input_bytes - prefix.len() - suffix.len();
    let mut out = String::with_capacity(Limits::DEFAULT.max_input_bytes);
    out.push_str(prefix);
    out.push_str(&unit.repeat(room / unit.len()));
    out.push_str(suffix);
    out
}

/// `n` different attribute names, the shortest there are.
fn names(n: usize) -> Vec<String> {
    let characters: Vec<char> = ('a'..='z')
        .chain('0'..='9')
        .chain("!#$%()*+,-.:;?@[]^_`{|}~".chars())
        .collect();
    let mut names = vec![String::new()];
    let mut from = 0;
    while names.len() <= n {
        let to = names.len();
        for i in from..to {
            for c in &characters {
                names.push(format!("{}{c}", names[i]));
            }
        }
        from = to;
    }
    names.drain(1..=n).collect()
}

/// A `p` with `n` different attributes.
fn tag_of(n: usize) -> String {
    format!("<p {}>x</p>", names(n).join(" "))
}

/// Every one of `n` pairs of attributes has a name made of quotes alone, right after a value.
fn quote_names(n: usize) -> String {
    let mut tag = String::from("<p");
    for i in 0..n {
        let name: String = (0..14)
            .map(|bit| if i >> bit & 1 == 0 { '"' } else { '\'' })
            .collect();
        tag.push_str(&format!(" a{i}=\"\"{name}=\"\""));
    }
    tag.push_str(">x</p>");
    tag
}

/// Unclosed `b` elements, each with the same `attributes` and one of its own.
fn nested_formatting(depth: usize, attributes: usize) -> String {
    let attributes = names(attributes).join(" ");
    (0..depth)
        .map(|i| format!("<b {attributes} data-{i}>"))
        .collect()
}

/// Unclosed `b` elements that differ in one value, which the sanitiser keeps, after an address,
/// so that every stage parses.
fn differing_formatting(depth: usize) -> String {
    let open = (0..depth).map(|i| format!("<b title={i}>"));
    format!("http://x.test {}", open.collect::<String>())
}

/// Table cells that each leave the formatting elements `open` in the parser's list for good, then
/// end tags that make it look through the list.
fn left_behind(cells: usize, open: &str) -> String {
    let cells = format!("<td>{open}<object></td>").repeat(cells);
    fill(&format!("<table><tr>{cells}"), "</b>", "")
}

/// Every formatting element without attributes, as often as the parser keeps it.
fn every_formatting_element() -> String {
    [
        "b", "big", "code", "em", "font", "i", "s", "small", "strike", "strong", "tt", "u",
    ]
    .map(|name| format!("<{name}>").repeat(3))
    .concat()
}

/// Elements nested thousands deep, which the parser's estimate of the depth does not see: ending
/// the `b` moves the nine `div` about.
fn deeper_than_estimated(times: usize) -> String {
    format!("<b>{}</b>", "<div>".repeat(9)).repeat(times)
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
        // An address in front, so that every stage of `rich` and `basic` parses.
        (
            "different attributes in a few tags",
            fill("http://x.test ", &tag_of(16_000), ""),
        ),
        (
            "different attributes in many tags",
            fill("http://x.test ", &tag_of(1_000), ""),
        ),
        (
            "attributes just within the limit",
            format!("http://x.test {}", tag_of(5_700)),
        ),
        ("attribute names made of quotes", quote_names(16_000)),
        (
            "formatting elements compared with many attributes",
            fill(&nested_formatting(45, 100), "<b></b>", ""),
        ),
        (
            "end tags out of scope of many attributes",
            fill(
                &format!("http://x.test <b {}><table>", names(4_000).join(" ")),
                "</b>",
                "",
            ),
        ),
        (
            "empty attributes copied into paragraphs",
            fill(&format!("<p><b {}>", names(5_000).join(" ")), "<p>x", ""),
        ),
        ("formatting left behind in cells", left_behind(6_600, "<b>")),
        (
            "much formatting left behind in cells",
            left_behind(480, &every_formatting_element()),
        ),
        (
            "markers left behind",
            fill(
                &format!("<table>{}", "<object><tbody>".repeat(5_000)),
                "<b></b>",
                "",
            ),
        ),
        (
            "end tags in a very deep stack",
            fill(&deeper_than_estimated(1_900), "</x>", ""),
        ),
        (
            "line breaks before a table",
            fill("http://x.test <table>", "\n", "x"),
        ),
        ("empty comments", fill("http://x.test ", "<!>", "")),
        ("texts between comments", fill("", "x<!>", "")),
        (
            "headings in headings",
            fill(&"<h2><div>".repeat(23), "- ", &"</div></h2>".repeat(23)),
        ),
        (
            "line breaks in a plaintext",
            fill(&format!("<b>{}<plaintext>", "<div>".repeat(40)), "\n", ""),
        ),
        (
            "NUL in a plaintext",
            fill(&format!("<b>{}<plaintext>", "<div>".repeat(40)), "\0", ""),
        ),
        (
            "formatting elements compared with differing ones",
            fill(&differing_formatting(45), "<b title=z>x</b>", ""),
        ),
        ("words of a value", fill("<img alt=\"", "word ", "\">")),
        ("words of a comment", fill("<!--", "word ", "-->")),
        ("ends within a comment", fill("<!--", ">", "-->")),
        ("tags in a style", fill("<style>", "</b", "")),
        ("CDATA", fill("<svg><![CDATA[", "a > ", "]]></svg>")),
        (
            "long attribute",
            fill("<a href=\"https://x.test/", "a", "\">x</a>"),
        ),
        ("long text", fill("", "abc ", "")),
        ("entities", fill("", "&amp;&#106;&lt;", "")),
        (
            "ampersands in an attribute",
            fill("<a href=\"https://x.test/?", "&", "\">x</a>"),
        ),
        (
            "entities in the text of a pre",
            fill("<pre>", "&amp;", "</pre>"),
        ),
        ("bare mail schemes", fill("", "mailto:", "")),
        ("web schemes without a host", fill("", "http://-", "")),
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
    let (inputs, formats) = (hostile(), built_in());
    // One thread for each format: the four together take minutes in an unoptimised build.
    std::thread::scope(|scope| {
        for format in &formats {
            let inputs = &inputs;
            scope.spawn(move || ends_quickly(format, inputs));
        }
    });
}

fn ends_quickly(format: &CompiledFormat, inputs: &[(&str, String)]) {
    for (name, input) in inputs {
        assert!(input.len() <= Limits::DEFAULT.max_input_bytes, "{name}");
        // Only the rendering is timed; the checks of its output run afterwards.
        match render_quickly(format, name, input) {
            Ok(html) => common::assert_safe(html.as_str(), format, name),
            Err(error) => assert!(error.is_input_error(), "{name}: {error}"),
        }
    }
}

/// The formats that parse the markup authors write.
fn markup_formats() -> [CompiledFormat; 2] {
    [TextFormat::basic(), TextFormat::rich()]
        .map(|format| common::compiled(format.expect("built in")))
}

#[test]
fn too_many_attributes_are_refused_in_one_tag_or_in_all() {
    for format in markup_formats() {
        let render = |html: &str| format.render(html).map(|html| html.as_str().to_owned());
        assert_eq!(render(&tag_of(5_000)).as_deref(), Ok("<p>x</p>"));
        assert_eq!(render(&tag_of(6_000)), Err(TextError::TooManyAttributes));
        // Each of these tags alone is accepted.
        let tag = tag_of(1_000);
        assert!(render(&tag.repeat(20)).is_ok());
        assert_eq!(render(&tag.repeat(40)), Err(TextError::TooManyAttributes));
        assert!(TextError::TooManyAttributes.is_input_error());
        // A name made of quotes counts as any other.
        assert!(render(&quote_names(2_500)).is_ok());
        assert_eq!(
            render(&quote_names(3_000)),
            Err(TextError::TooManyAttributes)
        );
    }
}

#[test]
fn nothing_before_a_tag_hides_its_attributes() {
    let tag = tag_of(6_000);
    for before in [
        "&",
        "<!-- <b \" -->",
        "<!-- > <b ' --!>",
        "<![CDATA[ <b \">",
        "<svg><![CDATA[\0> <b \" ]]></svg>",
        "<i title='<b \"'>",
        "<style> a <b \" </style>",
        "<style></b</style \">\">",
        "<textarea></b '</textarea>",
        "<script> if (a<b && c<\"d) </script>",
        "<script><!-- <script> </script <b \" --></script>",
    ] {
        for format in markup_formats() {
            assert_eq!(
                format.render(&format!("{before}{tag}")).err(),
                Some(TextError::TooManyAttributes),
                "{before:?}"
            );
        }
    }
}

#[test]
fn long_values_and_comments_are_no_attributes() {
    let words = "word ".repeat(17_000);
    let numbers = "10.5 -3 ".repeat(9_000);
    let candidates = "/a.png 1x, ".repeat(9_000);
    for format in markup_formats() {
        for html in [
            format!("<p>a</p><img src=\"/a.png\" alt=\"{words}\">"),
            format!("<p title='{words}'>a</p>"),
            format!("<p>a</p><svg><path d=\"{numbers}\"></svg>"),
            format!("<p>a</p><img src=\"/a.png\" srcset=\"{candidates}\">"),
            format!("<p>a</p><!-- {words} -->"),
            format!("<p>a</p><!-- <b {words} -->"),
            format!("<p>a</p><!--[if mso]> {words} <![endif]-->"),
            format!("<p>a</p><svg><![CDATA[ {words} ]]></svg>"),
            format!("<style> a<b {words}</style><p>a</p>"),
            format!("<script> if (a<b && \"{words}</script><p>a</p>"),
            format!("{}<p>a</p>", "<!DOCTYPE html>".repeat(17_000)),
        ] {
            let kept = format.render(&html).expect("accepted");
            assert!(kept.as_str().contains(">a</p>"), "{}", &html[..40]);
        }
        assert!(format.render(&"word ".repeat(100_000)).is_ok());
    }
    let rich = common::compiled(TextFormat::rich().expect("built in"));
    let image = format!("<img src=\"/a.png\" alt=\"{words}\">");
    let kept = rich.render(&image).expect("accepted");
    assert!(kept.as_str().contains(&words), "the whole text is kept");
}

#[test]
fn ordinary_markup_at_the_limits_is_accepted() {
    let most = Limits::DEFAULT.max_elements;
    let rich = common::compiled(TextFormat::rich().expect("built in"));
    for (unit, elements) in [
        ("<img src=\"a\" alt=\"b\">", 1),
        ("<a href=\"/x\" title=\"y\">z</a>\n", 1),
        ("<p title=\"a b c d\">x</p>", 1),
        ("<p><b>x</b> <i>y</i> <a href=\"/x\">z</a></p>", 4),
        // Misnested, as old editors wrote it.
        ("<p><a href=\"/x\"><b title=\"y\">z</a></b></p>", 4),
        ("<p><b>a<i>b</b>c</i></p>", 4),
        ("<p><a href=\"/x\">never closed</p>", 3),
        ("<ul><li>x<ul><li>y</li></ul></li></ul>", 4),
        ("<!-- block --><p>x</p><!-- /block -->\n", 1),
    ] {
        // The parser makes two elements of its own.
        let count = ((most - 2) / elements).min(Limits::DEFAULT.max_input_bytes / unit.len());
        let html = unit.repeat(count);
        assert!(html.len() <= Limits::DEFAULT.max_input_bytes, "{unit}");
        if let Err(error) = rich.render(&html) {
            panic!("{unit}: {error}");
        }
    }
}

/// `n` attributes as an editor writes them.
fn attributes(n: usize) -> String {
    [
        "style", "class", "width", "height", "align", "valign", "bgcolor", "lang", "id", "dir",
    ][..n]
        .iter()
        .map(|name| format!(" {name}=\"v {name}\""))
        .collect()
}

#[test]
fn legacy_and_pasted_markup_is_accepted() {
    // Fifty-first review, AR3: each of these is found in real documents.
    let font = "<p><font face=\"Arial\" size=\"2\" color=\"red\" style=\"x\">text";
    let row = |attributes: &str| {
        let cells = format!("<td{attributes}>x</td>").repeat(9);
        format!("<tr>{cells}</tr>")
    };
    let conditional = format!(
        "<!--[if gte mso 9]><xml>{}</xml><![endif]-->",
        "<w:LsdException Locked=\"false\" Name=\"heading 1\"/>".repeat(400)
    );
    let documents = [
        ("an open font in each paragraph", font.repeat(2_336)),
        (
            "two open fonts in each paragraph",
            "<p><font face=\"Arial\" size=\"2\"><font color=\"red\">text".repeat(2_000),
        ),
        (
            "a word processor's paste",
            format!(
                "{conditional}{}",
                "<p class=\"MsoNormal\" style=\"margin:0\"><b><span lang=\"EN\">x<o:p></o:p></span></b></p>"
                    .repeat(4_800)
            ),
        ),
        (
            "an office export",
            "<p class=\"n\"><font face=\"A\"><font size=\"2\"><font color=\"#000\">x</font></font></font></p>"
                .repeat(4_900),
        ),
        (
            "fonts within three open ones",
            format!(
                "<font face=a size=1><font color=b size=2><font face=c lang=en>{}",
                "<p><font size=\"3\" color=\"red\">x</font></p>".repeat(5_700)
            ),
        ),
        (
            "a spreadsheet",
            format!("<table><tbody>{}</table>", row(&attributes(7)).repeat(380)),
        ),
        (
            "a table with eight attributes in each cell",
            format!("<table><tbody>{}</table>", row(&attributes(8)).repeat(350)),
        ),
        (
            "open fonts in cells",
            format!(
                "<table><tbody>{}</table>",
                "<tr><td><font size=\"1\"><b>x</td><td><font size=\"1\">y</td></tr>".repeat(3_000)
            ),
        ),
        (
            "a drawing",
            format!("<p>x</p><svg>{}</svg>", format!("<path{}/>", attributes(10)).repeat(2_600)),
        ),
        (
            "paragraphs in many wrappers",
            format!(
                "{}{}{}",
                "<div>".repeat(40),
                "<p>x <b>y</b> <i>z</i></p>".repeat(6_000),
                "</div>".repeat(40)
            ),
        ),
    ];
    for (name, html) in documents {
        assert!(html.len() <= Limits::DEFAULT.max_input_bytes, "{name}");
        for format in markup_formats() {
            match format.render(&html) {
                Ok(_) => {}
                // `basic` adds paragraphs, and the parser opens the fonts again in each.
                Err(TextError::TooManyElements { .. })
                    if name == "fonts within three open ones"
                        && format.format().name.as_str() == "basic" => {}
                Err(error) => panic!("{name} with {}: {error}", format.format().name),
            }
        }
    }
}

#[test]
fn formatting_left_behind_is_refused_early() {
    // Fifty-first review, AR1: each end tag looked through all of it, 5.6 s in an optimised
    // parse. The cost is bounded by the bytes, so the ceiling refuses it, too.
    let mut ceiling = TextFormat::rich().expect("built in");
    ceiling.limits = Limits::CEILING;
    let ceiling = common::compiled(ceiling);
    for html in [
        left_behind(6_600, "<b>"),
        left_behind(480, &every_formatting_element()),
        fill(
            &format!("<table>{}", "<object><tbody>".repeat(5_000)),
            "<b></b>",
            "",
        ),
        fill(&deeper_than_estimated(1_900), "</x>", ""),
    ] {
        assert_eq!(corlith_text::urls_in(&html), Err(TextError::TooComplex));
        for format in markup_formats().iter().chain([&ceiling]) {
            assert_eq!(format.render(&html).err(), Some(TextError::TooComplex));
        }
    }
    // Some of it does no harm.
    for format in markup_formats() {
        let html = format!(
            "<table><tr>{}</table><p>{}</p>",
            "<td><b>x<object></td>".repeat(100),
            "<b>y</b> ".repeat(1_000)
        );
        assert!(format.render(&html).is_ok());
    }
}

#[test]
fn a_short_text_cannot_make_a_large_tree_at_any_limits() {
    // Fifty-third review, AT1: each paragraph opens the 250 elements again, so that 10 KB held
    // 100 MB. The parse that reads stored text for the files it names has the highest limits.
    let mut ceiling = TextFormat::rich().expect("built in");
    ceiling.limits = Limits::CEILING;
    let ceiling = common::compiled(ceiling);
    let open: String = (0..250).map(|i| format!("<b c{i}>")).collect();
    for paragraphs in [1_990, 199] {
        let html = format!("<p>{open}{}", "<p>x".repeat(paragraphs));
        let refused = TextError::TooManyElements {
            limit: Limits::DEFAULT.max_elements + html.len() / 4,
        };
        assert_eq!(corlith_text::urls_in(&html), Err(refused.clone()));
        assert_eq!(ceiling.render(&html), Err(refused));
    }
    // An ordinary text of any length is read.
    for paragraphs in [1, 100, 10_000] {
        let html = "<p>See <a href=\"/x\"><b>this</b></a>.</p>".repeat(paragraphs);
        assert_eq!(corlith_text::urls_in(&html).expect("read"), ["/x"]);
        assert_eq!(
            ceiling.render(&html).expect("ok").urls().expect("read"),
            ["/x"]
        );
    }
}

#[test]
fn comments_and_texts_count_as_nodes() {
    let limit = 4 * Limits::DEFAULT.max_elements;
    for format in markup_formats() {
        assert_eq!(
            format.render(&"<!>".repeat(limit)).err(),
            Some(TextError::TooManyNodes { limit })
        );
        assert!(format.render(&"<!>".repeat(limit / 2)).is_ok());
        // One text, however many pieces it comes in.
        assert!(format.render(&fill("<table>", "\n", "x")).is_ok());
    }
}

#[test]
fn titles_of_headings_within_headings_are_limited() {
    let rich = common::compiled(TextFormat::rich().expect("built in"));
    let nested = |depth: usize, words: usize| {
        format!(
            "{}{}{}",
            "<h2><div>".repeat(depth),
            "word ".repeat(words),
            "</div></h2>".repeat(depth)
        )
    };
    let html = rich.render(&nested(3, 90_000)).expect("rendered");
    assert_eq!(html.toc().expect("three titles").len(), 3);
    // Each title would hold the whole text.
    let html = rich.render(&nested(23, 90_000)).expect("rendered");
    assert_eq!(html.toc().err(), Some(TextError::TooComplex));
    let html = rich.render(&nested(23, 1_000)).expect("rendered");
    assert_eq!(html.toc().expect("titles").len(), 23);
}

#[test]
fn reading_headings_within_headings_for_their_ids_is_limited() {
    // Nothing here ends a heading's id, so each heading reads on to the end.
    let nested = |depth: usize, units: usize| {
        format!(
            "{}{}{}",
            "<h2><div>".repeat(depth),
            "-<!>".repeat(units),
            "</div></h2>".repeat(depth)
        )
    };
    let mut format = TextFormat::rich().expect("built in");
    format.limits = Limits::CEILING;
    let format = common::compiled(format);
    assert_eq!(
        format.render(&nested(120, 100_000)).err(),
        Some(TextError::TooComplex)
    );
    assert!(format.render(&nested(120, 1_000)).is_ok());
}

#[test]
fn formatting_elements_with_many_attributes_are_refused() {
    let compared = format!("{}{}", nested_formatting(40, 100), "<b></b>".repeat(5_000));
    let out_of_scope = format!(
        "http://x.test <b {}><table>{}",
        names(4_000).join(" "),
        "</b>".repeat(5_000)
    );
    for format in markup_formats() {
        assert_eq!(format.render(&compared).err(), Some(TextError::TooComplex));
    }
    // `basic` ends the paragraph before the table, and with it the `b`.
    let rich = common::compiled(TextFormat::rich().expect("built in"));
    assert_eq!(
        rich.render(&out_of_scope).err(),
        Some(TextError::TooComplex)
    );
}

#[test]
fn empty_attributes_copied_into_later_paragraphs_are_refused() {
    // Hardly a byte each, but forty of memory.
    let input = |paragraphs: usize| {
        format!(
            "<p><b {}>x{}",
            names(100).join(" "),
            "<p>x".repeat(paragraphs)
        )
    };
    for format in markup_formats() {
        assert!(format.render(&input(800)).is_ok());
        assert_eq!(
            format.render(&input(1_400)).err(),
            Some(TextError::TooManyAttributes)
        );
    }
}

#[test]
fn attributes_copied_into_later_paragraphs_count_toward_the_output() {
    // The parser reopens the unclosed `<b>` in every paragraph, attributes included: 64 KB in
    // 8,000 paragraphs would be half a gigabyte. Every format that reads markup refuses it.
    let input = format!(
        "<p><b title=\"{}\">x</p>{}",
        "a".repeat(64_000),
        "<p>x</p>".repeat(8_000)
    );
    for format in markup_formats() {
        assert_eq!(
            format.render(&input).err(),
            Some(TextError::OutputTooLarge {
                limit: Limits::DEFAULT.max_output_bytes
            })
        );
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
    // The formatting elements nest, so the depth budget is what stops it here; with a
    // larger depth budget the element budget does.
    assert_eq!(
        render_quickly(&rich, "5,000 formatting elements", &input).err(),
        Some(TextError::TooDeep {
            limit: Limits::DEFAULT.max_depth
        })
    );
    let mut deep = TextFormat::rich().expect("built in");
    deep.limits.max_depth = Limits::CEILING.max_depth;
    let deep = deep.compile(&FilterRegistry::new()).expect("ok");
    let mut input = String::from("<p>");
    for i in 0..200 {
        input.push_str(&format!("<b data-i={i}>"));
    }
    input.push_str("</p>");
    input.push_str(&"<p>x</p>".repeat(5_000));
    assert_eq!(
        render_quickly(&deep, "200 formatting elements", &input).err(),
        Some(TextError::TooManyElements {
            limit: Limits::DEFAULT.max_elements
        })
    );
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
