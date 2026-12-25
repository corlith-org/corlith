//! Cross-site-scripting vectors, by family, through every built-in format and the bare
//! sanitiser of every built-in policy. Each output is checked on the tree a browser would
//! parse from it (see `common::problems`), not by matching strings.

mod common;

use common::{assert_safe, built_in, render_checked};
use corlith_text::{Limits, Policy, Sanitiser, TextFormat};

const SCRIPT_TAGS: &[&str] = &[
    "<script>alert(1)</script>",
    "<SCRIPT SRC=//x.test/x.js></SCRIPT>",
    "<ScRiPt>alert(1)</sCrIpT>",
    "<scr<script>ipt>alert(1)</script>",
    "<script/xss src=//x.test/x.js></script>",
    "<<script>alert(1);//<</script>",
    "<script\n>alert(1)</script\n>",
    "\"><script>alert(1)</script>",
    "<script>alert(1)",
    "</script><script>alert(1)</script>",
];

const EVENT_HANDLERS: &[&str] = &[
    "<img src=x onerror=alert(1)>",
    "<img src=x ONERROR=alert(1)>",
    "<img src=x onerror\u{c}=alert(1)>",
    "<img/src=x/onerror=alert(1)>",
    "<body onload=alert(1)>",
    "<div onmouseover=\"alert(1)\">x</div>",
    "<details open ontoggle=alert(1)>x</details>",
    "<a href=\"https://x.test\" onclick=\"alert(1)\">x</a>",
    "<marquee onstart=alert(1)>x</marquee>",
    "<video><source onerror=alert(1)></video>",
    "<p title=\"x\" onfocus=alert(1) autofocus tabindex=1>x</p>",
    "<img src=x:alert(1) onerror=eval(src)>",
    "<frameset onload=alert(1)>",
];

const SCRIPT_URLS: &[&str] = &[
    "<a href=\"javascript:alert(1)\">x</a>",
    "<a href=\"JaVaScRiPt:alert(1)\">x</a>",
    "<a href=\"  javascript:alert(1)\">x</a>",
    "<a href=\"jav&#x09;ascript:alert(1)\">x</a>",
    "<a href=\"jav&#x0A;ascript:alert(1)\">x</a>",
    "<a href=\"jav&#x0D;ascript:alert(1)\">x</a>",
    "<a href=\"java&Tab;script:alert(1)\">x</a>",
    "<a href=\"java&NewLine;script:alert(1)\">x</a>",
    "<a href=\" &#14;  javascript:alert(1)\">x</a>",
    "<a href=\"\u{1}javascript:alert(1)\">x</a>",
    "<a href=\"java\u{0}script:alert(1)\">x</a>",
    "<a href=\"javascript&colon;alert(1)\">x</a>",
    "<a href=javascript&#58;alert(1)>x</a>",
    "<a href=\"&#106;&#97;&#118;&#97;&#115;&#99;&#114;&#105;&#112;&#116;&#58;alert(1)\">x</a>",
    "<a href=\"&#0000106&#0000097&#0000118&#0000097&#0000115&#0000099&#0000114&#0000105&#0000112&#0000116&#0000058alert(1)\">x</a>",
    "<a href=\"&#x6A&#x61&#x76&#x61&#x73&#x63&#x72&#x69&#x70&#x74&#x3A;alert(1)\">x</a>",
    "<a href=\"&#106avascript:alert(1)\">x</a>",
    "<a href=\"vbscript:msgbox(1)\">x</a>",
    "<a href=\"VBSCRIPT:msgbox(1)\">x</a>",
    "<a href=\"livescript:alert(1)\">x</a>",
    "<a href=\"data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==\">x</a>",
    "<a href=\"DaTa:text/html,<script>alert(1)</script>\">x</a>",
    "<img src=\"javascript:alert(1)\">",
    "<IMG SRC=JaVaScRiPt:alert(1)>",
    "<img src=\"&#x6A;avascript:alert(1)\">",
    "<img src=\"data:image/svg+xml;base64,PHN2ZyBvbmxvYWQ9YWxlcnQoMSk+\">",
    "<blockquote cite=\"javascript:alert(1)\">x</blockquote>",
    "<q cite=\"vbscript:x\">x</q>",
    "<a href=\"%6Aavascript:alert(1)\">x</a>",
    "<a href=\"\u{ff4a}avascript:alert(1)\">x</a>",
    "<a href=\"https://x.test/&quot;onmouseover=&quot;alert(1)\">x</a>",
    "<a href=\"x\" title=\"&quot;onmouseover=alert(1)\">x</a>",
];

