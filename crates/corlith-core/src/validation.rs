use std::collections::BTreeMap;
use std::fmt;

use corlith_i18n::Text;
use serde::Serialize;

/// Field-keyed validation messages.
///
/// Keys are field paths (`title`, `fields.body`). A message is a [`Text`]: a message of the
/// interface catalogue ([`crate::msg!`]) or plain text. The serialized form is the shape the
/// frontend expects for form errors, `{ "field": ["message", ...] }`, each message written in
/// the language of the request being served.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ValidationErrors(BTreeMap<String, Vec<Text>>);

impl ValidationErrors {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, field: impl Into<String>, message: impl Into<Text>) -> &mut Self {
        self.0.entry(field.into()).or_default().push(message.into());
        self
    }

    /// Absorb `other`, prefixing its keys with `prefix.`.
    pub fn merge_prefixed(&mut self, prefix: &str, other: ValidationErrors) {
        for (field, messages) in other.0 {
            self.0
                .entry(format!("{prefix}.{field}"))
                .or_default()
                .extend(messages);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, field: &str) -> &[Text] {
        self.0.get(field).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[Text])> {
        self.0
            .iter()
            .map(|(field, messages)| (field.as_str(), messages.as_slice()))
    }

    /// `Ok(())` when nothing was recorded, otherwise the errors as a framework error.
    pub fn into_result(self) -> crate::Result<()> {
        if self.is_empty() {
            Ok(())
        } else {
            Err(self.into())
        }
    }
}

impl fmt::Display for ValidationErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "validation failed")?;
        for (index, (field, messages)) in self.0.iter().enumerate() {
            let separator = if index == 0 { ": " } else { "; " };
            write!(f, "{separator}{field}: {}", messages.join(", "))?;
        }
        Ok(())
    }
}

impl std::error::Error for ValidationErrors {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_is_ok() {
        assert!(ValidationErrors::new().into_result().is_ok());
    }

    #[test]
    fn collects_and_formats() {
        let mut errors = ValidationErrors::new();
        errors
            .add("title", "is required")
            .add("title", "is too short")
            .add("body", "is required");
        assert_eq!(errors.get("title").len(), 2);
        assert!(errors.get("missing").is_empty());
        assert_eq!(
            errors.to_string(),
            "validation failed: body: is required; title: is required, is too short"
        );
        assert_eq!(errors.iter().count(), 2);
        assert!(matches!(
            errors.into_result(),
            Err(crate::Error::Validation(_))
        ));
    }

    #[test]
    fn merges_with_prefix_and_serializes_as_map() {
        let mut inner = ValidationErrors::new();
        inner.add("body", "is required");
        let mut outer = ValidationErrors::new();
        outer.merge_prefixed("fields", inner);
        let json = serde_json::to_value(&outer).expect("serializes");
        assert_eq!(json, serde_json::json!({ "fields.body": ["is required"] }));
    }
}
