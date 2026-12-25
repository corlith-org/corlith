//! Text formats: named, versioned pipelines that end in the sanitiser.

use std::sync::Arc;

use corlith_core::{Identifier, msg};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::TextError;
use crate::extract;
use crate::filters::{Filter, FilterConfig, FilterContext, FilterRegistry, RawHtml};
use crate::limits::Limits;
use crate::policy::{Policy, origin_of};
use crate::sanitise::{SafeHtml, Sanitiser};

/// Bumped whenever this crate changes what the sanitiser or a built-in filter produces,
/// so that every [`CompiledFormat::cache_key`] changes with it.
pub const RENDERER_REVISION: &str = "corlith-text/6";

/// Most filters a format may run.
const MAX_FILTERS: usize = 16;

/// A text format as configured: what authors write (the filters that turn it into HTML)
/// and what markup survives (the policy). Stored and exported like other configuration
/// (serde; unknown keys are refused). Build it with [`TextFormat::compile`] to render.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextFormat {
    /// Identifier, unique per site.
    pub name: Identifier,
    /// Name shown to editors.
    pub label: String,
    /// Increase whenever the configuration changes meaningfully; part of the cache key.
    pub version: u32,
    /// The filters, in order. The sanitiser always runs after the last one; it is not a
    /// filter and cannot be listed, moved or removed.
    #[serde(default)]
    pub filters: Vec<FilterConfig>,
    pub policy: Policy,
    #[serde(default)]
    pub limits: Limits,
    /// Marks a format meant only for trusted roles. This crate does not act on it: the
    /// caller decides who holds [`TextFormat::permission_name`].
    #[serde(default)]
    pub trusted_only: bool,
}

fn name(value: &str) -> Result<Identifier, TextError> {
    Identifier::new(value).map_err(TextError::invalid_format)
}

impl TextFormat {
    /// Plain text: everything escaped, blank lines make paragraphs, line breaks `<br>`,
    /// bare URLs links.
    pub fn plain() -> Result<Self, TextError> {
        Ok(Self {
            name: name("plain")?,
            label: "Plain text".into(),
            version: 1,
            filters: vec![
                FilterConfig::EscapeText,
                FilterConfig::LineBreaks,
                FilterConfig::AutoLink,
            ],
            policy: Policy::plain(),
            limits: Limits::default(),
            trusted_only: false,
        })
    }

    /// HTML limited to [`Policy::basic`], with line breaks and links added.
    pub fn basic() -> Result<Self, TextError> {
        Ok(Self {
            name: name("basic")?,
            label: "Basic HTML".into(),
            version: 1,
            filters: vec![FilterConfig::LineBreaks, FilterConfig::AutoLink],
            policy: Policy::basic(),
            limits: Limits::default(),
            trusted_only: false,
        })
    }

    /// HTML limited to [`Policy::rich`] (images, tables, figures), with links and heading
    /// anchors added. The format a block editor produces.
    pub fn rich() -> Result<Self, TextError> {
        Ok(Self {
            name: name("rich")?,
            label: "Rich HTML".into(),
            version: 1,
            filters: vec![FilterConfig::AutoLink, FilterConfig::HeadingIds],
            policy: Policy::rich(),
            limits: Limits::default(),
            trusted_only: false,
        })
    }

    /// CommonMark with tables and strikethrough, raw HTML escaped, limited to
    /// [`Policy::rich`] without heading level 1.
    pub fn markdown() -> Result<Self, TextError> {
        let mut policy = Policy::rich();
        policy.elements.remove("h1");
        Ok(Self {
            name: name("markdown")?,
            label: "Markdown".into(),
            version: 1,
            filters: vec![
                FilterConfig::Markdown {
                    raw_html: RawHtml::Escape,
                    tables: true,
                    strikethrough: true,
                },
                FilterConfig::AutoLink,
                FilterConfig::HeadingIds,
            ],
            policy,
            limits: Limits::default(),
            trusted_only: false,
        })
    }

    /// Every built-in format.
    pub fn built_in() -> Result<Vec<Self>, TextError> {
        Ok(vec![
            Self::plain()?,
            Self::basic()?,
            Self::rich()?,
            Self::markdown()?,
        ])
    }

    /// The permission a caller should require to use this format:
    /// `text.format.<name>.use`.
    pub fn permission_name(&self) -> String {
        format!("text.format.{}.use", self.name)
    }