const SRCSET: &[&str] = &[
    "<img srcset=\"x.png 1x, javascript:alert(1) 2x\">",
    "<img srcset=\"javascript:alert(1)\">",
    "<img srcset=\" JAVASCRIPT:alert(1) 1x\">",
    "<img src=\"x.png\" srcset=\"data:image/svg+xml,<svg onload=alert(1)> 1x\">",
    "<img srcset=\"x.png 1x,javascript:alert(1) 2x\">",
    "<img srcset=\"x.png (javascript:alert(1)), y.png 2x\">",
    "<img srcset=\"https://x.test/a.png 1x, &#106;avascript:alert(1) 2x\">",
];

const FOREIGN_CONTENT: &[&str] = &[
    "<svg onload=alert(1)>",
    "<svg><script>alert(1)</script></svg>",
    "<svg><a xlink:href=\"javascript:alert(1)\"><text>x</text></a></svg>",
    "<svg><animate attributeName=href to=javascript:alert(1) /><a><text>x</text></a></svg>",
    "<svg><set attributeName=\"href\" to=\"javascript:alert(1)\"/><a><text>x</text></a></svg>",
    "<svg><foreignObject><img src=x onerror=alert(1)></foreignObject></svg>",
    "<svg></p><style><a id=\"</style><img src=1 onerror=alert(1)>\">",
    "<svg><style><img src=x onerror=alert(1)></style></svg>",
    "<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>",
    "<math><mi><svg><gadget></svg></mi></math>",
    "<math href=\"javascript:alert(1)\">x</math>",
    "<math><annotation-xml encoding=\"text/html\"><style><img src=x onerror=alert(1)></style></annotation-xml></math>",
    "<math><mtext><h1><a><h6></a></h6><mglyph><svg><mtext><style><a title=\"</style><img src onerror=alert(1)>\"></style></h1>",
    "<form><math><mtext></form><form><mglyph><style></math><img src onerror=alert(1)>",
];

const PARSING_CONTEXTS: &[&str] = &[
    "<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\"></noscript>",
    "<template><script>alert(1)</script></template>",
    "<template><img src=x onerror=alert(1)></template>",
    "<textarea><script>alert(1)</script></textarea>",
    "<textarea></textarea><img src=x onerror=alert(1)>",
    "<title><img src=x onerror=alert(1)></title>",
    "<xmp><img src=x onerror=alert(1)></xmp>",
    "<noembed><img src=x onerror=alert(1)></noembed>",
    "<noframes><img src=x onerror=alert(1)></noframes>",
    "<plaintext><script>alert(1)",
    "<style><img src=x onerror=alert(1)></style>",
    "<div><style><img src=x onerror=alert(1)></style></div>",
    "<select><template><style><img src=x onerror=alert(1)></style></template></select>",
    "<iframe><img src=x onerror=alert(1)></iframe>",
    "<!--<img src=x onerror=alert(1)>-->",
    "<!--><img src=x onerror=alert(1)>-->",
    "<![CDATA[<script>alert(1)</script>]]>",
    "<?xml-stylesheet href=\"javascript:alert(1)\"?>",
    "<!DOCTYPE html><script>alert(1)</script>",
    "<p title=\"</p><script>alert(1)</script>\">x</p>",
    "<p title=\"<img src=x onerror=alert(1)>\">x</p>",
];

const MUTATION: &[&str] = &[
    "<b><p></b><img src=x onerror=alert(1)>",
    "<table><td><a href=javascript:alert(1)>x</a></td></table>",
    "<table><a href=\"javascript:alert(1)\">x</a><tr><td>y</td></tr></table>",
    "<table><style><img src=x onerror=alert(1)></style></table>",
    "<a href=x><table><a href=javascript:alert(1)>y</a></table></a>",
    "<p><table><tr><td>x</p></td></tr></table>",
    "<ul><li><p>a<li>b</ul>",
    "<pre>\n\n<script>x</script></pre>",
    "<listing>&lt;img src=x onerror=alert(1)&gt;</listing>",
    "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>",
    "<a title=\"&lt;/a&gt;&lt;img src=x onerror=alert(1)&gt;\">x</a>",
    "<h2>a<h3>b</h2>c</h3>",
    "<div><div><table><caption><p>x</caption></table></div></div>",
    "<col><colgroup><col span=2></colgroup>",
];

