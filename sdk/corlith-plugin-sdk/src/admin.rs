//! Parts of the administration that interface 0.3 lets a package draw or fill: a panel beside
//! the content form, a card on the dashboard, a column and an action in the content list. The
//! host calls the action the manifest names for each, with one of the inputs here, and holds
//! the answer to the type beside it.
//!
//! Like [`crate::records`] this file is compiled into both the guest SDK and the host, so it
//! may only depend on `serde`, `serde_json` and `std`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::content::MAX_ITEMS;
use crate::records::is_name;
use crate::services::{ServiceError, check_line};
use crate::ui::UiDocument;

/// Most values one panel proposes, and the size of one, serialized.
pub const MAX_PROPOSALS: usize = 20;
pub const MAX_PROPOSAL_BYTES: usize = 20_000;

type Checked<T = ()> = Result<T, ServiceError>;

fn invalid<T>(message: impl Into<String>) -> Checked<T> {
    Err(ServiceError::invalid(message))
}

/// What a `[[panels]]` action gets: the item as it stands in the form, saved or not.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PanelInput {
    pub panel: String,
    pub entity_type: String,
    pub subtype: String,
    /// `None` for an item that was never saved.
    pub id: Option<String>,
    pub language: String,
    pub title: String,
    /// The fields the person at the form may see.
    pub fields: BTreeMap<String, Value>,
}

/// What a panel shows, and what it would put into the form. Nothing is saved: the person takes
/// each value over or not, and saves the item themselves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelAnswer {
    pub document: UiDocument,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<Proposal>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    /// `title`, or a field the panel was given.
    pub field: String,
    /// What the person reads: "Shorter title".
    pub label: String,
    pub value: Value,
}

impl PanelAnswer {
    /// `mount`: the package's own. The editor's form checks a value taken over like any other.
    pub fn check(&self, input: &PanelInput, mount: &str) -> Checked {
        if self.document.validate(mount).is_err() {
            return invalid("the document has mistakes");
        }
        if self.proposals.len() > MAX_PROPOSALS {
            return invalid(format!("at most {MAX_PROPOSALS} proposals"));
        }
        for proposal in &self.proposals {
            let field = proposal.field.as_str();
            if field != "title" && !input.fields.contains_key(field) {
                return invalid(format!("`{field}` is no field the panel was given"));
            }
            check_line("a proposal's label", &proposal.label, true)?;
            // Formatted text names its format, which is the editor's choice.
            if holds_format(&proposal.value) {
                return invalid(format!("the text for `{field}` chooses a format"));
            }
            if proposal.value.to_string().len() > MAX_PROPOSAL_BYTES {
                return Err(ServiceError::too_large(format!(
                    "a proposal is at most {MAX_PROPOSAL_BYTES} bytes"
                )));
            }
        }
        Ok(())
    }
}

fn holds_format(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.contains_key("format") || map.values().any(holds_format),
        Value::Array(values) => values.iter().any(holds_format),
        _ => false,
    }
}

/// What a `[[cards]]` action gets; it answers a [`UiDocument`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardInput {
    pub card: String,
    pub language: String,
}

/// What a `[[list_columns]]` action gets: the items of one page of the list, all of which the
/// person looking at it may see.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnInput {
    pub column: String,
    pub entity_type: String,
    pub ids: Vec<String>,
    pub language: String,
}

/// One line of plain text by item id; an item left out has an empty cell.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnAnswer {
    pub cells: BTreeMap<String, String>,
}

impl ColumnAnswer {
    pub fn check(&self, input: &ColumnInput) -> Checked {
        for (id, text) in &self.cells {
            if !input.ids.contains(id) {
                return invalid("a cell of an item that was not asked about");
            }
            check_line("a cell", text, false)?;
        }
        Ok(())
    }
}

/// What a `[[list_actions]]` action gets: items the person chose, each of which they may edit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListActionInput {
    pub action: String,
    pub entity_type: String,
    pub ids: Vec<String>,
}

/// What came of it, item by item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListActionAnswer {
    #[serde(default)]
    pub done: BTreeSet<String>,
    /// Why not, by item id.
    #[serde(default)]
    pub failed: BTreeMap<String, String>,
    /// One line for the person.
    #[serde(default)]
    pub message: String,
}

impl ListActionAnswer {
    pub fn check(&self, input: &ListActionInput) -> Checked {
        let mut named = self.done.iter().chain(self.failed.keys());
        if !named.all(|id| input.ids.contains(id)) {
            return invalid("an item that was not chosen");
        }
        if self.done.iter().any(|id| self.failed.contains_key(id)) {
            return invalid("an item is done or failed, not both");
        }
        check_line("the message", &self.message, false)?;
        let mut reasons = self.failed.values();
        reasons.try_for_each(|reason| check_line("a reason", reason, true))
    }
}