    /// Checks the whole configuration (see [`Policy::validate`], [`Limits::validate`]).
    pub fn validate(&self) -> Result<(), TextError> {
        let label = self.label.trim();
        if label.is_empty() || label.chars().count() > 128 {
            return Err(TextError::InvalidFormat(msg!("text-format-label")));
        }
        if self.version == 0 {
            return Err(TextError::InvalidFormat(msg!("text-format-version")));
        }
        if self.filters.len() > MAX_FILTERS {
            return Err(TextError::InvalidFormat(msg!(
                "text-format-filters-count",
                max = MAX_FILTERS
            )));
        }
        if self.filters.contains(&FilterConfig::HeadingIds) && !self.policy.heading_ids {
            return Err(TextError::InvalidFormat(msg!("text-format-heading-ids")));
        }
        self.policy.validate()?;
        self.limits.validate()
    }

    /// What `self` lets authors do that `before` did not, one sentence each: the policy's
    /// and the limits' widening ([`Policy::widening`], [`Limits::widening`]), a format that
    /// stops escaping markup, Markdown that starts passing raw HTML on to the sanitiser or
    /// reading tables or strikethrough, and any change to the filters other than leaving some
    /// out while keeping the others in their order (ninth review Z5: a filter added, or the
    /// same filters in another order — `escape_text` moved before `markdown` lets Markdown
    /// through). Empty when the change only narrows or relabels.
    pub fn widening(&self, before: &TextFormat) -> Vec<String> {
        let mut wider = self.policy.widening(&before.policy);
        wider.extend(self.limits.widening(&before.limits));
        let markdown = |format: &TextFormat, wanted: fn(&RawHtml, bool, bool) -> bool| {
            format.filters.iter().any(|filter| match filter {
                FilterConfig::Markdown {
                    raw_html,
                    tables,
                    strikethrough,
                } => wanted(raw_html, *tables, *strikethrough),
                _ => false,
            })
        };
        if before.filters.contains(&FilterConfig::EscapeText)
            && !self.filters.contains(&FilterConfig::EscapeText)
        {
            wider.push("no longer escapes markup: authors may write HTML".to_owned());
        }
        // Whether the markup authors write is escaped is a property of the whole pipeline
        // (tenth review A5): losing it is widening whatever the filters become, also when the
        // escaping filter is a Markdown one that was left out or moved later.
        if escapes_written_markup(before) && !escapes_written_markup(self) {
            wider.push("no longer escapes the markup authors write".to_owned());
        }
        let raw_html = |raw: &RawHtml, _: bool, _: bool| *raw == RawHtml::Sanitise;
        if markdown(self, raw_html) && !markdown(before, raw_html) {
            wider.push("Markdown passes HTML on to the sanitiser".to_owned());
        }
        let tables = |_: &RawHtml, tables: bool, _: bool| tables;
        if markdown(self, tables) && !markdown(before, tables) {
            wider.push("Markdown reads tables".to_owned());
        }
        let strike = |_: &RawHtml, _: bool, strikethrough: bool| strikethrough;
        if markdown(self, strike) && !markdown(before, strike) {
            wider.push("Markdown reads strikethrough".to_owned());
        }
        let (after, earlier) = (filter_steps(self), filter_steps(before));
        if !same_or_fewer_steps(&after, &earlier) {
            let mut added = Vec::new();
            for (kind, _) in &after {
                let count =
                    |list: &[(String, bool)]| list.iter().filter(|(k, _)| k == kind).count();
                if count(&after) > count(&earlier) && !added.contains(kind) {
                    added.push(kind.clone());
                }
            }
            if added.is_empty() {
                wider.push(
                    "runs its filters in another order (or no longer escapes what one of them \
                     produces)"
                        .to_owned(),
                );
            }
            for kind in added {
                wider.push(format!("adds the filter {kind}"));
            }
        }
        wider
    }