const EMBEDS_AND_FORMS: &[&str] = &[
    "<iframe src=\"javascript:alert(1)\"></iframe>",
    "<iframe srcdoc=\"<script>alert(1)</script>\"></iframe>",
    "<object data=\"javascript:alert(1)\"></object>",
    "<embed src=\"javascript:alert(1)\">",
    "<applet code=\"x\"></applet>",
    "<form action=\"javascript:alert(1)\"><button>x</button></form>",
    "<form><button formaction=\"javascript:alert(1)\">x</button></form>",
    "<input type=\"image\" formaction=javascript:alert(1)>",
    "<form id=\"t\"></form><button form=\"t\" formaction=\"javascript:alert(1)\">X</button>",
    "<isindex action=javascript:alert(1) type=image>",
    "<base href=\"javascript:alert(1)//\">",
    "<base href=\"https://evil.test/\">",
    "<meta http-equiv=\"refresh\" content=\"0;url=javascript:alert(1)\">",
    "<link rel=stylesheet href=\"javascript:alert(1)\">",
    "<link rel=import href=\"https://evil.test/x.html\">",
];

const CSS: &[&str] = &[
    "<p style=\"background:url(javascript:alert(1))\">x</p>",
    "<div style=\"width: expression(alert(1));\">x</div>",
    "<div style=\"behavior: url(x.htc)\">x</div>",
    "<style>@import 'javascript:alert(1)';</style>",
    "<style>body{-moz-binding:url(x.xml#xss)}</style>",
    "<span style=\"color:red\" class=\"x\">x</span>",
];

const CLOBBERING: &[&str] = &[
    "<a href=\"#\" id=\"location\">x</a>",
    "<img name=\"cookie\" src=\"x.png\">",
    "<form name=\"x\"><input name=\"attributes\"></form>",
    "<h2 id=\"__proto__\">x</h2>",
    "<h2 id=\"defaultView\">x</h2>",
    "<h2 name=\"body\">x</h2>",
    "<p id=\"x\" name=\"y\" class=\"z\">x</p>",
    "<a id=\"CONFIG\"></a><a id=\"CONFIG\" name=\"url\" href=\"javascript:alert(1)\">x</a>",
    "<h3 id=\"text-\">x</h3>",
    "<h3 id=\"text-&quot;onmouseover=alert(1)\">x</h3>",
];

const LINKS: &[&str] = &[
    "<a href=\"https://x.test\" target=\"_top\" rel=\"opener\">x</a>",
    "<a href=\"https://x.test\" target=\"_blank\">x</a>",
    "<a href=\"https://x.test\" target=\" _BLANK \">x</a>",
    "<a href=\"https://x.test\" rel=\"noopener\" rel=\"opener\">x</a>",
    "<a href=\"tel:+15550100\">x</a>",
    "<a href=\"mailto:a@x.test?body=<script>\">x</a>",
    "<a href=\"//evil.test/x\">x</a>",
    "<a href=\"\\\\evil.test\\x\">x</a>",
];

const ALL: &[&[&str]] = &[
    SCRIPT_TAGS,
    EVENT_HANDLERS,
    SCRIPT_URLS,
    SRCSET,
    FOREIGN_CONTENT,
    PARSING_CONTEXTS,
    MUTATION,
    EMBEDS_AND_FORMS,
    CSS,
    CLOBBERING,
    LINKS,
];

fn vectors() -> impl Iterator<Item = &'static str> {
    ALL.iter().flat_map(|family| family.iter().copied())
}

#[test]
fn every_vector_through_every_format_is_safe() {
    let formats = built_in();
    let mut checked = 0;
    for vector in vectors() {
        for format in &formats {
            if render_checked(format, vector).is_some() {
                checked += 1;
            }
        }
    }
    assert!(
        checked >= vectors().count() * formats.len(),
        "every vector renders"
    );
}

#[test]
fn every_vector_through_every_policy_sanitiser_is_safe() {
    for policy in [Policy::plain(), Policy::basic(), Policy::rich()] {
        let sanitiser = Sanitiser::new(policy.clone(), Limits::default()).expect("valid");
        let mut format = TextFormat::rich().expect("built in");
        format.filters.clear();
        format.policy = policy;
        let format = common::compiled(format);
        for vector in vectors() {
            let html = sanitiser.sanitise(vector).expect("sanitised");
            assert_safe(html.as_str(), &format, vector);
            // Wrapping a vector in allowed markup changes nothing.
            let wrapped = sanitiser
                .sanitise(&format!("<p>{vector}</p><ul><li>{vector}</li></ul>"))
                .expect("sanitised");
            assert_safe(wrapped.as_str(), &format, vector);
        }
    }
}

