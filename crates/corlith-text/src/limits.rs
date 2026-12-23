//! Resource limits for rendering.

use serde::{Deserialize, Serialize};

use corlith_core::msg;

use crate::error::TextError;

/// Bounds on the work one rendering may do. Every limit is enforced with a typed
/// [`TextError`]; none can be switched off, and [`Limits::validate`] refuses values above
/// [`Limits::CEILING`].
///
/// Raising a limit makes room for longer texts, not for more work or memory for each byte:
///
/// - The steps for each byte are the same at any limits. What markup costs grows with its depth, so
///   above 512 KiB markup that is hardly more than tags (`<p>x</p>`) may be about 100 elements
///   deep, not [`Limits::max_depth`]; with a few words in each element it may be that deep. What
///   is deeper is refused as too complex. A shorter text has the steps of 512 KiB.
/// - A text may have 20,000 elements and one more for every four of its bytes, up to
///   [`Limits::max_elements`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// Bytes of text an author may submit.
    pub max_input_bytes: usize,
    /// Bytes any filter may produce, and bytes of the rendered HTML.
    pub max_output_bytes: usize,
    /// Element nesting depth.
    pub max_depth: usize,
    /// Elements in the markup (counting every element the parser creates); above 20,000, no more
    /// than the length of the text allows. Nodes of every kind, comments and texts included, may
    /// be four times this many.
    pub max_elements: usize,
}

impl Limits {
    /// The defaults: room for a long article, far below what hurts a server.
    pub const DEFAULT: Self = Self {
        max_input_bytes: 512 * 1024,
        max_output_bytes: 2 * 1024 * 1024,
        max_depth: 48,
        max_elements: 20_000,
    };

    /// The most any configuration may allow.
    pub const CEILING: Self = Self {
        max_input_bytes: 8 * 1024 * 1024,
        max_output_bytes: 32 * 1024 * 1024,
        max_depth: 256,
        max_elements: 500_000,
    };

    /// Refuses a zero limit, a limit above [`Limits::CEILING`], and an output budget
    /// smaller than the input budget.
    pub fn validate(&self) -> Result<(), TextError> {
        let checks = [
            (
                "max_input_bytes",
                self.max_input_bytes,
                Self::CEILING.max_input_bytes,
            ),
            (
                "max_output_bytes",
                self.max_output_bytes,
                Self::CEILING.max_output_bytes,
            ),
            ("max_depth", self.max_depth, Self::CEILING.max_depth),
            (
                "max_elements",
                self.max_elements,
                Self::CEILING.max_elements,
            ),
        ];
        for (name, value, ceiling) in checks {
            if value == 0 || value > ceiling {
                return Err(TextError::InvalidFormat(msg!(
                    "text-limits-range",
                    name = name,
                    ceiling = ceiling
                )));
            }
        }
        if self.max_output_bytes < self.max_input_bytes {
            return Err(TextError::InvalidFormat(msg!("text-limits-output")));
        }
        Ok(())
    }
}

impl Limits {
    /// Which limits `self` raises above `before`, one sentence each.
    pub fn widening(&self, before: &Limits) -> Vec<String> {
        [
            (
                "max_input_bytes",
                self.max_input_bytes,
                before.max_input_bytes,
            ),
            (
                "max_output_bytes",
                self.max_output_bytes,
                before.max_output_bytes,
            ),
            ("max_depth", self.max_depth, before.max_depth),
            ("max_elements", self.max_elements, before.max_elements),
        ]
        .into_iter()
        .filter(|(_, now, then)| now > then)
        .map(|(name, now, then)| format!("raises limits.{name} from {then} to {now}"))
        .collect()
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_ceiling_are_valid() {
        assert_eq!(Limits::DEFAULT.validate(), Ok(()));
        assert_eq!(Limits::CEILING.validate(), Ok(()));
    }

    #[test]
    fn refuses_zero_excessive_and_inverted_limits() {
        for limits in [
            Limits {
                max_depth: 0,
                ..Limits::DEFAULT
            },
            Limits {
                max_elements: Limits::CEILING.max_elements + 1,
                ..Limits::DEFAULT
            },
            Limits {
                max_input_bytes: 10,
                max_output_bytes: 9,
                ..Limits::DEFAULT
            },
        ] {
            assert!(matches!(
                limits.validate(),
                Err(TextError::InvalidFormat(_))
            ));
        }
    }

    #[test]
    fn missing_fields_take_defaults() {
        let limits: Limits = serde_json::from_str(r#"{"max_depth": 10}"#).expect("parsed");
        assert_eq!(limits.max_depth, 10);
        assert_eq!(limits.max_elements, Limits::DEFAULT.max_elements);
        assert!(serde_json::from_str::<Limits>(r#"{"max_dept": 10}"#).is_err());
    }
}
