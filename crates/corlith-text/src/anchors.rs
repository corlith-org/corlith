//! Anchors of headings, each once on a page that may show several texts.

use std::collections::{BTreeMap, BTreeSet};

use crate::dom::{self, NodeId, Tree};
use crate::error::TextError;
use crate::extract::TocEntry;
use crate::limits::Limits;
use crate::policy::{HEADINGS, slug_of};
use crate::sanitise::SafeHtml;
use crate::steps::{READ, Steps, VISIT};

/// Longest slug taken from a heading's text, leaving room for a number within
/// [`MAX_ID_LEN`](crate::policy::MAX_ID_LEN).
const BASE_LEN: usize = 60;

/// What the anchors made here start with, as those of the `heading_ids` filter do by default: no
/// anchor can then take the name of a document or window property.
pub const PREFIX: &str = "text-";

/// Slugs of headings, numbered when repeated (`notes`, `notes-2`).
#[derive(Debug, Default)]
pub(crate) struct Slugs {
    used: BTreeSet<String>,
    /// Per slug, the last number tried, so repeated headings stay linear.
    last: BTreeMap<String, usize>,
}

impl Slugs {
    /// The slug of `heading`. Its text is read up to the end of the slug only, but may be read
    /// again for every heading around it: `steps` pay for that.
    pub(crate) fn of(
        &mut self,
        tree: &Tree,
        heading: NodeId,
        steps: &Steps,
    ) -> Result<String, TextError> {
        let text = tree
            .descendants_of(heading)
            .take_while(|_| steps.spend(VISIT))
            .filter_map(|id| tree.node_text(id))
            .flat_map(str::chars)
            .take_while(|_| steps.spend(READ));
        let slug = self.take(text);
        if steps.ran_out() {
            return Err(steps.error());
        }
        Ok(slug)
    }

    fn take(&mut self, text: impl Iterator<Item = char>) -> String {
        let mut base = slug_of(text, BASE_LEN);
        if base.is_empty() {
            base = "section".to_owned();
        }
        let mut n = self.last.get(&base).copied().unwrap_or(1);
        let mut id = if n == 1 {
            base.clone()
        } else {
            format!("{base}-{n}")
        };
        while self.used.contains(&id) {
            n += 1;
            id = format!("{base}-{n}");
        }
        self.last.insert(base, n);
        self.used.insert(id.clone());
        id
    }
}

/// The anchors of one page. A heading that has one keeps it, for links to it exist; only where
/// two texts brought the same one does the later get another.
#[derive(Debug, Default)]
pub struct Anchors {
    slugs: Slugs,
    placed: BTreeSet<String>,
}

impl Anchors {
    /// Leave the anchors `html` has to it: before any is given, for every text of the page.
    pub fn reserve(&mut self, html: &SafeHtml) -> Result<(), TextError> {
        for heading in html.toc()? {
            if let Some(own) = heading.id.as_deref().and_then(|id| id.strip_prefix(PREFIX)) {
                self.slugs.used.insert(own.to_owned());
            }
        }
        Ok(())
    }

    /// Leave the anchor `id` to what has it.
    pub fn reserve_id(&mut self, id: &str) {
        if let Some(own) = id.strip_prefix(PREFIX) {
            self.slugs.used.insert(own.to_owned());
        }
    }

    /// The anchor of a heading that is no formatted text.
    pub fn take(&mut self, text: &str) -> String {
        let slug = self.slugs.take(text.chars());
        self.placed(&slug)
    }

    fn placed(&mut self, slug: &str) -> String {
        let id = format!("{PREFIX}{slug}");
        self.placed.insert(id.clone());
        id
    }

    /// `html` with an anchor on every heading, and those headings in order.
    pub fn place(&mut self, html: &SafeHtml) -> Result<(SafeHtml, Vec<TocEntry>), TextError> {
        let steps = Steps::to_parse(html.as_str(), &Limits::CEILING);
        let mut tree = dom::parse(html.as_str(), &Limits::CEILING)?;
        let headings: Vec<NodeId> = tree
            .descendants()
            .filter(|&id| HEADINGS.iter().any(|h| tree.is_html(id, h)))
            .collect();
        let mut changed = false;
        for heading in headings {
            let own = tree.attr(heading, "id").map(str::to_owned);
            if own.is_some_and(|own| self.placed.insert(own)) {
                continue;
            }
            let slug = self.slugs.of(&tree, heading, &steps)?;
            let anchor = self.placed(&slug);
            tree.set_attr(heading, "id", &anchor);
            changed = true;
        }
        let placed = if changed {
            // Still what the sanitiser let through: one attribute more, of `[a-z0-9-]`.
            SafeHtml::with_anchors(tree.serialize()?)
        } else {
            html.clone()
        };
        let toc = placed.toc()?;
        Ok((placed, toc))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::Policy;
    use crate::sanitise::Sanitiser;

    fn safe(html: &str) -> SafeHtml {
        let mut policy = Policy::rich();
        policy.heading_ids = true;
        let sanitiser = Sanitiser::new(policy, Limits::DEFAULT).expect("a policy");
        sanitiser.sanitise(html).expect("safe")
    }

    #[test]
    fn a_page_has_every_anchor_once_and_keeps_those_it_had() {
        let first = safe("<h2>Notes</h2><p>a &lt;b&gt;</p><h3>Notes</h3>");
        let second = safe("<h2 id=\"text-notes\">Notes</h2><h2 id=\"text-old\">New words</h2>");
        let third = safe("<h2 id=\"text-old\">Old</h2>");
        let mut anchors = Anchors::default();
        for html in [&first, &second, &third] {
            anchors.reserve(html).expect("reserved");
        }
        assert_eq!(anchors.take("Notes"), "text-notes-2");
        let (html, toc) = anchors.place(&first).expect("placed");
        assert_eq!(
            html.as_str(),
            "<h2 id=\"text-notes-3\">Notes</h2><p>a &lt;b&gt;</p><h3 id=\"text-notes-4\">Notes</h3>"
        );
        assert_eq!(toc[1].level, 3);
        assert_eq!(anchors.place(&second).expect("placed").0, second);
        let (html, _) = anchors.place(&third).expect("placed");
        assert_eq!(html.as_str(), "<h2 id=\"text-old-2\">Old</h2>");
    }

    /// Security: words of a heading become an anchor of `[a-z0-9-]`, and what comes out is what
    /// the sanitiser would let through again unchanged.
    #[test]
    fn words_of_a_heading_break_out_of_nothing() {
        let hostile = safe(
            "<h2>\" onclick=alert(1) x=\"</h2><h2>&lt;script&gt;alert(1)&lt;/script&gt;</h2><h2>\u{202e}</h2>",
        );
        let (html, toc) = Anchors::default().place(&hostile).expect("placed");
        assert_eq!(safe(html.as_str()), html);
        for heading in toc {
            let anchor = heading.id.expect("an anchor");
            assert!(anchor.starts_with(PREFIX));
            assert!(
                anchor
                    .bytes()
                    .all(|b| b == b'-' || b.is_ascii_lowercase() || b.is_ascii_digit()),
                "{anchor}"
            );
        }
    }
}
