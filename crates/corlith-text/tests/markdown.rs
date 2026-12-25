//! Markdown cannot carry markup or URLs past the policy: raw HTML, inline and reference
//! links, autolinks, images and their titles all end in the sanitiser.

mod common;

use common::{assert_safe, compiled, render_checked};
use corlith_text::{CompiledFormat, FilterConfig, RawHtml, TextFormat};

fn formats() -> Vec<CompiledFormat> {
    let escape = TextFormat::markdown().expect("built in");
    let mut sanitise = TextFormat::markdown().expect("built in");
    sanitise.filters[0] = FilterConfig::Markdown {
        raw_html: RawHtml::Sanitise,
        tables: true,
        strikethrough: true,
    };
    let mut basic = TextFormat::basic().expect("built in");
    basic.filters = vec![FilterConfig::Markdown {
        raw_html: RawHtml::Sanitise,
        tables: false,
        strikethrough: false,
    }];
    vec![compiled(escape), compiled(sanitise), compiled(basic)]
}

const VECTORS: &[&str] = &[
    "[x](javascript:alert(1))",
    "[x](JaVaScRiPt:alert(1))",
    "[x]( javascript:alert(1) )",
    "[x](<javascript:alert(1)>)",
    "[x](java\tscript:alert(1))",
    "[x](&#106;avascript:alert(1))",
    "[x](javascript&#58;alert(1))",
    "[x](data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==)",
    "[x](vbscript:msgbox(1))",
    "[x][ref]\n\n[ref]: javascript:alert(1)",
    "[ref]\n\n[ref]: <javascript:alert(1)> \"title\"",
    "[x][ref]\n\n[ref]: data:text/html,<script>alert(1)</script>",
    "<javascript:alert(1)>",
    "<JAVASCRIPT:alert(1)>",
    "<vbscript:x>",
    "<data:text/html,x>",
    "![x](javascript:alert(1))",
    "![x](javascript:alert(1) \"t\")",
    "![x](https://x.test/a.png \"\\\" onerror=\\\"alert(1)\")",
    "![x](https://x.test/a.png 'a\" onerror=\"alert(1)')",
    "![x\" onerror=\"alert(1)](https://x.test/a.png)",
    "![x][img]\n\n[img]: javascript:alert(1)",
    "[![x](javascript:alert(1))](javascript:alert(2))",
    "<script>alert(1)</script>",
    "<img src=x onerror=alert(1)>",
    "a <img src=x onerror=alert(1)> b",
    "<div onclick=\"alert(1)\">\n\n*x*\n\n</div>",
    "<a href=\"javascript:alert(1)\">x</a>",
    "<svg><script>alert(1)</script></svg>",
    "<!-- <script>alert(1)</script> -->",
    "<style>*{}</style>",
    "<iframe src=\"https://x.test\"></iframe>",
    "`<script>alert(1)</script>`",
    "```html\n<script>alert(1)</script>\n```",
    "    <script>alert(1)</script>",
    "> <script>alert(1)</script>",
    "| a |\n|---|\n| <img src=x onerror=alert(1)> |",
    "~~<script>alert(1)</script>~~",
    "# <script>alert(1)</script>",
    "[x](https://x.test \"<script>alert(1)</script>\")",
    "<https://x.test/\"onmouseover=\"alert(1)>",
    "[x](https://x.test/\"onmouseover=\"alert(1))",
];

#[test]
fn markdown_vectors_are_safe() {
    for format in formats() {
        for vector in VECTORS {
            render_checked(&format, vector);
        }
    }
}

#[test]
fn script_urls_lose_their_href() {
    // Without an address it leads nowhere.
    let none = "rel=\"noopener noreferrer\"";
    let rel = "rel=\"noopener noreferrer nofollow\"";
    let img = "loading=\"lazy\" referrerpolicy=\"no-referrer\"";
    // Images from x.test are allowed for this test (by default only the site's own are).
    let mut format = TextFormat::markdown().expect("built in");
    format.policy.images.hosts.insert("x.test".into());
    let markdown = compiled(format);
    let render = |input: &str| {
        markdown
            .render(input)
            .expect("rendered")
            .as_str()
            .trim_end()
            .to_owned()
    };
    assert_eq!(
        render("[x](javascript:alert(1))"),
        format!("<p><a {none}>x</a></p>")
    );
    assert_eq!(
        render("[x][r]\n\n[r]: javascript:alert(1)"),
        format!("<p><a {none}>x</a></p>")
    );
    assert_eq!(
        render("[x](&#106;avascript:alert(1))"),
        format!("<p><a {none}>x</a></p>")
    );
    assert_eq!(
        render("<JAVASCRIPT:alert(1)>"),
        format!("<p><a {none}>JAVASCRIPT:alert(1)</a></p>")
    );
    assert_eq!(
        render("![x](javascript:alert(1))"),
        format!("<p><img alt=\"x\" {img}></p>")
    );
    assert_eq!(
        render("![x](https://x.test/a.png \"t\\\" onerror=\\\"x\")"),
        format!(
            "<p><img src=\"https://x.test/a.png\" alt=\"x\" title=\"t&quot; onerror=&quot;x\" {img}></p>"
        )
    );
    assert_eq!(
        render("<https://x.test>"),
        format!("<p><a href=\"https://x.test\" {rel}>https://x.test</a></p>")
    );
}

#[test]
fn raw_html_is_escaped_or_sanitised_never_trusted() {
    let formats = formats();
    let escaped = formats[0]
        .render("a <b onclick=x>b</b> <script>alert(1)</script>")
        .expect("ok");
    assert_eq!(
        escaped.as_str().trim_end(),
        "<p>a &lt;b onclick=x&gt;b&lt;/b&gt; &lt;script&gt;alert(1)&lt;/script&gt;</p>"
    );
    let sanitised = formats[1]
        .render("a <b onclick=x>b</b> <script>alert(1)</script>")
        .expect("ok");
    assert_eq!(sanitised.as_str().trim_end(), "<p>a <b>b</b> </p>");
    assert_safe(sanitised.as_str(), &formats[1], "sanitised");
}

#[test]
fn markdown_structure_survives_the_policy() {
    let markdown = compiled(TextFormat::markdown().expect("built in"));
    let html = markdown
        .render("## Part one\n\n- a\n- *b*\n\n| h |\n|---|\n| c |\n\n~~x~~ `y`\n\n```\nz\n```")
        .expect("ok");
    assert_eq!(
        html.as_str(),
        "<h2 id=\"text-part-one\">Part one</h2>\n<ul>\n<li>a</li>\n<li><em>b</em></li>\n</ul>\n\
         <table><thead><tr><th>h</th></tr></thead><tbody>\n<tr><td>c</td></tr>\n</tbody></table>\n\
         <p><del>x</del> <code>y</code></p>\n<pre><code>z\n</code></pre>\n"
    );
}

/// A link within the site is never `nofollow`; one that may leave it is, however it is written.
#[test]
fn only_links_that_may_leave_the_site_are_nofollow() {
    let markdown = compiled(TextFormat::markdown().expect("built in"));
    let nofollow = |text: &str| {
        let html = markdown.render(text).expect("rendered").into_string();
        assert!(html.contains("href="), "{html}");
        html.contains("nofollow")
    };
    for inside in ["[a](/about)", "[a](about)", "[a](#part)", "[a](?page=2)"] {
        assert!(!nofollow(inside), "{inside}");
    }
    for outside in [
        "[a](https://example.org/)",
        "[a](//example.org/)",
        "[a](mailto:a@example.org)",
    ] {
        assert!(nofollow(outside), "{outside}");
    }
}
