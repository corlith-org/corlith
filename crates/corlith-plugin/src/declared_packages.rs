//! What a manifest declares about other packages: the actions and filters it offers them, the
//! filters of theirs it answers, the pieces of theirs it shows, and the dependencies it can do
//! without.

use std::collections::BTreeSet;

use corlith_core::{Identifier, Text, ValidationErrors, msg};
use serde::{Deserialize, Serialize};

use crate::capability::Capability;
use crate::declared::{count, refuse};
use crate::manifest::{Manifest, PRIORITY_RANGE};
use crate::packages::{ActionSpec, Callers, MAX_CALLERS};
use crate::records::is_name;

/// One `[[filter_handlers]]` entry: a filter of another package this one answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilterHandlerSpec {
    pub package: Identifier,
    pub filter: String,
    /// Lower runs first.
    #[serde(default)]
    pub priority: i32,
}

/// One `[[slots]]` entry: a piece of another package this one's documents may show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub package: Identifier,
    pub piece: String,
}

impl Manifest {
    /// The range of versions of package `id` this one works with, if it names it at all.
    pub fn dependency(&self, id: &Identifier) -> Option<&semver::VersionReq> {
        self.dependencies
            .get(id)
            .or_else(|| self.optional_dependencies.get(id))
    }

    /// The action `name`, if the manifest declares it.
    pub fn action(&self, name: &str) -> Option<&ActionSpec> {
        self.actions.iter().find(|action| action.name == name)
    }

    pub(crate) fn validate_packages(&self, errors: &mut ValidationErrors) {
        if self.optional_dependencies.len() > crate::manifest::MAX_DEPENDENCIES {
            errors.add(
                "optional_dependencies",
                msg!(
                    "plugin-dependencies-count",
                    max = crate::manifest::MAX_DEPENDENCIES
                ),
            );
        }
        for id in self.optional_dependencies.keys() {
            if *id == self.id {
                errors.add("optional_dependencies", msg!("plugin-dependency-self"));
            }
            if self.dependencies.contains_key(id) {
                errors.add(
                    "optional_dependencies",
                    msg!("plugin-declared-twice", name = id.as_str()),
                );
            }
        }
        // A capability to call a package the manifest says nothing about would name a range of
        // versions nobody reviewed.
        for capability in &self.capabilities {
            if let Capability::PackageCall(id) = capability
                && self.dependency(id).is_none()
            {
                let why = "not one of `dependencies` or `optional_dependencies`";
                refuse(errors, "capabilities", id.as_str(), why);
            }
        }

        let mut seen = BTreeSet::new();
        for action in &self.actions {
            let name = action.name.as_str();
            if !is_name(name) {
                refuse(errors, "actions", name, "not a name");
            }
            if !seen.insert(name) {
                errors.add("actions", msg!("plugin-declared-twice", name = name));
            }
            if let Callers::These(packages) = &action.callers {
                let named =
                    |id: &String| Identifier::new(id.as_str()).is_ok_and(|id| id != self.id);
                if packages.len() > MAX_CALLERS || !packages.iter().all(named) {
                    let why = "`callers` is \"any\" or a list of other packages";
                    refuse(errors, "actions", name, why);
                }
            }
            for shape in [&action.input, &action.output] {
                if let Some(why) = shape.problem() {
                    refuse(errors, "actions", name, &why);
                }
            }
        }
        count(errors, "actions", self.actions.len());

        let mut seen = BTreeSet::new();
        for filter in &self.filters {
            let name = filter.name.as_str();
            if !is_name(name) {
                refuse(errors, "filters", name, "not a name");
            }
            if !seen.insert(name) {
                errors.add("filters", msg!("plugin-declared-twice", name = name));
            }
            for shape in [&filter.input, &filter.output] {
                if let Some(why) = shape.problem() {
                    refuse(errors, "filters", name, &why);
                }
            }
        }
        count(errors, "filters", self.filters.len());

        let mut seen = BTreeSet::new();
        for handler in &self.filter_handlers {
            let name = format!("{}.{}", handler.package, handler.filter);
            if !is_name(&handler.filter) || !PRIORITY_RANGE.contains(&handler.priority) {
                refuse(
                    errors,
                    "filter_handlers",
                    &name,
                    "not a filter, or not a priority",
                );
            }
            if self.dependency(&handler.package).is_none() {
                let why = "its package is not a dependency";
                refuse(errors, "filter_handlers", &name, why);
            }
            if !seen.insert(name.clone()) {
                errors.add(
                    "filter_handlers",
                    msg!("plugin-declared-twice", name = name),
                );
            }
        }
        count(errors, "filter_handlers", self.filter_handlers.len());

        let mut seen = BTreeSet::new();
        for slot in &self.slots {
            let name = format!("{}.{}", slot.package, slot.piece);
            if !is_name(&slot.piece) {
                refuse(errors, "slots", &name, "not a piece name");
            }
            if self.dependency(&slot.package).is_none() {
                refuse(errors, "slots", &name, "its package is not a dependency");
            }
            if !seen.insert(name.clone()) {
                errors.add("slots", msg!("plugin-declared-twice", name = name));
            }
        }
        count(errors, "slots", self.slots.len());
    }

