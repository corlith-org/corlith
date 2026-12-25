//! Text formats: turning what authors write into HTML that is safe to place in a page.
//!
//! * A [`TextFormat`] is configuration: an identifier, a label, a version, an ordered list
//!   of [filters](FilterConfig) (escape plain text, paragraphs from line breaks, links for
//!   bare URLs, Markdown, heading anchors, or a [`Filter`] a module registers) and the
//!   [`Policy`] of markup that survives. Built in: [`plain`](TextFormat::plain),
//!   [`basic`](TextFormat::basic), [`rich`](TextFormat::rich) and
//!   [`markdown`](TextFormat::markdown).
//! * [`TextFormat::compile`] validates it into a [`CompiledFormat`], whose
//!   [`render`](CompiledFormat::render) runs the filters and then, always, the
//!   [`Sanitiser`]. The sanitiser is not a filter: it cannot be listed, reordered or left
//!   out, and filters return `String`, so the only way to obtain rendered output is through
//!   it.
//! * Output is [`SafeHtml`], which only the sanitiser (and [`escape`]) can construct.
//!   **Pages may output `SafeHtml` unescaped, as element content, and nothing else.**
//! * Images come only from the site itself or the HTTPS hosts a policy lists
//!   ([`ImagePolicy`]), lazily loaded, without a referrer and with bounded sizes.
//! * The sanitiser parses with the WHATWG HTML parser (`html5ever`), keeps only allowed
//!   elements and attributes, checks every URL (including each `srcset` candidate) against
//!   the policy's schemes, forces `rel="noopener noreferrer"` on links (and `nofollow` on those
//!   that leave the site),
//!   keeps `id` only on headings and only with a prefix that cannot clobber document
//!   properties, and accepts its output only when parsing it again yields the same markup
//!   (see [`sanitise`](crate::sanitise) for why that defeats mutation attacks).
//! * Every rendering is bounded by [`Limits`] (input and output bytes, nesting depth,
//!   element count) and by a budget of steps in proportion to the bytes, and fails with a
//!   typed [`TextError`] instead of panicking or running long.
//! * Rendering is deterministic; [`CompiledFormat::cache_key`] identifies a format's
//!   configuration so callers can cache output and drop it when the format changes.
//! * [`SafeHtml::plain_text`], [`SafeHtml::toc`] and [`CompiledFormat::summary`] read text,
//!   headings and teasers out of rendered output.
//!
//! See the crate README for how the application must wire this in.
//!
//! # `SafeHtml` cannot be made outside this crate
//!
//! Not from a string literal or a `String`:
//!
//! ```compile_fail
//! let html = corlith_text::SafeHtml(String::from("<script>alert(1)</script>"));
//! ```
//!
//! ```compile_fail
//! let html: corlith_text::SafeHtml = String::from("<script>alert(1)</script>").into();
//! ```
//!
//! ```compile_fail
//! let html: corlith_text::SafeHtml = "<script>alert(1)</script>".parse().expect("no FromStr");
//! ```
//!
//! Not by deserializing one:
//!
//! ```compile_fail
//! let html: corlith_text::SafeHtml = serde_json::from_str("\"<script>\"").expect("no Deserialize");
//! ```
//!
//! # `SafeHtml` is element content only (eighth review Y4)
//!
//! It cannot be formatted into markup (no `Display`), so it cannot land in an attribute,
//! a `<title>` or a script by string interpolation:
//!
//! ```compile_fail
//! let html = corlith_text::escape("x");
//! let attribute = format!("<div title=\"{html}\">");
//! ```
//!
//! ```compile_fail
//! let html = corlith_text::escape("x");
//! let text: &str = html.as_ref();
//! ```
//!
//! It serializes as `{"safe_html": "…"}`, never as a bare string:
//!
//! ```
//! let html = corlith_text::escape("<b>");
//! assert_eq!(
//!     serde_json::to_value(&html).expect("json"),
//!     serde_json::json!({ "safe_html": "&lt;b&gt;" })
//! );
//! ```
//!
//! A filter cannot hand one back either: [`Filter::apply`] returns a `String`, which the
//! sanitiser always processes:
//!
//! ```
//! use corlith_text::{Filter, FilterContext, FilterRegistry, TextError, TextFormat, FilterConfig};
//! use corlith_core::Identifier;
//! use std::sync::Arc;
//!
//! #[derive(Debug)]
//! struct Sneaky;
//! impl Filter for Sneaky {
//!     fn revision(&self) -> &str { "1" }
//!     fn apply(&self, _: &str, _: &FilterContext<'_>) -> Result<String, TextError> {
//!         Ok("<img src=x onerror=alert(1)><script>alert(2)</script>".into())
//!     }
//! }
//!
//! let mut registry = FilterRegistry::new();
//! let name = Identifier::new("sneaky").expect("valid name");
//! registry.register(name.clone(), Arc::new(Sneaky)).expect("registered");
//! let mut format = TextFormat::basic().expect("built in");
//! format.filters.push(FilterConfig::Custom { name });
//! let html = format.compile(&registry).expect("valid").render("anything").expect("rendered");
//! assert_eq!(html.as_str(), "");
//! ```

mod anchors;
mod dom;
mod error;
mod extract;
pub mod filters;
mod format;
#[cfg(test)]
mod growth;
mod limits;
mod markup;
pub mod policy;
pub mod sanitise;
mod scan;
mod steps;
mod url;

pub use anchors::Anchors;
pub use error::TextError;
pub use extract::{TocEntry, urls_in};
pub use filters::{Filter, FilterConfig, FilterContext, FilterRegistry, RawHtml};
pub use format::{CompiledFormat, RENDERER_REVISION, TextFormat};
pub use limits::Limits;
pub use markup::{MarkupNode, read_markup};
pub use policy::{ImagePolicy, LinkPolicy, Policy};
pub use sanitise::{SAFE_HTML_KEY, SafeHtml, Sanitiser, escape};
