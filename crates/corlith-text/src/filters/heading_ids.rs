//! Anchor ids for headings.

use std::collections::{BTreeMap, BTreeSet};

use super::{Filter, FilterContext};
use crate::dom::{self, NodeId};
use crate::error::TextError;
use crate::policy::{HEADINGS, slug};

/// Longest slug taken from a heading's text, leaving room for a number within
/// [`MAX_ID_LEN`](crate::policy::MAX_ID_LEN).
const BASE_LEN: usize = 60;

/// Gives every heading (`h1`–`h6`) an id made of the format's id prefix and a slug of its
/// text (`text-getting-started`), numbered when repeated (`text-notes-2`), replacing any
/// id the author wrote. The prefix ends in `-`, so no id can take the name of a document or
/// window property. A format with this filter must keep heading ids
/// ([`Policy::heading_ids`](crate::Policy::heading_ids)).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadingIds;

impl Filter for HeadingIds {
    fn revision(&self) -> &str {
        "heading_ids/1"
    }

    fn apply(&self, input: &str, context: &FilterContext<'_>) -> Result<String, TextError> {
        let mut tree = dom::parse(input, context.limits)?;
        let headings: Vec<NodeId> = tree
            .descendants()
            .filter(|&id| HEADINGS.iter().any(|h| tree.is_html(id, h)))
            .collect();
        let mut used: BTreeSet<String> = BTreeSet::new();
        // Per slug, the last number tried, so repeated headings stay linear.
        let mut last: BTreeMap<String, usize> = BTreeMap::new();
        for heading in headings {
            let mut base = slug(&tree.text_content(heading), BASE_LEN);
            if base.is_empty() {
                base = "section".to_owned();
            }
            let mut n = last.get(&base).copied().unwrap_or(1);
            let mut id = if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            };
            while used.contains(&id) {
                n += 1;
                id = format!("{base}-{n}");
            }
            last.insert(base, n);
            tree.set_attr(heading, "id", &format!("{}{id}", context.id_prefix));
            used.insert(id);
        }
        tree.serialize()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::Limits;

    fn ids(input: &str) -> String {
        HeadingIds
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
    fn generates_unique_prefixed_ids() {
        assert_eq!(
            ids(
                "<h2>Getting <em>started</em></h2><h3 id=location>Notes</h3><h3>Notes</h3><h4>!</h4>"
            ),
            "<h2 id=\"text-getting-started\">Getting <em>started</em></h2>\
             <h3 id=\"text-notes\">Notes</h3><h3 id=\"text-notes-2\">Notes</h3>\
             <h4 id=\"text-section\">!</h4>"
        );
    }

    #[test]
    fn numbered_ids_do_not_collide_with_literal_titles() {
        let out = ids("<h2>a-2</h2><h2>a</h2><h2>a</h2>");
        assert_eq!(
            out,
            "<h2 id=\"text-a-2\">a-2</h2><h2 id=\"text-a\">a</h2><h2 id=\"text-a-3\">a</h2>"
        );
    }

    #[test]
    fn leaves_other_markup_alone() {
        assert_eq!(ids("<p id=x>a</p>"), "<p id=\"x\">a</p>");
    }
}
