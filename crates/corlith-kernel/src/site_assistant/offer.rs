//! Which tools of the site the model is told of, and what their answers hold.
//!
//! A list of what is allowed: a tool that is not on it is not offered, whatever it does. One is
//! added here, by hand, after asking three questions: does it change who may do what, does it
//! destroy anything, and what does a model — perhaps run by somebody else — learn from its answer?

use std::collections::BTreeSet;

use corlith_ai::site_assistant::{SiteAssistant, SiteTool, SiteToolKind};
use corlith_core::Result;
use corlith_core::settings::DataClass;
use corlith_tools::{Definition, Effect};

use crate::tools::{Invoker, Tools};

/// What an answer of a reading tool holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Holds {
    /// How the site is built.
    Configuration,
    /// Items: read as a visitor who is not signed in, unless the data policy lets the model have
    /// unpublished content too.
    Content,
}

/// How a tool is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Offer {
    Read(Holds),
    /// It is written down as a step.
    Change,
}

/// Every tool that is offered. Not here, on purpose: everything of accounts, roles, tokens,
/// agents and approvals, plugins, configuration as documents, imports, deploys and logs, and what
/// deletes or takes down.
pub(super) const OFFERED: &[(&str, Offer)] = &[
    ("content.describe", Offer::Read(Holds::Configuration)),
    ("menu.list", Offer::Read(Holds::Configuration)),
    ("listing.list", Offer::Read(Holds::Configuration)),
    ("content.list", Offer::Read(Holds::Content)),
    ("content.show", Offer::Read(Holds::Content)),
    ("term.list", Offer::Read(Holds::Content)),
    ("type.create", Offer::Change),
    ("type.add_field", Offer::Change),
    ("listing.create", Offer::Change),
    ("content.create", Offer::Change),
    ("content.update", Offer::Change),
    ("content.publish", Offer::Change),
    ("term.create", Offer::Change),
    ("term.update", Offer::Change),
    ("menu.add", Offer::Change),
    ("menu.update", Offer::Change),
];

/// How `tool` is offered, if it is.
pub(super) fn offer(tool: &str) -> Option<Offer> {
    OFFERED
        .iter()
        .find(|(name, _)| *name == tool)
        .map(|(_, offer)| *offer)
}

/// The second line behind the list: never what destroys, changes authority or takes a secret, and
/// a reading tool is one that only reads.
fn fit(definition: &Definition, offer: Offer) -> bool {
    !definition.authority
        && definition.cli.secret.is_none()
        && definition.effect
            == match offer {
                Offer::Read(_) => Effect::Read,
                Offer::Change => Effect::Write,
            }
}

/// Which classes an answer holding `holds` may bring to the model, under its data policy: `None`
/// when it may not have it at all.
pub(super) fn classes(model: &SiteAssistant, holds: Holds) -> Option<BTreeSet<DataClass>> {
    let needed = match holds {
        Holds::Configuration => DataClass::Configuration,
        Holds::Content => DataClass::PublishedContent,
    };
    if !model.may_receive(needed) {
        return None;
    }
    let mut classes = BTreeSet::from([needed]);
    if holds == Holds::Content && model.may_receive(DataClass::UnpublishedContent) {
        classes.insert(DataClass::UnpublishedContent);
    }
    Some(classes)
}

