//! The crate's error type.

use std::fmt;

use corlith_core::{Message, Text, msg};

/// Why text could not be rendered, or a format could not be built.
///
/// Rendering never panics and never returns partially processed markup: every failure is
/// one of these, and the caller shows the author a message (the limit variants are the
/// author's input; the others are configuration or a bug).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextError {
    /// The text submitted is larger than the format accepts.
    InputTooLarge { size: usize, limit: usize },
    /// A filter, or the sanitiser, produced more than the format's output budget.
    OutputTooLarge { limit: usize },
    /// The markup nests elements more deeply than the format accepts.
    TooDeep { limit: usize },
    /// The markup has more elements than the format accepts.
    TooManyElements { limit: usize },
    /// The markup has more nodes (elements, comments and texts between them) than the format
    /// accepts; mostly comments, or the elements would be too many first.
    TooManyNodes { limit: usize },
    /// The tags of the markup have more attributes, in one tag or in all, than the format
    /// accepts. An author gets there with a quotation mark missing or left over, which makes an
    /// attribute of every word up to the next one, or with an element left open (`<font …>`),
    /// which the parser opens again in every later paragraph.
    TooManyAttributes,
    /// Reading the markup takes more steps than its length allows: very many tags stand deep
    /// inside others, or among formatting elements that were left open.
    TooComplex,
    /// The markup could not be brought to a form that parses back to itself.
    Unstable,
    /// The format's configuration is invalid; the message says why (it starts with
    /// "invalid text format").
    InvalidFormat(Message),
    /// The format names a filter nobody registered.
    UnknownFilter(String),
    /// A filter failed.
    Filter { filter: String, message: String },
}

impl TextError {
    /// An invalid format whose reason is `detail` (text from another library).
    pub fn invalid_format(detail: impl fmt::Display) -> Self {
        Self::InvalidFormat(msg!("text-invalid-format", detail = detail.to_string()))
    }

    /// What went wrong, as a message shown in the viewer's language.
    pub fn message(&self) -> Message {
        match self {
            Self::InputTooLarge { size, limit } => {
                msg!("text-input-too-large", size = *size, limit = *limit)
            }
            Self::OutputTooLarge { limit } => msg!("text-output-too-large", limit = *limit),
            Self::TooDeep { limit } => msg!("text-too-deep", limit = *limit),
            Self::TooManyElements { limit } => msg!("text-too-many-elements", limit = *limit),
            Self::TooManyNodes { limit } => msg!("text-too-many-nodes", limit = *limit),
            Self::TooManyAttributes => msg!("text-too-many-attributes"),
            Self::TooComplex => msg!("text-too-complex"),
            Self::Unstable => msg!("text-unstable"),
            Self::InvalidFormat(message) => message.clone(),
            Self::UnknownFilter(name) => msg!("text-unknown-filter", name = name.as_str()),
            Self::Filter { filter, message } => msg!(
                "text-filter-failed",
                filter = filter.as_str(),
                message = message.as_str()
            ),
        }
    }

    /// Whether the author's input caused this (as opposed to configuration or a bug).
    pub fn is_input_error(&self) -> bool {
        matches!(
            self,
            Self::InputTooLarge { .. }
                | Self::OutputTooLarge { .. }
                | Self::TooDeep { .. }
                | Self::TooManyElements { .. }
                | Self::TooManyNodes { .. }
                | Self::TooManyAttributes
                | Self::TooComplex
                | Self::Unstable
        )
    }
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", Text::from(self.message()))
    }
}

impl std::error::Error for TextError {}

impl From<TextError> for corlith_core::Error {
    fn from(error: TextError) -> Self {
        if error.is_input_error() {
            Self::invalid("text", error.message())
        } else if matches!(error, TextError::Filter { .. }) {
            Self::internal(error)
        } else {
            Self::config(error.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_onto_the_framework_error() {
        let input: corlith_core::Error = TextError::TooDeep { limit: 3 }.into();
        assert_eq!(input.code(), "validation");
        let config: corlith_core::Error = TextError::UnknownFilter("x".into()).into();
        assert_eq!(config.code(), "config");
        let filter: corlith_core::Error = TextError::Filter {
            filter: "f".into(),
            message: "m".into(),
        }
        .into();
        assert_eq!(filter.code(), "internal");
        assert!(TextError::Unstable.is_input_error());
        assert!(!TextError::invalid_format("x").is_input_error());
        assert_eq!(
            TextError::InputTooLarge { size: 9, limit: 8 }.to_string(),
            "the text is 9 bytes long; at most 8 are accepted"
        );
    }
}