    pub(crate) fn package_declarations(&self, out: &mut Vec<Text>) {
        for action in &self.actions {
            let name = action.name.as_str();
            match &action.callers {
                Callers::Any(_) => {
                    out.push(msg!("plugin-declares-action-any", name = name).into());
                }
                Callers::These(packages) if !packages.is_empty() => out.push(
                    msg!(
                        "plugin-declares-action",
                        name = name,
                        packages = packages.join(", ")
                    )
                    .into(),
                ),
                Callers::These(_) => {}
            }
        }
        for filter in &self.filters {
            out.push(msg!("plugin-declares-filter", name = filter.name.as_str()).into());
        }
        for handler in &self.filter_handlers {
            out.push(
                msg!(
                    "plugin-declares-filter-handler",
                    name = handler.filter.as_str(),
                    package = handler.package.as_str()
                )
                .into(),
            );
        }
        for slot in &self.slots {
            out.push(
                msg!(
                    "plugin-declares-slot",
                    name = slot.piece.as_str(),
                    package = slot.package.as_str()
                )
                .into(),
            );
        }
    }

    pub(crate) fn packages_since(&self, old: &Self, changes: &mut Vec<String>) {
        for action in &self.actions {
            let offered = |manifest: &Self| {
                let action = manifest.action(&action.name)?;
                Some(action.callers.clone())
            };
            if action.callers != Callers::default()
                && offered(old).as_ref() != Some(&action.callers)
            {
                changes.push(format!("action `{}`", action.name));
            }
        }
        for filter in &self.filters {
            if !old.filters.contains(filter) {
                changes.push(format!("filter `{}`", filter.name));
            }
        }
        for handler in &self.filter_handlers {
            let known = |before: &FilterHandlerSpec| {
                before.package == handler.package && before.filter == handler.filter
            };
            if !old.filter_handlers.iter().any(known) {
                changes.push(format!(
                    "filter handler `{}.{}`",
                    handler.package, handler.filter
                ));
            }
        }
        for slot in &self.slots {
            if !old.slots.contains(slot) {
                changes.push(format!("slot `{}.{}`", slot.package, slot.piece));
            }
        }
    }

