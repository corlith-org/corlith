//! What reading markup may cost, and who pays for it.
//!
//! Most of the work of the tokenizer, the tree builder and this crate's tree takes constant time
//! for each token or byte, and is bounded by the bytes. The table lists all that does not. It
//! was made by reading html5ever 0.40.1 (`tokenizer/mod.rs`, `tree_builder/mod.rs`, `rules.rs`)
//! and has to be checked again when that changes. *n* is the attributes of a tag, *open* the
//! stack of open elements, *list* the list of active formatting elements.
//!
//! | Cost | Where | Paid from |
//! |---|---|---|
//! | Each attribute compared with all before it: *n*(*n* - 1)/2 | tokenizer, `finish_attribute` | steps, by the [`Scanner`](crate::scan::Scanner), before the tag is read |
//! | Walks over *open*, of any length: scopes, end tags, foster parents, insertion mode | tree builder; each stop calls `elem_name` or `same_node` | steps, in those two calls |
//! | Walks over the elements of *list* | `position_in_active_formatting`, reconstruction; each stop calls `same_node` | steps, in that call |
//! | Walks over *list* that call nothing; attributes of its entries copied, sorted and compared | formatting tags: `create_formatting_element_for`, `adoption_agency` | steps, before the tag is processed: the list is walked once more and that walk is paid, too |
//! | Markers passed on the way through *list* | `position_in_active_formatting` | steps, for each formatting tag and new element, by the number of markers that can have been left behind |
//! | Elements made again, with their attributes | reconstruction, adoption | `max_elements`; the number and the bytes of attributes; steps |
//! | Nodes of the tree, of every kind | sink | nodes, four for each of `max_elements`; those that are no elements take two bytes of the text or more on average |
//! | Ancestors climbed, children and texts moved | [`Tree::append`](crate::dom::Tree::append), `reparent_children` | steps |
//! | Text of headings within headings, read for each | `heading_ids`, `Anchors::place`, `SafeHtml::toc` | steps of their own |
//!
//! The other passes (cleaning, serializing, links, plain text, summaries) visit each node a fixed
//! number of times.
//!
//! One budget of steps pays for all time, so that no two costs can be combined to slip between
//! two budgets. Measured in optimised code, a step takes 0.2 to 1.5 ns where the steps are most of
//! the work, and up to 2.3 ns counting what the tokenizer does for each byte besides (a text of
//! NUL characters, each reported as an error). The budget follows the bytes
//! really parsed ([`paid_bytes`]), so the time for a byte is bounded whatever the markup is.
//!
//! **Memory** follows the bytes as well. The parser makes elements of its own (it opens an
//! unclosed formatting element again in every later paragraph), so a limit alone would let a text
//! of 10 KB hold as much as one of 8 MB. Elements and attributes are therefore bounded by the
//! limits and by the length of the text ([`elements`], [`attributes`], [`attribute_bytes`]). The
//! parser copies no other nodes, so their number follows the length by itself.
//! None of these takes less than the default limits allow, and none falls when a limit is raised:
//! what was rendered within some limits can be read again within [`Limits::CEILING`].

use std::cell::Cell;

use crate::error::TextError;
use crate::limits::Limits;

/// Steps for each byte that is paid for. A plain paragraph takes a few; markup nested as deeply
/// as the default allows, with hardly any text, about half.
const PER_BYTE: usize = 128;

/// One comparison of an attribute's name with another.
const COMPARE: usize = 4;
/// One element of a stack, a list or a tree visited.
pub(crate) const VISIT: usize = 4;
/// One attribute copied.
pub(crate) const COPY: usize = 16;
/// One list of attributes copied and dropped again, besides its attributes: memory is asked for.
pub(crate) const LIST: usize = 48;
/// One character read again, and one copied.
pub(crate) const READ: usize = 1;
pub(crate) const KEEP: usize = 16;

/// The bytes a parse of `html` has budgets for: its own, or those of the longest text the format
/// accepts if that is more, but then no more than by default. So a short text may hold one very
/// long tag, and a high limit alone makes no short text expensive.
pub(crate) fn paid_bytes(html: &str, limits: &Limits) -> usize {
    limits
        .max_input_bytes
        .min(Limits::DEFAULT.max_input_bytes)
        .max(html.len())
}

/// Bytes parsed for each element beyond those the default allows. Hardly any markup is denser
/// (`<br>` takes four, `<p>x` as many), so what this refuses is a tree of copies.
const BYTES_PER_ELEMENT: usize = 4;
/// Bytes accepted as input, or parsed if that is more, for each attribute a tree may hold.
const BYTES_PER_ATTRIBUTE: usize = 4;
/// Copies of what a text holds: the parser keeps an unclosed formatting element up to three times
/// and makes each again in the next paragraph, as in old documents with an open `font` in every
/// one. The attributes of each copy count, and so does their text.
const COPIES: usize = 4;

/// The elements a parse of `html` may make: what the default allows and one more for every four
/// bytes, within the limit.
pub(crate) fn elements(html: &str, limits: &Limits) -> usize {
    limits
        .max_elements
        .min(Limits::DEFAULT.max_elements + html.len() / BYTES_PER_ELEMENT)
}

/// The attributes a parse of `html` may make: one for every four bytes the format accepts, but
/// not more than the default allows and one for every two bytes of the text (an attribute takes
/// eight or more as people write them, and is there four times).
pub(crate) fn attributes(html: &str, limits: &Limits) -> usize {
    let accepted = limits.max_input_bytes.max(html.len()) / BYTES_PER_ATTRIBUTE;
    accepted.min(
        Limits::DEFAULT.max_input_bytes / BYTES_PER_ATTRIBUTE
            + html.len().saturating_mul(COPIES) / 8,
    )
}