    /// Validates the format and resolves its filters (custom ones from `registry`).
    pub fn compile(&self, registry: &FilterRegistry) -> Result<CompiledFormat, TextError> {
        self.validate()?;
        let stages = self
            .filters
            .iter()
            .map(|config| registry.resolve(config))
            .collect::<Result<Vec<_>, _>>()?;
        let sanitiser = Sanitiser::new(self.policy.clone(), self.limits)?;
        let cache_key = format!(
            "{}:{}:{}",
            self.name,
            self.version,
            &digest(self, &stages)?[..32]
        );
        let rendering = digest(
            &TextFormat {
                label: String::new(),
                version: 0,
                trusted_only: false,
                ..self.clone()
            },
            &stages,
        )?;
        Ok(CompiledFormat {
            format: self.clone(),
            stages,
            sanitiser,
            cache_key,
            rendering,
        })
    }
}

/// Whether `format` shows the markup its authors write as text: its first filter escapes
/// it (`escape_text`, or Markdown with raw HTML escaped), before anything else reads it.
fn escapes_written_markup(format: &TextFormat) -> bool {
    matches!(
        format.filters.first(),
        Some(
            FilterConfig::EscapeText
                | FilterConfig::Markdown {
                    raw_html: RawHtml::Escape,
                    ..
                }
        )
    )
}

/// A filter as an editor reads it.
/// The filters other than `escape_text`, in order, each with whether an `escape_text` runs
/// after it (so what it produces is escaped).
fn filter_steps(format: &TextFormat) -> Vec<(String, bool)> {
    let mut steps = Vec::new();
    for (index, filter) in format.filters.iter().enumerate() {
        if *filter == FilterConfig::EscapeText {
            continue;
        }
        let escaped = format.filters[index + 1..].contains(&FilterConfig::EscapeText);
        steps.push((filter_label(filter), escaped));
    }
    steps
}

/// Whether `after` is `before` with some steps left out, the others in their order, and
/// nothing `before` escaped left unescaped (escaping added is narrowing).
fn same_or_fewer_steps(after: &[(String, bool)], before: &[(String, bool)]) -> bool {
    let mut rest = before.iter();
    after.iter().all(|(kind, escaped)| {
        rest.any(|(candidate, was_escaped)| candidate == kind && (*escaped || !was_escaped))
    })
}

fn filter_label(filter: &FilterConfig) -> String {
    match filter {
        FilterConfig::EscapeText => "`escape_text`".to_owned(),
        FilterConfig::LineBreaks => "`line_breaks`".to_owned(),
        FilterConfig::AutoLink => "`auto_link`".to_owned(),
        FilterConfig::Markdown { .. } => "`markdown`".to_owned(),
        FilterConfig::HeadingIds => "`heading_ids`".to_owned(),
        FilterConfig::Custom { name } => format!("`{name}`"),
    }
}

/// A digest of `format`'s whole configuration, the renderer revision and every filter's.
fn digest(format: &TextFormat, stages: &[Arc<dyn Filter>]) -> Result<String, TextError> {
    let mut digest = Sha256::new();
    digest.update(RENDERER_REVISION.as_bytes());
    digest.update([0]);
    let config = serde_json::to_vec(format).map_err(TextError::invalid_format)?;
    digest.update(&config);
    for stage in stages {
        digest.update([0]);
        digest.update(stage.revision().as_bytes());
    }
    Ok(hex::encode(digest.finalize()))
}

/// A validated format, ready to render.
#[derive(Debug, Clone)]
pub struct CompiledFormat {
    format: TextFormat,
    stages: Vec<Arc<dyn Filter>>,
    sanitiser: Sanitiser,
    cache_key: String,
    rendering: String,
}

impl CompiledFormat {
    /// This format on the site at `origin` (`https://example.org`): links to it are the site's own
    /// (see [`crate::LinkPolicy::nofollow`]). Without it only relative addresses are.
    #[must_use]
    pub fn on_site(mut self, origin: &str) -> Self {
        self.sanitiser.place.origin = origin_of(origin);
        let digest = hex::encode(Sha256::digest(origin.as_bytes()));
        self.cache_key = format!("{}:{}", self.cache_key, &digest[..16]);
        self
    }

    /// This format for what a visitor wrote: its links that leave the site say so
    /// ([`crate::policy::VISITOR_REL`]), whatever the policy says of `nofollow`.
    #[must_use]
    pub fn by_visitor(&self) -> Self {
        let mut format = self.clone();
        if !format.sanitiser.place.by_visitor {
            format.sanitiser.place.by_visitor = true;
            format.cache_key.push_str(":visitor");
        }
        format
    }

    pub fn format(&self) -> &TextFormat {
        &self.format
    }