/// The tools for a turn of `invoker`: what they could call themselves, and of what reads only
/// what the model may be told.
pub(super) fn offered(
    registry: &Tools,
    model: &SiteAssistant,
    invoker: &Invoker,
) -> Result<Vec<SiteTool>> {
    let mut out = Vec::new();
    for (name, offer) in OFFERED {
        let Some(described) = registry.get(name) else {
            return Err(corlith_core::Error::internal(format!(
                "the assistant offers `{name}`, which is no tool"
            )));
        };
        if !fit(described.definition, *offer) || !Tools::callable(&described, invoker) {
            continue;
        }
        let kind = match offer {
            Offer::Read(holds) if classes(model, *holds).is_none() => continue,
            Offer::Read(_) => SiteToolKind::Read,
            Offer::Change => SiteToolKind::Change,
        };
        out.push(SiteTool {
            name: (*name).to_owned(),
            description: described.definition.summary.to_owned(),
            input: described.input,
            kind,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use corlith_ai::site_assistant::TurnLimits;
    use corlith_ai::testing::MockProvider;
    use corlith_ai::{ModelGateway, Unmetered};
    use corlith_core::settings::{AiDataSettings, AiSettings};

    use super::*;

    fn model(outside: &[DataClass]) -> SiteAssistant {
        let settings = AiSettings {
            data: AiDataSettings {
                outside: outside.to_vec(),
                self_hosted: vec![],
            },
            ..AiSettings::default()
        };
        SiteAssistant::new(
            ModelGateway::new(
                Arc::new(MockProvider::new()),
                &settings,
                Arc::new(Unmetered),
            ),
            TurnLimits::default(),
        )
    }

    /// What the model is offered, written out: a tool added to the registry is not in it, and one
    /// added to the list fails here until somebody has said so a second time. The operator, who
    /// may call every tool, is offered no more.
    #[test]
    fn the_model_is_offered_these_tools_and_a_new_one_stays_out() {
        let registry = crate::tools::registry().expect("the tools");
        let operator = Invoker::operator_in_unit_tests();
        let all = model(&DataClass::ALL);
        let offered = offered(registry, &all, &operator).expect("offered");
        let names = |kind: SiteToolKind| -> Vec<&str> {
            offered
                .iter()
                .filter(|tool| tool.kind == kind)
                .map(|tool| tool.name.as_str())
                .collect()
        };
        assert_eq!(
            names(SiteToolKind::Read),
            [
                "content.describe",
                "menu.list",
                "listing.list",
                "content.list",
                "content.show",
                "term.list"
            ]
        );
        assert_eq!(
            names(SiteToolKind::Change),
            [
                "type.create",
                "type.add_field",
                "listing.create",
                "content.create",
                "content.update",
                "content.publish",
                "term.create",
                "term.update",
                "menu.add",
                "menu.update"
            ]
        );
        assert!(registry.described().len() > offered.len() + 50);
        assert_eq!(offer("thing.new"), None, "a tool nobody listed");
    }

    /// Should somebody list one all the same: nothing that changes authority, takes a secret or
    /// destroys passes the second line, as whichever kind it is listed.
    #[test]
    fn a_grave_tool_does_not_pass_even_when_listed() {
        let registry = crate::tools::registry().expect("the tools");
        for name in [
            "user.create",
            "role.grant",
            "agent.create_token",
            "config.set",
            "content.delete",
            "content.unpublish",
            "menu.remove",
            "maintenance.on",
        ] {
            let definition = registry.get(name).expect("a tool").definition;
            for offer in [Offer::Change, Offer::Read(Holds::Content)] {
                assert!(!fit(definition, offer), "{name}");
            }
        }
        let read = registry.get("content.list").expect("a tool").definition;
        assert!(!fit(read, Offer::Change), "a step that does nothing");
    }

    /// A model that may not have a class is not offered what would answer with it.
    #[test]
    fn the_data_policy_decides_what_can_be_read() {
        let registry = crate::tools::registry().expect("the tools");
        let operator = Invoker::operator_in_unit_tests();
        let reads = |allowed: &[DataClass]| -> Vec<String> {
            offered(registry, &model(allowed), &operator)
                .expect("offered")
                .into_iter()
                .filter(|tool| tool.kind == SiteToolKind::Read)
                .map(|tool| tool.name)
                .collect()
        };
        assert_eq!(
            reads(&[DataClass::PublishedContent]),
            ["content.list", "content.show", "term.list"]
        );
        assert_eq!(
            reads(&[DataClass::Configuration]),
            ["content.describe", "menu.list", "listing.list"]
        );
        assert!(reads(&[DataClass::UnpublishedContent, DataClass::PersonalData]).is_empty());
        let content = |allowed: &[DataClass]| classes(&model(allowed), Holds::Content);
        assert_eq!(
            content(&[DataClass::PublishedContent]),
            Some(BTreeSet::from([DataClass::PublishedContent]))
        );
        assert_eq!(
            content(&DataClass::ALL),
            Some(BTreeSet::from([
                DataClass::PublishedContent,
                DataClass::UnpublishedContent
            ]))
        );
    }
}
