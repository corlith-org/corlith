//! The content types a manifest brings.

use std::collections::BTreeSet;

use corlith_core::{Text, ValidationErrors, msg};

use crate::declared::{count, refuse};
use crate::manifest::Manifest;
use crate::records::is_name;

impl Manifest {
    pub(crate) fn validate_content(&self, errors: &mut ValidationErrors) {
        let mut seen = BTreeSet::new();
        for kind in &self.content_types {
            let name = kind.name.as_str();
            if !is_name(name) {
                refuse(errors, "content_types", name, "not a name");
            }
            if !seen.insert(name) {
                errors.add("content_types", msg!("plugin-declared-twice", name = name));
            }
            for why in kind.problems() {
                refuse(errors, "content_types", name, &why);
            }
        }
        count(errors, "content_types", self.content_types.len());
    }

    pub(crate) fn content_declarations(&self, out: &mut Vec<Text>) {
        for kind in &self.content_types {
            let label = kind.label.as_str();
            let fields: Vec<&str> = kind.fields.iter().map(|f| f.label.as_str()).collect();
            out.push(match &kind.address {
                Some(address) => msg!(
                    "plugin-declares-content-type-at",
                    label = label,
                    name = kind.name.as_str(),
                    fields = fields.join(", "),
                    address = address.as_str()
                )
                .into(),
                None => msg!(
                    "plugin-declares-content-type",
                    label = label,
                    name = kind.name.as_str(),
                    fields = fields.join(", ")
                )
                .into(),
            });
        }
    }

    pub(crate) fn content_since(&self, old: &Self, changes: &mut Vec<String>) {
        for kind in &self.content_types {
            if !old.content_types.contains(kind) {
                changes.push(format!("content type `{}`", kind.name));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"
        id = "events"
        name = "Events"
        version = "1.0.0"
        api_version = "0.3"

        [[content_types]]
        name = "event"
        label = "Event"
        address = "/events/{title}"
        full = ["starts"]

        [[content_types.fields]]
        name = "starts"
        type = "datetime"
        label = "Starts at"
        required = true
    "#;

    #[test]
    fn content_types_are_checked_shown_and_reviewed_again() {
        let parse = |toml: &str| Manifest::parse(toml.as_bytes());
        let manifest = parse(BASE).expect("valid");
        let said = manifest.declarations()[0].to_string();
        for needle in ["Event", "event", "Starts at", "/events/{title}"] {
            assert!(said.contains(needle), "{needle} not in {said}");
        }
        for (from, to, why) in [
            ("name = \"event\"", "name = \"Event!\"", "not a name"),
            ("full = [\"starts\"]", "full = [\"ends\"]", "only fields"),
            ("/events/{title}", "/admin/{title}", "address"),
            ("\"datetime\"", "\"html\"", "manifest"),
            ("\"0.3\"", "\"0.2\"", "content_types"),
        ] {
            let error = parse(&BASE.replacen(from, to, 1))
                .expect_err(why)
                .to_string();
            assert!(error.contains(why), "{error:?} lacks {why:?}");
        }
        assert!(manifest.declared_since(&manifest).is_empty());
        let old = parse(&BASE.replacen("required = true", "", 1)).expect("valid");
        assert_eq!(manifest.declared_since(&old), ["content type `event`"]);
    }
}
