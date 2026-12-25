//! Anchor ids for headings.

use super::{Filter, FilterContext};
use crate::anchors::Slugs;
use crate::dom::{self, NodeId};
use crate::error::TextError;
use crate::policy::HEADINGS;
use crate::steps::Steps;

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
        with_ids(input, context, &Steps::to_parse(input, context.limits))
    }
}

/// `input` with ids. A heading's text is read up to the end of its slug only, but may be read
/// again for every heading around it: `steps` pay for that.
fn with_ids(input: &str, context: &FilterContext<'_>, steps: &Steps) -> Result<String, TextError> {
    let mut tree = dom::parse(input, context.limits)?;
    let headings: Vec<NodeId> = tree
        .descendants()
        .filter(|&id| HEADINGS.iter().any(|h| tree.is_html(id, h)))
        .collect();
    let mut slugs = Slugs::default();
    for heading in headings {
        let id = slugs.of(&tree, heading, steps)?;
        tree.set_attr(heading, "id", &format!("{}{id}", context.id_prefix));
    }
    tree.serialize()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::Limits;
    use crate::steps::READ;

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
    fn every_reading_of_a_headings_text_is_paid() {
        // What the headings around it add to the steps for one text of dashes, which never ends
        // a slug.
        let spent = |headings: usize, dashes: usize| {
            let html = format!("{}{}", "<h2><div>".repeat(headings), "-".repeat(dashes));
            let context = FilterContext {
                limits: &Limits::DEFAULT,
                id_prefix: "text-",
            };
            let steps = Steps::for_bytes(1 << 20);
            with_ids(&html, &context, &steps).expect("ok");
            steps.spent()
        };
        // One node, whatever its length, and each character once for each heading.
        assert_eq!(spent(10, 5_000) - spent(10, 1_000), 10 * 4_000 * READ);
        assert_eq!(spent(20, 5_000) - spent(20, 1_000), 20 * 4_000 * READ);
    }

    #[test]
    fn leaves_other_markup_alone() {
        assert_eq!(ids("<p id=x>a</p>"), "<p id=\"x\">a</p>");
    }
}