/// Whether `ids` may be put to a column or an action: 1 to [`MAX_ITEMS`], each once.
pub fn check_chosen(ids: &[String]) -> Checked {
    let mut seen = BTreeSet::new();
    if (1..=MAX_ITEMS).contains(&ids.len()) && ids.iter().all(|id| seen.insert(id)) {
        Ok(())
    } else {
        invalid(format!("1 to {MAX_ITEMS} items, each once"))
    }
}

// ---------------------------------------------------------------------------------------
// Appearance

/// The steps of a `size` setting; what each measures is the theme's.
pub const SIZES: &[&str] = &["none", "small", "medium", "large", "full"];
/// The places of a `position` setting.
pub const POSITIONS: &[&str] = &[
    "top_left",
    "top",
    "top_right",
    "left",
    "centre",
    "right",
    "bottom_left",
    "bottom",
    "bottom_right",
];

/// `#rrggbb`. The host corrects a colour that text could not be read on.
pub fn is_colour(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|digits| {
        digits.len() == 6
            && digits
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// The name of an icon the host has: `arrow_right`.
pub fn is_icon(text: &str) -> bool {
    is_name(text)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn panel() -> PanelInput {
        PanelInput {
            fields: [("summary".to_owned(), json!("A"))].into(),
            ..PanelInput::default()
        }
    }

    #[test]
    fn a_panel_proposes_only_what_the_editor_could_type() {
        let check = |proposal: Value| {
            let document = UiDocument::new("SEO");
            let answer = json!({"document": document, "proposals": [proposal]});
            serde_json::from_value::<PanelAnswer>(answer)
                .map_err(|error| ServiceError::invalid(error.to_string()))
                .and_then(|answer| answer.check(&panel(), "/plugins/seo/"))
        };
        for field in ["title", "summary"] {
            assert_eq!(
                check(json!({"field": field, "label": "Shorter", "value": "B"})),
                Ok(())
            );
        }
        for bad in [
            json!({"field": "owner_id", "label": "x", "value": "1"}),
            json!({"field": "status", "label": "x", "value": true}),
            json!({"field": "summary", "label": "", "value": "B"}),
            json!({"field": "summary", "label": "a\nb", "value": "B"}),
            json!({"field": "summary", "label": "x", "value": {"value": "B", "format": "full"}}),
            json!({"field": "summary", "label": "x", "value": [{"value": "B", "format": "full"}]}),
            json!({"field": "summary", "label": "x", "value": "B".repeat(MAX_PROPOSAL_BYTES)}),
            json!({"field": "summary", "label": "x", "value": "B", "save": true}),
        ] {
            let text = bad.to_string();
            assert!(check(bad).is_err(), "{}", &text[..text.len().min(100)]);
        }
    }

    #[test]
    fn lists_hear_only_of_the_items_they_asked_about() {
        let ids = vec!["1".to_owned(), "2".to_owned()];
        let column = ColumnInput {
            ids: ids.clone(),
            ..ColumnInput::default()
        };
        let cells = |id: &str, text: &str| {
            let cells = [(id.to_owned(), text.to_owned())].into();
            ColumnAnswer { cells }.check(&column)
        };
        assert_eq!(cells("1", "4 sold"), Ok(()));
        assert!(cells("3", "x").is_err());
        assert!(cells("1", "a\nb").is_err());
        assert!(cells("1", &"x".repeat(301)).is_err());

        let action = ListActionInput {
            ids: ids.clone(),
            ..ListActionInput::default()
        };
        let answer = |answer: Value| {
            let answer: ListActionAnswer = serde_json::from_value(answer).expect("shape");
            answer.check(&action)
        };
        assert_eq!(
            answer(json!({"done": ["1"], "failed": {"2": "No"}, "message": "x"})),
            Ok(())
        );
        assert!(answer(json!({"done": ["3"]})).is_err());
        assert!(answer(json!({"failed": {"3": "No"}})).is_err());
        assert!(answer(json!({"done": ["1"], "failed": {"1": "No"}})).is_err());
        assert!(answer(json!({"failed": {"1": ""}})).is_err());
        assert!(answer(json!({"message": "\u{202e}x"})).is_err());

        assert_eq!(check_chosen(&ids), Ok(()));
        assert!(check_chosen(&[]).is_err());
        assert!(check_chosen(&["1".to_owned(), "1".to_owned()]).is_err());
        let many: Vec<String> = (0..=MAX_ITEMS).map(|id| id.to_string()).collect();
        assert!(check_chosen(&many).is_err());
    }

    #[test]
    fn colours_are_colours() {
        assert!(is_colour("#00ff7a"));
        for bad in [
            "#fff",
            "#00FF7A",
            "red",
            "#00ff7g",
            "#00ff7a;x",
            "url(#00ff7)",
        ] {
            assert!(!is_colour(bad), "{bad}");
        }
    }
}