    pub fn sanitiser(&self) -> &Sanitiser {
        &self.sanitiser
    }

    /// `name:version:digest`, where the digest covers the whole configuration, the
    /// renderer revision and every filter's revision, and what [`on_site`](Self::on_site) and
    /// [`by_visitor`](Self::by_visitor) add. Equal keys render equal input
    /// equally (rendering is deterministic), so rendered output can be cached under it.
    pub fn cache_key(&self) -> &str {
        &self.cache_key
    }

    /// A digest of what decides the output: as [`cache_key`](Self::cache_key), but for the
    /// format's label, version and marker, which change nothing that is rendered, and for where
    /// it is shown and whose text it is, which change the `rel` of links only.
    pub fn rendering(&self) -> &str {
        &self.rendering
    }

    pub fn permission_name(&self) -> String {
        self.format.permission_name()
    }

    /// Runs the filters in order, then the sanitiser.
    pub fn render(&self, input: &str) -> Result<SafeHtml, TextError> {
        let limits = &self.format.limits;
        if input.len() > limits.max_input_bytes {
            return Err(TextError::InputTooLarge {
                size: input.len(),
                limit: limits.max_input_bytes,
            });
        }
        let context = FilterContext {
            limits,
            id_prefix: &self.format.policy.id_prefix,
        };
        let mut text = input.to_owned();
        for stage in &self.stages {
            text = stage.apply(&text, &context)?;
            if text.len() > limits.max_output_bytes {
                return Err(TextError::OutputTooLarge {
                    limit: limits.max_output_bytes,
                });
            }
        }
        self.sanitiser.sanitise_output(&text)
    }

    /// Turns output cached as text back into [`SafeHtml`] by sanitising it again (which
    /// leaves output of this format unchanged).
    pub fn restore(&self, cached: &str) -> Result<SafeHtml, TextError> {
        self.sanitiser.sanitise_output(cached)
    }

