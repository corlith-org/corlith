//! The crate's error type.

/// Why text could not be rendered, or a format could not be built.
///
/// Rendering never panics and never returns partially processed markup: every failure is
/// one of these, and the caller shows the author a message (the limit variants are the
/// author's input; the others are configuration or a bug).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TextError {
    /// The text submitted is larger than the format accepts.
    #[error("the text is {size} bytes long; at most {limit} are accepted")]
    InputTooLarge { size: usize, limit: usize },
    /// A filter, or the sanitiser, produced more than the format's output budget.
    #[error("the rendered text would be larger than {limit} bytes")]
    OutputTooLarge { limit: usize },
    /// The markup nests elements more deeply than the format accepts.
    #[error("the markup nests more than {limit} elements deep")]
    TooDeep { limit: usize },
    /// The markup has more elements than the format accepts.
    #[error("the markup has more than {limit} elements")]
    TooManyElements { limit: usize },
    /// The markup could not be brought to a form that parses back to itself.
    #[error("the markup could not be brought to a stable form")]
    Unstable,
    /// The format's configuration is invalid.
    #[error("invalid text format: {0}")]
    InvalidFormat(String),
    /// The format names a filter nobody registered.
    #[error("unknown text filter `{0}`")]
    UnknownFilter(String),
    /// A filter failed.
    #[error("text filter `{filter}` failed: {message}")]
    Filter { filter: String, message: String },
}

impl TextError {
    /// Whether the author's input caused this (as opposed to configuration or a bug).
    pub fn is_input_error(&self) -> bool {
        matches!(
            self,
            Self::InputTooLarge { .. }
                | Self::OutputTooLarge { .. }
                | Self::TooDeep { .. }
                | Self::TooManyElements { .. }
                | Self::Unstable
        )
    }
}

impl From<TextError> for corlith_core::Error {
    fn from(error: TextError) -> Self {
        if error.is_input_error() {
            Self::invalid("text", error.to_string())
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
        assert!(!TextError::InvalidFormat("x".into()).is_input_error());
        assert_eq!(
            TextError::InputTooLarge { size: 9, limit: 8 }.to_string(),
            "the text is 9 bytes long; at most 8 are accepted"
        );
    }
}
