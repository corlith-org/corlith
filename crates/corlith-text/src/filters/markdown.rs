//! CommonMark input.

use pulldown_cmark::{Event, Options, Parser, html};
use serde::{Deserialize, Serialize};

use super::{Filter, FilterContext};
use crate::error::TextError;

/// What happens to HTML written inside Markdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawHtml {
    /// Shown as text (the default).
    #[default]
    Escape,
    /// Passed on as markup, which the sanitiser then filters like any other.
    Sanitise,
}

/// Renders CommonMark to HTML with `pulldown-cmark`. Its output is untrusted like any
/// filter's: link and image URLs (including link reference definitions and autolinks) are
/// checked by the sanitiser, and raw HTML is escaped or sanitised, never trusted.
///
/// Only the extensions named here are enabled; in particular wiki links (whose parsing has
/// had denial-of-service advisories) never are.
#[derive(Debug, Clone, Copy, Default)]
pub struct Markdown {
    pub raw_html: RawHtml,
    pub tables: bool,
    pub strikethrough: bool,
}

impl Filter for Markdown {
    fn revision(&self) -> &str {
        "markdown/pulldown-cmark-0.13/1"
    }

    fn apply(&self, input: &str, context: &FilterContext<'_>) -> Result<String, TextError> {
        let mut options = Options::empty();
        if self.tables {
            options.insert(Options::ENABLE_TABLES);
        }
        if self.strikethrough {
            options.insert(Options::ENABLE_STRIKETHROUGH);
        }
        let escape = self.raw_html == RawHtml::Escape;
        let limit = context.limits.max_output_bytes;
        let events = Parser::new_ext(input, options).map(|event| match event {
            Event::Html(text) | Event::InlineHtml(text) if escape => Event::Text(text),
            other => other,
        });
        let mut out = String::with_capacity(input.len() + input.len() / 2);
        html::push_html(&mut out, events);
        if out.len() > limit {
            return Err(TextError::OutputTooLarge { limit });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::Limits;

    fn render(markdown: Markdown, input: &str) -> String {
        markdown
            .apply(
                input,
                &FilterContext {
                    limits: &Limits::DEFAULT,
                    id_prefix: "text-",
                },
            )
            .expect("ok")
    }

    #[test]
    fn renders_commonmark() {
        assert_eq!(
            render(Markdown::default(), "# T\n\n*a* [l](https://x.test)"),
            "<h1>T</h1>\n<p><em>a</em> <a href=\"https://x.test\">l</a></p>\n"
        );
    }

    #[test]
    fn escapes_or_passes_raw_html() {
        assert_eq!(
            render(Markdown::default(), "<script>x</script>"),
            "&lt;script&gt;x&lt;/script&gt;"
        );
        assert_eq!(
            render(Markdown::default(), "a <b>c</b>"),
            "<p>a &lt;b&gt;c&lt;/b&gt;</p>\n"
        );
        let raw = Markdown {
            raw_html: RawHtml::Sanitise,
            ..Markdown::default()
        };
        assert_eq!(render(raw, "a <b>c</b>"), "<p>a <b>c</b></p>\n");
    }

    #[test]
    fn extensions_only_when_enabled() {
        let input = "|a|\n|-|\n|b|\n\n~~x~~";
        let plain = render(Markdown::default(), input);
        assert!(!plain.contains("<table>") && !plain.contains("<del>"));
        let extended = render(
            Markdown {
                tables: true,
                strikethrough: true,
                ..Markdown::default()
            },
            input,
        );
        assert!(extended.contains("<table>") && extended.contains("<del>x</del>"));
    }

    #[test]
    fn output_budget() {
        let limits = Limits {
            max_input_bytes: 4,
            max_output_bytes: 8,
            ..Limits::DEFAULT
        };
        assert_eq!(
            Markdown::default()
                .apply(
                    "# abcdef",
                    &FilterContext {
                        limits: &limits,
                        id_prefix: "text-",
                    },
                )
                .err(),
            Some(TextError::OutputTooLarge { limit: 8 })
        );
    }
}