    /// A teaser of `html`: its first `max_chars` characters of text, cut at a word
    /// boundary where one is near, with an ellipsis, keeping the markup around the text
    /// and dropping everything after the cut. Works on the parsed tree, so it never cuts
    /// inside a tag or a character reference.
    pub fn summary(&self, html: &SafeHtml, max_chars: usize) -> Result<SafeHtml, TextError> {
        match extract::truncate(html, max_chars)? {
            Some(cut) => self.sanitiser.resanitise(&cut),
            None => Ok(html.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_formats_compile() {
        for format in TextFormat::built_in().expect("built in") {
            let compiled = format.compile(&FilterRegistry::new()).expect("compiles");
            assert!(
                compiled
                    .cache_key()
                    .starts_with(&format!("{}:1:", format.name))
            );
            assert_eq!(
                compiled.permission_name(),
                format!("text.format.{}.use", format.name)
            );
            assert!(corlith_core::permission::is_valid_permission_id(
                &compiled.permission_name()
            ));
            assert_eq!(compiled.format(), &format);
            assert_eq!(compiled.sanitiser().policy(), &format.policy);
        }
    }

    #[test]
    fn cache_key_follows_the_configuration() {
        let registry = FilterRegistry::new();
        let key = |format: &TextFormat| {
            format
                .compile(&registry)
                .expect("ok")
                .cache_key()
                .to_owned()
        };
        let base = TextFormat::basic().expect("built in");
        assert_eq!(key(&base), key(&TextFormat::basic().expect("built in")));
        let mut changed = TextFormat::basic().expect("built in");
        changed.policy.links.nofollow = false;
        assert_ne!(key(&base), key(&changed));
        let mut reordered = TextFormat::basic().expect("built in");
        reordered.filters.reverse();
        assert_ne!(key(&base), key(&reordered));
        let mut bumped = TextFormat::basic().expect("built in");
        bumped.version = 2;
        assert!(key(&bumped).starts_with("basic:2:"));
    }

    /// Fifty-seventh review AX1: a change of the label costs no reading of every item again, and
    /// a change of anything that decides the output, a filter's revision too, is never missed.
    #[test]
    fn rendering_follows_what_decides_the_output_only() {
        #[derive(Debug)]
        struct Custom(&'static str);
        impl Filter for Custom {
            fn revision(&self) -> &str {
                self.0
            }
            fn apply(&self, input: &str, _: &FilterContext<'_>) -> Result<String, TextError> {
                Ok(input.to_owned())
            }
        }
        let filter = Identifier::new("custom").expect("name");
        let with = |format: &TextFormat, revision| {
            let mut registry = FilterRegistry::new();
            registry
                .register(filter.clone(), Arc::new(Custom(revision)))
                .expect("registered");
            let compiled = format.compile(&registry).expect("ok");
            compiled.rendering().to_owned()
        };
        let mut base = TextFormat::rich().expect("built in");
        base.filters.push(FilterConfig::Custom {
            name: filter.clone(),
        });
        let same = |change: &dyn Fn(&mut TextFormat)| {
            let mut changed = base.clone();
            change(&mut changed);
            assert_ne!(changed, base);
            with(&changed, "1") == with(&base, "1")
        };
        assert!(same(&|format| format.label = "Other".into()));
        assert!(same(&|format| format.version += 1));
        assert!(same(&|format| format.trusted_only = true));
        assert!(!same(&|format| format.filters.rotate_left(1)));
        assert!(!same(&|format| drop(format.policy.elements.remove("a"))));
        assert!(!same(&|format| format.limits.max_depth -= 1));
        assert_ne!(with(&base, "1"), with(&base, "2"), "a filter's revision");
    }

    #[test]
    fn invalid_configuration_is_refused() {
        let registry = FilterRegistry::new();
        let mut no_label = TextFormat::basic().expect("built in");
        no_label.label = " ".into();
        let mut zero = TextFormat::basic().expect("built in");
        zero.version = 0;
        let mut ids = TextFormat::basic().expect("built in");
        ids.filters.push(FilterConfig::HeadingIds);
        let mut many = TextFormat::basic().expect("built in");
        many.filters = vec![FilterConfig::LineBreaks; MAX_FILTERS + 1];
        let mut limits = TextFormat::basic().expect("built in");
        limits.limits.max_elements = 0;
        for format in [no_label, zero, ids, many, limits] {
            assert!(matches!(
                format.compile(&registry),
                Err(TextError::InvalidFormat(_))
            ));
        }
        let mut unknown = TextFormat::basic().expect("built in");
        unknown.filters.push(FilterConfig::Custom {
            name: Identifier::new("nope").expect("name"),
        });
        assert_eq!(
            unknown.compile(&registry).err(),
            Some(TextError::UnknownFilter("nope".into()))
        );
    }

    #[test]
    fn configuration_round_trip() {
        for format in TextFormat::built_in().expect("built in") {
            let yaml = serde_yaml_ng::to_string(&format).expect("yaml");
            let back: TextFormat = serde_yaml_ng::from_str(&yaml).expect("parsed");
            assert_eq!(back, format);
        }
        let minimal: TextFormat = serde_yaml_ng::from_str(
            "name: notes\nlabel: Notes\nversion: 3\npolicy:\n  elements: {p: []}\n  url_schemes: [https]\n",
        )
        .expect("parsed");
        assert!(minimal.filters.is_empty());
        assert_eq!(minimal.limits, Limits::default());
        assert!(!minimal.trusted_only);
        assert!(
            serde_yaml_ng::from_str::<TextFormat>(
                "name: Bad Name\nlabel: x\nversion: 1\npolicy: {elements: {}, url_schemes: []}\n"
            )
            .is_err()
        );
    }

    #[test]
    fn widening_covers_policy_limits_escaping_and_raw_html() {
        let plain = TextFormat::plain().expect("built in");
        let basic = TextFormat::basic().expect("built in");
        assert!(plain.widening(&plain).is_empty());
        let mut relabelled = basic.clone();
        relabelled.label = "Simple".into();
        relabelled.version = 7;
        assert!(relabelled.widening(&basic).is_empty());
        let mut unescaped = plain.clone();
        unescaped.filters.retain(|f| f != &FilterConfig::EscapeText);
        assert!(
            unescaped
                .widening(&plain)
                .iter()
                .any(|w| w.contains("escapes"))
        );
        let mut bigger = basic.clone();
        bigger.limits.max_input_bytes = Limits::DEFAULT.max_input_bytes * 2;
        assert!(
            bigger
                .widening(&basic)
                .iter()
                .any(|w| w.contains("max_input_bytes"))
        );
        let markdown = TextFormat::markdown().expect("built in");
        let mut raw = markdown.clone();
        raw.filters[0] = FilterConfig::Markdown {
            raw_html: RawHtml::Sanitise,
            tables: true,
            strikethrough: true,
        };
        assert!(raw.widening(&markdown).iter().any(|w| w.contains("HTML")));
        assert!(markdown.widening(&raw).is_empty());
        let mut linked = basic.clone();
        linked.filters = vec![FilterConfig::LineBreaks];
        assert!(
            basic
                .widening(&linked)
                .iter()
                .any(|w| w.contains("auto_link"))
        );
        assert!(
            !TextFormat::rich()
                .expect("built in")
                .widening(&basic)
                .is_empty()
        );
    }

    /// Ninth review Z5: the filters' order, added filters and Markdown's syntax switches.
    #[test]
    fn widening_covers_filter_order_and_markdown_switches() {
        let markdown = TextFormat::markdown().expect("built in");
        let mut escaped = markdown.clone();
        escaped.filters = vec![markdown.filters[0].clone(), FilterConfig::EscapeText];
        let mut reordered = escaped.clone();
        reordered.filters = vec![FilterConfig::EscapeText, markdown.filters[0].clone()];
        assert!(
            reordered
                .widening(&escaped)
                .iter()
                .any(|w| w.contains("order")),
            "{:?}",
            reordered.widening(&escaped)
        );
        // Escaping added (here: basic becoming plain-like) is narrowing.
        let basic = TextFormat::basic().expect("built in");
        let mut escaping = basic.clone();
        escaping.filters.insert(0, FilterConfig::EscapeText);
        assert!(
            escaping.widening(&basic).is_empty(),
            "{:?}",
            escaping.widening(&basic)
        );
        // Leaving filters out, in order, is not widening; adding one back is.
        let mut fewer = markdown.clone();
        fewer.filters.remove(1);
        assert!(
            fewer.widening(&markdown).is_empty(),
            "{:?}",
            fewer.widening(&markdown)
        );
        assert!(
            markdown
                .widening(&fewer)
                .iter()
                .any(|w| w.contains("auto_link"))
        );
        let mut swapped = markdown.clone();
        swapped.filters.swap(1, 2);
        assert!(
            swapped
                .widening(&markdown)
                .iter()
                .any(|w| w.contains("order"))
        );
        let mut twice = markdown.clone();
        twice.filters.push(FilterConfig::AutoLink);
        assert!(
            twice
                .widening(&markdown)
                .iter()
                .any(|w| w.contains("auto_link"))
        );
        let mut plain_md = markdown.clone();
        plain_md.filters[0] = FilterConfig::Markdown {
            raw_html: RawHtml::Escape,
            tables: false,
            strikethrough: false,
        };
        assert!(plain_md.widening(&markdown).is_empty());
        let tables = markdown.widening(&plain_md);
        assert!(tables.iter().any(|w| w.contains("tables")), "{tables:?}");
        assert!(
            tables.iter().any(|w| w.contains("strikethrough")),
            "{tables:?}"
        );
        // Adding Markdown to a format that had none.
        let basic = TextFormat::basic().expect("built in");
        let mut with_md = basic.clone();
        with_md.filters.insert(0, plain_md.filters[0].clone());
        assert!(
            with_md
                .widening(&basic)
                .iter()
                .any(|w| w.contains("markdown"))
        );
    }

    #[test]
    fn renders_and_limits_input() {
        let format = TextFormat::plain()
            .expect("built in")
            .compile(&FilterRegistry::new())
            .expect("ok");
        assert_eq!(
            format
                .render("a < b\nsee https://x.test")
                .expect("ok")
                .as_str(),
            "<p>a &lt; b<br>\nsee <a href=\"https://x.test\" rel=\"noopener noreferrer nofollow\">https://x.test</a></p>"
        );
        let mut small = TextFormat::plain().expect("built in");
        small.limits = Limits {
            max_input_bytes: 4,
            max_output_bytes: 8,
            ..Limits::default()
        };
        let small = small.compile(&FilterRegistry::new()).expect("ok");
        assert_eq!(
            small.render("hello").err(),
            Some(TextError::InputTooLarge { size: 5, limit: 4 })
        );
        assert_eq!(
            small.render("<<<<").err(),
            Some(TextError::OutputTooLarge { limit: 8 })
        );
    }
}
