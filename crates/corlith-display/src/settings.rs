//! What a presenter or an input says about its settings, so that the administration can offer a
//! field for each. It stands beside the typed settings the server checks: the bounds and choices
//! here are the ones the checks use, and a test holds the two to the same list of names.

use corlith_core::{Message, Text};
use serde_json::{Value, json};

/// One setting.
#[derive(Debug, Clone)]
pub struct Setting {
    /// Its key in the settings object.
    pub name: &'static str,
    pub label: Message,
    pub help: Message,
    pub kind: SettingKind,
}

/// What a setting holds. A setting left out has its default.
#[derive(Debug, Clone)]
pub enum SettingKind {
    /// A whole number from `min` to `max`.
    Integer {
        min: u32,
        max: u32,
        default: Option<u32>,
    },
    /// Plain text of at most `max` characters.
    Text {
        max: usize,
        default: &'static str,
    },
    /// One of `choices`, each a stored value and its label.
    Choice {
        choices: Vec<(&'static str, Message)>,
        default: &'static str,
    },
    Boolean {
        default: bool,
    },
    /// One of the site's image renditions, or none.
    ImageRendition,
}

impl Setting {
    pub fn new(name: &'static str, label: Message, help: Message, kind: SettingKind) -> Self {
        Self {
            name,
            label,
            help,
            kind,
        }
    }

    /// As the administration takes it, in the language of the request.
    pub fn described(&self) -> Value {
        let text = |message: &Message| Text::from(message.clone()).current();
        let mut out = match &self.kind {
            SettingKind::Integer { min, max, default } => {
                json!({ "kind": "integer", "min": min, "max": max, "default": default })
            }
            SettingKind::Text { max, default } => {
                json!({ "kind": "text", "max": max, "default": default })
            }
            SettingKind::Choice { choices, default } => {
                let choices: Vec<Value> = choices
                    .iter()
                    .map(|(value, label)| json!({ "value": value, "label": text(label) }))
                    .collect();
                json!({ "kind": "choice", "choices": choices, "default": default })
            }
            SettingKind::Boolean { default } => json!({ "kind": "boolean", "default": default }),
            SettingKind::ImageRendition => json!({ "kind": "image_rendition" }),
        };
        out["name"] = json!(self.name);
        out["label"] = json!(text(&self.label));
        out["help"] = json!(text(&self.help));
        out
    }
}
