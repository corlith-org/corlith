//! The filters of a text format's pipeline.
//!
//! A filter turns text into text: plain text into markup, Markdown into HTML, HTML into
//! HTML with links or anchors added. Filters are pure (the same input gives the same
//! output) and bounded (linear in their input, and their output is checked against
//! [`Limits::max_output_bytes`] before the next stage runs). A filter returns a `String`,
//! never [`SafeHtml`](crate::SafeHtml): whatever filters a format runs, and in whatever
//! order, the sanitiser runs after the last of them, because only the sanitiser can make
//! a `SafeHtml`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use corlith_core::{MachineName, msg};
use serde::{Deserialize, Serialize};

use crate::error::TextError;
use crate::limits::Limits;

mod auto_link;
mod escape_text;
mod heading_ids;
mod line_breaks;
mod markdown;

pub use auto_link::AutoLink;
pub use escape_text::EscapeText;
pub use heading_ids::HeadingIds;
pub use line_breaks::LineBreaks;
pub use markdown::{Markdown, RawHtml};

/// What a filter may know about the rendering it is part of.
#[derive(Debug, Clone, Copy)]
pub struct FilterContext<'a> {
    /// The format's limits; a filter that builds a tree parses within them.
    pub limits: &'a Limits,
    /// The prefix of every anchor id the format keeps.
    pub id_prefix: &'a str,
}

/// One stage of a format's pipeline, before the sanitiser.
///
/// Implement this for a filter of your own and register it in a [`FilterRegistry`]; a
/// format names it with [`FilterConfig::Custom`]. Its output is untrusted input to the
/// sanitiser, like the author's text.
pub trait Filter: Send + Sync + fmt::Debug {
    /// Identifies this filter's behaviour; change it whenever the output for some input
    /// changes, so that cached renderings are invalidated (it is part of
    /// [`CompiledFormat::cache_key`](crate::CompiledFormat::cache_key)).
    fn revision(&self) -> &str;

    /// Transforms `input`. Must be deterministic, must not block, and must take time
    /// roughly proportional to the input.
    fn apply(&self, input: &str, context: &FilterContext<'_>) -> Result<String, TextError>;
}

/// A pipeline stage as written in a format's configuration.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "filter", rename_all = "snake_case", deny_unknown_fields)]
pub enum FilterConfig {
    /// Escape the whole input: it is plain text, never markup.
    EscapeText,
    /// Blank lines separate paragraphs; other line breaks become `<br>`.
    LineBreaks,
    /// Bare `http://`, `https://` and `mailto:` URLs in text become links.
    AutoLink,
    /// CommonMark input.
    Markdown {
        /// What happens to HTML written inside the Markdown.
        #[serde(default)]
        raw_html: RawHtml,
        /// GitHub-style pipe tables.
        #[serde(default)]
        tables: bool,
        /// `~~strikethrough~~`.
        #[serde(default)]
        strikethrough: bool,
    },
    /// Give every heading an anchor id derived from its text.
    HeadingIds,
    /// A filter registered under this name in the [`FilterRegistry`].
    Custom { name: MachineName },
}

/// Filters supplied by modules, by name.
#[derive(Debug, Clone, Default)]
pub struct FilterRegistry {
    custom: BTreeMap<MachineName, Arc<dyn Filter>>,
}

impl FilterRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `filter` as `name`; refuses a second filter with the same name.
    pub fn register(
        &mut self,
        name: MachineName,
        filter: Arc<dyn Filter>,
    ) -> Result<(), TextError> {
        if self.custom.contains_key(&name) {
            return Err(TextError::InvalidFormat(msg!(
                "text-filter-registered",
                name = name.as_str()
            )));
        }
        self.custom.insert(name, filter);
        Ok(())
    }

    /// The filter a configuration entry stands for.
    pub(crate) fn resolve(&self, config: &FilterConfig) -> Result<Arc<dyn Filter>, TextError> {
        Ok(match config {
            FilterConfig::EscapeText => Arc::new(EscapeText),
            FilterConfig::LineBreaks => Arc::new(LineBreaks),
            FilterConfig::AutoLink => Arc::new(AutoLink),
            FilterConfig::Markdown {
                raw_html,
                tables,
                strikethrough,
            } => Arc::new(Markdown {
                raw_html: *raw_html,
                tables: *tables,
                strikethrough: *strikethrough,
            }),
            FilterConfig::HeadingIds => Arc::new(HeadingIds),
            FilterConfig::Custom { name } => self
                .custom
                .get(name)
                .cloned()
                .ok_or_else(|| TextError::UnknownFilter(name.to_string()))?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Upper;

    impl Filter for Upper {
        fn revision(&self) -> &str {
            "1"
        }

        fn apply(&self, input: &str, _: &FilterContext<'_>) -> Result<String, TextError> {
            Ok(input.to_uppercase())
        }
    }

    #[test]
    fn resolves_built_in_and_registered_filters() {
        let mut registry = FilterRegistry::new();
        let name = MachineName::new("upper").expect("name");
        registry
            .register(name.clone(), Arc::new(Upper))
            .expect("registered");
        assert!(registry.register(name.clone(), Arc::new(Upper)).is_err());
        let context = FilterContext {
            limits: &Limits::DEFAULT,
            id_prefix: "text-",
        };
        let filter = registry
            .resolve(&FilterConfig::Custom { name })
            .expect("resolved");
        assert_eq!(filter.apply("ab", &context).expect("ok"), "AB");
        assert_eq!(
            registry
                .resolve(&FilterConfig::Custom {
                    name: MachineName::new("missing").expect("name")
                })
                .err(),
            Some(TextError::UnknownFilter("missing".into()))
        );
        for config in [
            FilterConfig::EscapeText,
            FilterConfig::LineBreaks,
            FilterConfig::AutoLink,
            FilterConfig::HeadingIds,
            FilterConfig::Markdown {
                raw_html: RawHtml::Escape,
                tables: true,
                strikethrough: true,
            },
        ] {
            let filter = registry.resolve(&config).expect("built in");
            assert!(!filter.revision().is_empty());
        }
    }

    #[test]
    fn configuration_form() {
        let yaml = "- filter: escape_text\n- filter: markdown\n  tables: true\n- filter: custom\n  name: upper\n";
        let parsed: Vec<FilterConfig> = serde_yaml_ng::from_str(yaml).expect("parsed");
        assert_eq!(
            parsed,
            vec![
                FilterConfig::EscapeText,
                FilterConfig::Markdown {
                    raw_html: RawHtml::Escape,
                    tables: true,
                    strikethrough: false
                },
                FilterConfig::Custom {
                    name: MachineName::new("upper").expect("name")
                },
            ]
        );
        assert!(serde_yaml_ng::from_str::<Vec<FilterConfig>>("- filter: sanitise\n").is_err());
        assert!(
            serde_yaml_ng::from_str::<Vec<FilterConfig>>("- filter: markdown\n  html: x\n")
                .is_err()
        );
    }
}