    /// Whether every piece of another package `document` shows is one of `[[slots]]`.
    pub fn check_slots(&self, document: &crate::UiDocument) -> corlith_core::Result<()> {
        let undeclared = document.slots().into_iter().find(|(package, piece)| {
            !self
                .slots
                .iter()
                .any(|slot| slot.package.as_str() == *package && slot.piece == *piece)
        });
        match undeclared {
            None => Ok(()),
            Some((package, piece)) => Err(corlith_core::Error::plugin(format!(
                "the manifest declares no slot for `{package}.{piece}`"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packages::{Plain, Shape};
    use crate::ui::{UiDocument, UiNode};

    const BASE: &str = r#"
        id = "events"
        name = "Events"
        version = "1.0.0"
        api_version = "0.3"
        capabilities = ["package:call:tickets"]
        optional_dependencies = { tickets = "^1.0", cart = "*" }

        [[actions]]
        name = "seats_left"
        callers = ["tickets"]
        input = { event = "text" }
        output = { left = "integer" }

        [[actions]]
        name = "listing"
        callers = "any"

        [[filters]]
        name = "price"
        input = { cents = "integer" }
        output = { cents = "integer" }

        [[filter_handlers]]
        package = "cart"
        filter = "lines"

        [[slots]]
        package = "tickets"
        piece = "buy"
    "#;

    fn parse(toml: &str) -> corlith_core::Result<Manifest> {
        Manifest::parse(toml.as_bytes())
    }

    #[test]
    fn declarations_between_packages_are_checked() {
        let manifest = parse(BASE).expect("valid");
        let action = manifest.action("seats_left").expect("declared");
        assert!(
            action
                .output
                .check("it", &serde_json::json!({"left": 3}))
                .is_ok()
        );
        assert_eq!(
            manifest.action("listing").expect("declared").input,
            Shape::default()
        );
        assert_ne!(action.input, Shape::Plain(Plain::Text));
        let json = serde_json::to_string(&manifest).expect("serialises");
        assert_eq!(
            serde_json::from_str::<Manifest>(&json).expect("parses"),
            manifest
        );

        for (from, to, why) in [
            ("tickets = \"^1.0\", ", "", "`tickets`"),
            ("cart = \"*\"", "events = \"*\", cart = \"*\"", "itself"),
            (
                "name = \"listing\"",
                "name = \"seats_left\"",
                "declared twice",
            ),
            ("name = \"listing\"", "name = \"Listing\"", "not a name"),
            ("[\"tickets\"]", "[\"events\"]", "callers"),
            ("[\"tickets\"]", "[\"Tickets!\"]", "callers"),
            ("[\"tickets\"]", "\"everyone\"", "manifest"),
            ("event = \"text\"", "event = \"html\"", "manifest"),
            ("event = \"text\"", "Event = \"text\"", "not a field name"),
            (
                "package = \"cart\"",
                "package = \"basket\"",
                "not a dependency",
            ),
            (
                "package = \"tickets\"",
                "package = \"shop\"",
                "not a dependency",
            ),
            ("piece = \"buy\"", "piece = \"../buy\"", "not a piece name"),
            ("\"0.3\"", "\"0.2\"", "actions"),
        ] {
            assert!(BASE.contains(from), "{from}");
            let error = parse(&BASE.replacen(from, to, 1))
                .expect_err(why)
                .to_string();
            assert!(error.contains(why), "{error:?} lacks {why:?}");
        }
    }

    #[test]
    fn the_administrator_is_told_and_asked_again() {
        let manifest = parse(BASE).expect("valid");
        let said: Vec<String> = manifest
            .declarations()
            .iter()
            .map(ToString::to_string)
            .collect();
        for needle in ["seats_left", "listing", "price", "lines", "buy"] {
            assert!(
                said.iter().any(|s| s.contains(needle)),
                "{needle} not in {said:?}"
            );
        }
        for (from, to, what) in [
            (
                "callers = \"any\"",
                "callers = [\"tickets\"]",
                "action `listing`",
            ),
            ("callers = \"any\"", "", "action `listing`"),
            (
                "filter = \"lines\"",
                "filter = \"line\"",
                "filter handler `cart.lines`",
            ),
            ("piece = \"buy\"", "piece = \"sell\"", "slot `tickets.buy`"),
        ] {
            let old = parse(&BASE.replacen(from, to, 1)).expect(what);
            assert_eq!(manifest.declared_since(&old), [what]);
        }
    }

    #[test]
    fn only_declared_slots_are_shown() {
        let manifest = parse(BASE).expect("valid");
        let document = |package: &str, piece: &str| {
            UiDocument::new("x").push(UiNode::section(None, vec![UiNode::piece(package, piece)]))
        };
        manifest
            .check_slots(&document("tickets", "buy"))
            .expect("declared");
        for (package, piece) in [("tickets", "sell"), ("cart", "buy"), ("events", "buy")] {
            assert!(
                manifest.check_slots(&document(package, piece)).is_err(),
                "{package}.{piece}"
            );
        }
    }
}