/// The bytes of attributes a parse of `html` may make: as much output as the default allows and
/// four times the text, within the limit.
pub(crate) fn attribute_bytes(html: &str, limits: &Limits) -> usize {
    limits
        .max_output_bytes
        .min(Limits::DEFAULT.max_output_bytes + html.len().saturating_mul(COPIES))
}

/// The budget of one parse.
#[derive(Debug)]
pub(crate) struct Steps {
    allowed: usize,
    left: Cell<usize>,
    /// Comparisons of attributes among what was spent.
    compared: Cell<usize>,
    ran_out: Cell<bool>,
    /// Times something was to be paid with nothing left.
    #[cfg(test)]
    unpaid: Cell<usize>,
}

impl Steps {
    /// Steps to parse `html` within `limits`.
    pub(crate) fn to_parse(html: &str, limits: &Limits) -> Self {
        Self::for_bytes(paid_bytes(html, limits))
    }

    pub(crate) fn for_bytes(bytes: usize) -> Self {
        let allowed = bytes.saturating_mul(PER_BYTE);
        Self {
            allowed,
            left: Cell::new(allowed),
            compared: Cell::new(0),
            ran_out: Cell::new(false),
            #[cfg(test)]
            unpaid: Cell::new(0),
        }
    }

    /// Takes `amount` off; `false` if there is not that much left.
    pub(crate) fn spend(&self, amount: usize) -> bool {
        let left = self.left.get().checked_sub(amount);
        self.left.set(left.unwrap_or(0));
        if left.is_none() {
            self.ran_out.set(true);
            #[cfg(test)]
            self.unpaid.set(self.unpaid.get() + 1);
        }
        left.is_some()
    }

    /// Pays for comparing an attribute with `others`.
    #[must_use]
    pub(crate) fn compare(&self, others: usize) -> bool {
        self.compared.set(self.compared.get() + others);
        self.spend(others.saturating_mul(COMPARE))
    }

    pub(crate) fn ran_out(&self) -> bool {
        self.ran_out.get()
    }

    /// What to tell the author when the steps ran out: what took most of them.
    pub(crate) fn error(&self) -> TextError {
        if self.compared.get().saturating_mul(2 * COMPARE) >= self.allowed {
            TextError::TooManyAttributes
        } else {
            TextError::TooComplex
        }
    }

    #[cfg(test)]
    pub(crate) fn compared(&self) -> usize {
        self.compared.get()
    }

    #[cfg(test)]
    pub(crate) fn unpaid(&self) -> usize {
        self.unpaid.get()
    }

    #[cfg(test)]
    pub(crate) fn spent(&self) -> usize {
        self.allowed - self.left.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_budget_follows_the_bytes_parsed() {
        let bytes = |length: usize, limits: &Limits| paid_bytes(&"x".repeat(length), limits);
        let default = Limits::DEFAULT.max_input_bytes;
        assert_eq!(bytes(10, &Limits::DEFAULT), default);
        // The sanitiser parses what the filters made, which may be longer than the input.
        assert_eq!(bytes(2 * default, &Limits::DEFAULT), 2 * default);
        // A high limit gives a short text no more than the default does.
        assert_eq!(bytes(10, &Limits::CEILING), default);
        assert_eq!(bytes(2 * default, &Limits::CEILING), 2 * default);
        let small = Limits {
            max_input_bytes: 100,
            ..Limits::DEFAULT
        };
        assert_eq!(bytes(10, &small), 100);
    }

    #[test]
    fn what_a_tree_may_hold_follows_the_bytes_parsed() {
        let (default, ceiling) = (&Limits::DEFAULT, &Limits::CEILING);
        let of = |length: usize, limits: &Limits| {
            let html = "x".repeat(length);
            (
                elements(&html, limits),
                attributes(&html, limits),
                attribute_bytes(&html, limits),
            )
        };
        // The default limits stay what they are, however short the text.
        let most = default.max_input_bytes;
        for length in [0, 10, most] {
            assert_eq!(of(length, default), (20_000, most / 4, 2 << 20));
        }
        // A filter may make the text longer than the input; it has attributes for its length.
        assert_eq!(of(3 * most, default), (20_000, 3 * most / 4, 2 << 20));
        // The ceiling adds little for a short text, and is reached by a long one.
        assert_eq!(of(0, ceiling), of(0, default));
        assert_eq!(
            of(10_000, ceiling),
            (22_500, most / 4 + 5_000, (2 << 20) + 40_000)
        );
        assert_eq!(
            of(ceiling.max_input_bytes, ceiling),
            (500_000, 2 << 20, 32 << 20)
        );
        // Reading what was rendered within some limits never needs more than the ceiling gives.
        for length in [0, 10_000, most, 3 * most] {
            let (now, most) = (of(length, default), of(length, ceiling));
            assert!(now.0 <= most.0 && now.1 <= most.1 && now.2 <= most.2);
        }
        // Lower limits hold.
        let small = Limits {
            max_input_bytes: 100,
            max_output_bytes: 200,
            max_elements: 50,
            ..Limits::DEFAULT
        };
        assert_eq!(of(100, &small), (50, 25, 200));
    }

    #[test]
    fn the_error_names_what_took_most_steps() {
        let steps = Steps::for_bytes(1);
        assert!(steps.compare(PER_BYTE / COMPARE / 2));
        assert!(!steps.ran_out());
        assert!(!steps.spend(PER_BYTE));
        assert!(steps.ran_out());
        assert_eq!(steps.error(), TextError::TooManyAttributes);
        let steps = Steps::for_bytes(1);
        assert!(steps.compare(1));
        assert!(!steps.spend(PER_BYTE));
        // Nothing is left, even for less.
        assert!(!steps.spend(1));
        assert_eq!(steps.error(), TextError::TooComplex);
    }
}
