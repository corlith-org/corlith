//! Which tools of the site the model is told of, and what their answers hold.
//!
//! A list of what is allowed: a tool that is not on it is not offered, whatever it does. One is
//! added here, by hand, after asking three questions: does it change who may do what, does it
//! destroy anything, and what does a model — perhaps run by somebody else — learn from its answer?
//! What destroys something is listed as that ([`Offer::Destroy`]), and passes only when the tool
//! itself says that it may be a step ([`corlith_tools::Preview::destroys_as_a_step`]).

use std::collections::BTreeSet;

use corlith_ai::site_assistant::{SiteAssistant, SiteTool, SiteToolKind};
use corlith_core::Result;
use corlith_core::settings::DataClass;
use corlith_tools::{Described, Effect};

use crate::tools::{Invoker, Tools};

/// What an answer of a reading tool holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Holds {
    /// How the site is built.
    Configuration,
    /// Items: read as a visitor who is not signed in, unless the data policy lets the model have
    /// unpublished content too.
    Content,
    /// The person's own files in the library, whatever they administer. A name of a file says what
    /// it is for before anything is published with it, so only a model that may have unpublished
    /// content is told of them; and that of a private one may name a person, so only a model that
    /// may have personal data too is told of those.
    Library,
}

/// How a tool is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Offer {
    Read(Holds),
    /// It is written down as a step.
    Change,
    /// It is written down as a step that destroys something: marked as that, and run only when the
    /// person confirmed that very step.
    Destroy,
}

impl Offer {
    /// Whether a call of it is a step of a plan.
    pub fn is_step(self) -> bool {
        matches!(self, Self::Change | Self::Destroy)
    }
}

/// Every tool that is offered. Not here, on purpose: everything of accounts, roles, tokens,
/// agents and approvals, plugins, configuration as documents, imports, deploys and logs, and what
/// deletes or takes down items, terms, links, menus or files.
pub(super) const OFFERED: &[(&str, Offer)] = &[
    ("content.describe", Offer::Read(Holds::Configuration)),
    ("menu.list", Offer::Read(Holds::Configuration)),
    ("listing.list", Offer::Read(Holds::Configuration)),
    ("content.list", Offer::Read(Holds::Content)),
    ("content.show", Offer::Read(Holds::Content)),
    ("term.list", Offer::Read(Holds::Content)),
    ("media.list", Offer::Read(Holds::Library)),
    ("type.create", Offer::Change),
    ("type.add_field", Offer::Change),
    ("type.change_field", Offer::Change),
    ("type.remove_field", Offer::Destroy),
    ("listing.create", Offer::Change),
    ("listing.update", Offer::Change),
    ("listing.delete", Offer::Destroy),
    ("content.create", Offer::Change),
    ("content.update", Offer::Change),
    ("content.publish", Offer::Change),
    ("term.create_set", Offer::Change),
    ("term.create", Offer::Change),
    ("term.update", Offer::Change),
    ("menu.create", Offer::Change),
    ("menu.rename", Offer::Change),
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

/// The second line behind the list: never what changes authority or takes a secret; a reading tool
/// is one that only reads; and what destroys something is listed as that and says itself that it may
/// be a step.
fn fit(described: &Described, offer: Offer) -> bool {
    let definition = described.definition;
    !definition.authority
        && definition.cli.secret.is_none()
        && match offer {
            Offer::Read(_) => definition.effect == Effect::Read,
            Offer::Change => definition.effect == Effect::Write,
            Offer::Destroy => {
                definition.effect == Effect::Destructive && described.destroys_as_a_step
            }
        }
}

/// Which classes an answer holding `holds` may bring to the model, under its data policy: `None`
/// when it may not have it at all.
pub(super) fn classes(model: &SiteAssistant, holds: Holds) -> Option<BTreeSet<DataClass>> {
    let needed = match holds {
        Holds::Configuration => DataClass::Configuration,
        Holds::Content => DataClass::PublishedContent,
        Holds::Library => {
            let mut held =
                BTreeSet::from([DataClass::PublishedContent, DataClass::UnpublishedContent]);
            if !held.iter().all(|class| model.may_receive(*class)) {
                return None;
            }
            if model.may_receive(DataClass::PersonalData) {
                held.insert(DataClass::PersonalData);
            }
            return Some(held);
        }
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
        if !fit(&described, *offer) || !Tools::callable(&described, invoker) {
            continue;
        }
        let kind = match offer {
            Offer::Read(holds) if classes(model, *holds).is_none() => continue,
            Offer::Read(_) => SiteToolKind::Read,
            Offer::Change | Offer::Destroy => SiteToolKind::Change,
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
                "term.list",
                "media.list"
            ]
        );
        assert_eq!(
            names(SiteToolKind::Change),
            [
                "type.create",
                "type.add_field",
                "type.change_field",
                "type.remove_field",
                "listing.create",
                "listing.update",
                "listing.delete",
                "content.create",
                "content.update",
                "content.publish",
                "term.create_set",
                "term.create",
                "term.update",
                "menu.create",
                "menu.rename",
                "menu.add",
                "menu.update"
            ]
        );
        let destroying: Vec<&str> = OFFERED
            .iter()
            .filter(|(_, offer)| *offer == Offer::Destroy)
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(destroying, ["type.remove_field", "listing.delete"]);
        assert!(registry.described().len() > offered.len() + 50);
        assert_eq!(offer("thing.new"), None, "a tool nobody listed");
    }

    /// Should somebody list one all the same: nothing that changes authority or takes a secret
    /// passes the second line, nor what destroys without saying that it may be a step, as whichever
    /// kind it is listed.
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
            let described = registry.get(name).expect("a tool");
            for offer in [Offer::Change, Offer::Destroy, Offer::Read(Holds::Content)] {
                assert!(!fit(&described, offer), "{name}");
            }
        }
        let read = registry.get("content.list").expect("a tool");
        assert!(!fit(&read, Offer::Change), "a step that does nothing");
        // One that destroys is never offered as an ordinary change.
        let destroying = registry.get("type.remove_field").expect("a tool");
        assert!(fit(&destroying, Offer::Destroy) && !fit(&destroying, Offer::Change));
        let says_so: Vec<&str> = registry
            .described()
            .iter()
            .filter(|described| described.destroys_as_a_step)
            .map(|described| described.definition.name)
            .collect();
        assert_eq!(says_so, ["listing.delete", "type.remove_field"]);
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
        assert_eq!(
            reads(&[DataClass::PublishedContent, DataClass::UnpublishedContent]),
            ["content.list", "content.show", "term.list", "media.list"],
            "the files only with what is not published"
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
        // Private files, which may name people, are stated as what they are.
        let library = |allowed: &[DataClass]| classes(&model(allowed), Holds::Library);
        let both = [DataClass::PublishedContent, DataClass::UnpublishedContent];
        assert_eq!(library(&both), Some(BTreeSet::from(both)));
        assert_eq!(
            library(&DataClass::ALL),
            Some(BTreeSet::from([
                DataClass::PublishedContent,
                DataClass::UnpublishedContent,
                DataClass::PersonalData
            ]))
        );
        assert_eq!(library(&[DataClass::PersonalData]), None);
    }
}
