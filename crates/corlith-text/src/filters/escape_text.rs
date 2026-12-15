//! Treats the input as plain text.

use super::{Filter, FilterContext};
use crate::error::TextError;
use crate::sanitise::escape_str;

/// Escapes every character with a meaning in HTML, so the input shows exactly as typed.
#[derive(Debug, Clone, Copy, Default)]
pub struct EscapeText;

impl Filter for EscapeText {
    fn revision(&self) -> &str {
        "escape_text/1"
    }

    fn apply(&self, input: &str, _: &FilterContext<'_>) -> Result<String, TextError> {
        Ok(escape_str(input))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::Limits;

    #[test]
    fn escapes_everything() {
        let context = FilterContext {
            limits: &Limits::DEFAULT,
            id_prefix: "text-",
        };
        assert_eq!(
            EscapeText.apply("<b>&'\"", &context).expect("ok"),
            "&lt;b&gt;&amp;&#39;&quot;"
        );
    }
}