/// Exact results for representative vectors, so the tests show what survives.
#[test]
fn representative_results() {
    let rich = common::compiled(TextFormat::rich().expect("built in"));
    let basic = common::compiled(TextFormat::basic().expect("built in"));
    let render = |format: &corlith_text::CompiledFormat, input: &str| {
        format.render(input).expect("rendered").into_string()
    };
    // Without an address it leads nowhere.
    let none = "rel=\"noopener noreferrer\"";
    let rel = "rel=\"noopener noreferrer nofollow\"";
    // Every image is lazy and sends no referrer (eighth review Y13).
    let img = "loading=\"lazy\" referrerpolicy=\"no-referrer\"";
    let mut hosted = TextFormat::rich().expect("built in");
    hosted.policy.images.hosts.insert("a.test".into());
    let hosted = common::compiled(hosted);
    assert_eq!(
        render(&rich, "<a href=\"jav&#x09;ascript:alert(1)\">x</a>"),
        format!("<a {none}>x</a>")
    );
    assert_eq!(
        render(&rich, "<img src=x onerror=alert(1)>"),
        format!("<img src=\"x\" {img}>")
    );
    assert_eq!(
        render(
            &rich,
            "<img srcset=\"x.png 1x, javascript:alert(1) 2x\" alt=a>"
        ),
        format!("<img alt=\"a\" {img}>")
    );
    assert_eq!(
        render(
            &hosted,
            "<img srcset=\" X.png  1x ,HTTPS://a.test/y.png 480w\">"
        ),
        format!("<img srcset=\"X.png 1x, https://a.test/y.png 480w\" {img}>")
    );
    // A host the format does not list: the whole `srcset` goes.
    assert_eq!(
        render(
            &rich,
            "<img srcset=\" X.png  1x ,HTTPS://a.test/y.png 480w\">"
        ),
        format!("<img {img}>")
    );
    assert_eq!(
        render(
            &rich,
            "<a href=\"https://x.test\" target=\" _BLANK \" rel=opener>x</a>"
        ),
        format!("<a href=\"https://x.test\" target=\"_blank\" {rel}>x</a>")
    );
    assert_eq!(
        render(&basic, "<a href=\"https://x.test\" target=\"_blank\">x</a>"),
        format!("<p><a href=\"https://x.test\" {rel}>x</a></p>")
    );
    assert_eq!(
        render(&rich, "<h2 id=\"location\">x</h2>"),
        "<h2 id=\"text-x\">x</h2>"
    );
    assert_eq!(render(&basic, "<h2 id=\"location\">x</h2>"), "<h2>x</h2>");
    assert_eq!(
        render(
            &rich,
            "<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\"></noscript>"
        ),
        // Parsed as a browser with scripting does: the `noscript` ends early and its rest
        // is an image, which loses its handler.
        format!("<img src=\"x\" {img}>\"&gt;")
    );
    assert_eq!(
        render(&rich, "<math><mi><svg><gadget></svg></mi></math>"),
        ""
    );
    assert_eq!(
        render(&rich, "<p title=\"</p><script>alert(1)</script>\">x</p>"),
        "<p title=\"&lt;/p&gt;&lt;script&gt;alert(1)&lt;/script&gt;\">x</p>"
    );
    assert_eq!(
        render(
            &rich,
            "<form><button formaction=\"javascript:alert(1)\">x</button></form>"
        ),
        ""
    );
    assert_eq!(
        render(
            &rich,
            "<p style=\"background:url(javascript:alert(1))\" class=c>x</p>"
        ),
        "<p>x</p>"
    );
    assert_eq!(
        render(&rich, "<a href=\"tel:+1\">x</a>"),
        format!("<a href=\"tel:+1\" {rel}>x</a>")
    );
    assert_eq!(
        render(&basic, "<a href=\"tel:+1\">x</a>"),
        format!("<p><a {none}>x</a></p>")
    );
}

#[test]
fn plain_text_format_never_produces_author_markup() {
    let plain = common::compiled(TextFormat::plain().expect("built in"));
    for vector in vectors() {
        let html = plain.render(vector).expect("rendered");
        let parsed = common::parse(html.as_str());
        let mut stack = parsed.root.children.borrow().clone();
        while let Some(node) = stack.pop() {
            if let markup5ever_rcdom::NodeData::Element { name, .. } = &node.data {
                assert!(
                    matches!(&*name.local, "p" | "br" | "a"),
                    "{vector:?} gave <{}>",
                    &*name.local
                );
            }
            stack.extend(node.children.borrow().iter().cloned());
        }
    }
}
