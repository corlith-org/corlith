//! The parts of the administration a plugin draws or fills: `[[panels]]`, `[[cards]]`,
//! `[[list_columns]]` and `[[list_actions]]`, in the manifest and as the host asks for them.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use corlith_core::{Error, Identifier, Result, Text, ValidationErrors, msg};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::UiDocument;
use crate::admin::{
    CardInput, ColumnAnswer, ColumnInput, ListActionAnswer, ListActionInput, PanelAnswer,
    PanelInput, check_chosen,
};
use crate::capability::Capability;
use crate::declared::{count, refuse};
use crate::manager::PluginManager;
use crate::manifest::{Manifest, text};
use crate::packages::{ActionCall, CallFrom, Callers, HostFeature};
use crate::records::is_name;
use crate::scope::{NestedCall, RequestScope};
use crate::services::ServiceError;

/// One `[[panels]]` entry: beside the form of content of `entity_type`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub name: String,
    pub title: String,
    pub entity_type: Identifier,
    /// Empty: every subtype.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtypes: Vec<String>,
    /// One of `[[actions]]` without `callers`.
    pub action: String,
}

/// One `[[cards]]` entry: on the dashboard of whoever holds `permission`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub name: String,
    pub title: String,
    /// One of the plugin's own.
    pub permission: String,
    pub action: String,
    /// How long the host keeps what it shows: 1 to 1,440 minutes.
    #[serde(default = "quarter")]
    pub cache_minutes: u32,
}

fn quarter() -> u32 {
    15
}

/// One `[[list_columns]]` entry: text in the content list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListColumn {
    pub name: String,
    pub title: String,
    pub entity_type: Identifier,
    pub action: String,
}

/// One `[[list_actions]]` entry: something to do with items chosen in the content list. The
/// host offers and passes on only items the person may edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListAction {
    pub name: String,
    pub title: String,
    pub entity_type: Identifier,
    pub action: String,
    /// What the host asks first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    /// For several items at once too.
    #[serde(default)]
    pub bulk: bool,
}

/// What every entry has: section, name, title, action and the entity type it reads.
type Entry<'a> = (
    &'static str,
    &'a str,
    &'a str,
    &'a str,
    Option<&'a Identifier>,
);

impl Manifest {
    fn admin_entries(&self) -> Vec<Entry<'_>> {
        let mut entries: Vec<Entry<'_>> = Vec::new();
        for e in &self.panels {
            entries.push(("panels", &e.name, &e.title, &e.action, Some(&e.entity_type)));
        }
        for e in &self.cards {
            entries.push(("cards", &e.name, &e.title, &e.action, None));
        }
        for e in &self.list_columns {
            entries.push((
                "list_columns",
                &e.name,
                &e.title,
                &e.action,
                Some(&e.entity_type),
            ));
        }
        for e in &self.list_actions {
            entries.push((
                "list_actions",
                &e.name,
                &e.title,
                &e.action,
                Some(&e.entity_type),
            ));
        }
        entries
    }

    pub(crate) fn validate_admin(&self, errors: &mut ValidationErrors) {
        let mut seen = BTreeSet::new();
        for (section, name, title, action, entity_type) in self.admin_entries() {
            if !is_name(name) {
                refuse(errors, section, name, "not a name");
            }
            if !seen.insert((section, name)) {
                errors.add(section, msg!("plugin-declared-twice", name = name));
            }
            text(errors, section, title, 200, true);
            // Another package calling it would pass for the host, and for its visitor.
            let own = self.action(action).is_some_and(
                |action| matches!(&action.callers, Callers::These(callers) if callers.is_empty()),
            );
            if !own {
                let why = "`action` is not one of `[[actions]]` without `callers`";
                refuse(errors, section, name, why);
            }
            if let Some(entity_type) = entity_type {
                let read = Capability::EntityRead(entity_type.clone());
                self.needs(errors, section, true, &read);
            }
        }
        for panel in &self.panels {
            if !panel.subtypes.iter().all(|subtype| is_name(subtype)) {
                refuse(errors, "panels", &panel.name, "a subtype is not a name");
            }
        }
        for card in &self.cards {
            let declared = self.permissions.iter().any(|own| own.id == card.permission);
            if !declared {
                let why = "`permission` is not one the plugin declares";
                refuse(errors, "cards", &card.name, why);
            }
            if !(1..=1_440).contains(&card.cache_minutes) {
                refuse(errors, "cards", &card.name, "`cache_minutes` is 1 to 1440");
            }
        }
        for action in &self.list_actions {
            text(
                errors,
                "list_actions",
                action.confirm.as_deref().unwrap_or_default(),
                300,
                false,
            );
        }
        count(errors, "panels", self.panels.len());
        count(errors, "cards", self.cards.len());
        count(errors, "list_columns", self.list_columns.len());
        count(errors, "list_actions", self.list_actions.len());
    }

    pub(crate) fn admin_declarations(&self, out: &mut Vec<Text>) {
        for (section, _, title, _, entity_type) in self.admin_entries() {
            out.push(
                msg!(
                    "plugin-declares-admin",
                    section = section,
                    title = title,
                    entity_type = entity_type.map(Identifier::as_str).unwrap_or_default()
                )
                .into(),
            );
        }
    }

    pub(crate) fn admin_since(&self, old: &Self, changes: &mut Vec<String>) {
        let known = old.admin_entries();
        for entry in self.admin_entries() {
            if !known.contains(&entry) {
                changes.push(format!("{} `{}`", entry.0, entry.1));
            }
        }
    }
}

/// An answer the host cannot use is the plugin's mistake.
fn unusable(id: &Identifier, error: ServiceError) -> Error {
    Error::plugin(format!(
        "plugin `{id}` gave an unusable answer: {}",
        error.message
    ))
}

/// The entry of that name in one section of the manifest.
fn entry<T>(entries: &[T], of: impl Fn(&T) -> bool) -> Result<&T> {
    entries
        .iter()
        .find(|entry| of(entry))
        .ok_or_else(|| Error::not_found("a part of the administration"))
}

impl PluginManager {
    /// Have the plugin's own `action` answer the host. `changes`: whether the person asked for
    /// something to be done, rather than for a page.
    async fn ask<T: DeserializeOwned>(
        &self,
        id: &Identifier,
        action: &str,
        feature: HostFeature,
        input: &impl Serialize,
        scope: RequestScope,
        changes: bool,
    ) -> Result<T> {
        let payload: Value = serde_json::to_value(input).map_err(Error::internal)?;
        let answer = self
            .run_action(NestedCall {
                callee: id.clone(),
                name: action.to_owned(),
                call: ActionCall {
                    from: CallFrom::Host { feature },
                    payload,
                },
                chain: Vec::new(),
                entity_hook: false,
                class: None,
                scope: Some(Arc::new(RequestScope {
                    admin: true,
                    changes: changes && scope.changes,
                    ..scope
                })),
                // The plugin's own limit is shorter.
                deadline: Instant::now() + std::time::Duration::from_secs(60),
            })
            .await?;
        serde_json::from_value(answer)
            .map_err(|error| unusable(id, ServiceError::invalid(error.to_string())))
    }

    /// The manifest of the running plugin, if it may still read `entity_type`.
    fn admin_manifest(&self, id: &Identifier, entity_type: Option<&str>) -> Result<Arc<Manifest>> {
        let (manifest, granted) = self.running(id)?;
        if let Some(entity_type) = entity_type {
            let entity_type = Identifier::new(entity_type)?;
            if corlith_core::is_closed_entity_type(entity_type.as_str())
                || !granted.contains(&Capability::EntityRead(entity_type.clone()))
            {
                return Err(Error::access_denied(format!(
                    "requires `entity:read:{entity_type}`"
                )));
            }
        }
        Ok(manifest)
    }

    fn document(&self, manifest: &Manifest, document: &UiDocument) -> Result<()> {
        document
            .validate(&manifest.mount())
            .map_err(|_| Error::plugin("the document has mistakes"))?;
        manifest.check_slots(document)
    }

    /// The panel `input.panel` for the draft in `input`, which holds only the fields the
    /// person of `scope` may see. The caller has checked that they may edit the item.
    pub async fn draw_panel(
        &self,
        id: &Identifier,
        input: &PanelInput,
        scope: RequestScope,
    ) -> Result<PanelAnswer> {
        let manifest = self.admin_manifest(id, Some(&input.entity_type))?;
        let panel = entry(&manifest.panels, |panel| {
            panel.name == input.panel
                && panel.entity_type.as_str() == input.entity_type
                && (panel.subtypes.is_empty() || panel.subtypes.contains(&input.subtype))
        })?;
        let answer: PanelAnswer = self
            .ask(id, &panel.action, HostFeature::Panel, input, scope, false)
            .await?;
        answer
            .check(input, &manifest.mount())
            .map_err(|error| unusable(id, error))?;
        self.document(&manifest, &answer.document)?;
        Ok(answer)
    }

    /// The card `input.card`. The caller has checked its `permission` and keeps the answer for
    /// `cache_minutes`, so it is drawn for nobody in particular.
    pub async fn draw_card(&self, id: &Identifier, input: &CardInput) -> Result<UiDocument> {
        let manifest = self.admin_manifest(id, None)?;
        let card = entry(&manifest.cards, |card| card.name == input.card)?;
        let nobody = RequestScope::default();
        let document: UiDocument = self
            .ask(id, &card.action, HostFeature::Card, input, nobody, false)
            .await?;
        self.document(&manifest, &document)?;
        Ok(document)
    }

    /// The cells of one page of the content list, whose items the person of `scope` may see.
    pub async fn list_column(
        &self,
        id: &Identifier,
        input: &ColumnInput,
        scope: RequestScope,
    ) -> Result<ColumnAnswer> {
        check_chosen(&input.ids).map_err(Error::from)?;
        let manifest = self.admin_manifest(id, Some(&input.entity_type))?;
        let column = entry(&manifest.list_columns, |column| {
            column.name == input.column && column.entity_type.as_str() == input.entity_type
        })?;
        let feature = HostFeature::ListColumn;
        let answer: ColumnAnswer = self
            .ask(id, &column.action, feature, input, scope, false)
            .await?;
        answer.check(input).map_err(|error| unusable(id, error))?;
        Ok(answer)
    }

    /// Do `input.action` with the chosen items. The caller has checked, item by item, that the
    /// person of `scope` may edit it, and the CSRF token of their request.
    pub async fn list_action(
        &self,
        id: &Identifier,
        input: &ListActionInput,
        scope: RequestScope,
    ) -> Result<ListActionAnswer> {
        check_chosen(&input.ids).map_err(Error::from)?;
        if !scope.changes || scope.account.is_none() {
            return Err(Error::access_denied(
                "a person does this, with a request that changes something",
            ));
        }
        let manifest = self.admin_manifest(id, Some(&input.entity_type))?;
        let action = entry(&manifest.list_actions, |action| {
            action.name == input.action
                && action.entity_type.as_str() == input.entity_type
                && (action.bulk || input.ids.len() == 1)
        })?;
        let feature = HostFeature::ListAction;
        let answer: ListActionAnswer = self
            .ask(id, &action.action, feature, input, scope, true)
            .await?;
        answer.check(input).map_err(|error| unusable(id, error))?;
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"
        id = "seo"
        name = "SEO"
        version = "1.0.0"
        api_version = "0.3"
        capabilities = ["entity:read:content"]

        [[permissions]]
        id = "plugin.seo.view"
        title = "View"

        [[actions]]
        name = "draw"

        [[actions]]
        name = "open"
        callers = "any"

        [[panels]]
        name = "check"
        title = "Search result"
        entity_type = "content"
        action = "draw"

        [[cards]]
        name = "scores"
        title = "Scores"
        permission = "plugin.seo.view"
        action = "draw"

        [[list_columns]]
        name = "score"
        title = "Score"
        entity_type = "content"
        action = "draw"

        [[list_actions]]
        name = "recheck"
        title = "Check again"
        entity_type = "content"
        action = "draw"
        bulk = true
    "#;

    #[test]
    fn parts_of_the_administration_are_checked_shown_and_reviewed_again() {
        let parse = |toml: &str| Manifest::parse(toml.as_bytes());
        let manifest = parse(BASE).expect("valid");
        let said: Vec<String> = manifest
            .declarations()
            .iter()
            .map(ToString::to_string)
            .collect();
        for needle in ["Search result", "Scores", "Score", "Check again"] {
            assert!(
                said.iter().any(|line| line.contains(needle)),
                "{needle} not in {said:?}"
            );
        }
        for (from, to, why) in [
            ("[\"entity:read:content\"]", "[]", "entity:read:content"),
            (
                "entity_type = \"content\"",
                "entity_type = \"comment\"",
                "entity:read:comment",
            ),
            ("name = \"check\"", "name = \"Check!\"", "not a name"),
            ("action = \"draw\"", "action = \"open\"", "callers"),
            ("action = \"draw\"", "action = \"other\"", "callers"),
            (
                "permission = \"plugin.seo.view\"",
                "permission = \"content.view\"",
                "permission",
            ),
            (
                "permission = \"plugin.seo.view\"",
                "permission = \"plugin.seo.view\"\n        cache_minutes = 0",
                "cache_minutes",
            ),
            ("bulk = true", "confirm = \"a\\nb\"", "control"),
        ] {
            assert!(BASE.contains(from), "{from}");
            let error = parse(&BASE.replacen(from, to, 1))
                .expect_err(to)
                .to_string();
            assert!(error.contains(why), "{error:?} lacks {why:?}");
        }
        assert!(manifest.declared_since(&manifest).is_empty());
        let mut old = manifest.clone();
        old.panels.clear();
        old.cards[0].title = "Other".into();
        assert_eq!(
            manifest.declared_since(&old),
            ["panels `check`", "cards `scores`"]
        );
    }

    #[test]
    fn appearance_settings_hold_only_their_own_values() {
        use crate::manifest::{ConfigField, ConfigType};
        use serde_json::json;
        let accepts = |kind: ConfigType, value: &str| {
            let field = json!({ "type": kind, "title": "x" });
            let field: ConfigField = serde_json::from_value(field).expect("a field");
            field.accepts(&json!(value))
        };
        for (kind, good, bad) in [
            (ConfigType::Colour, "#00ff7a", "red;background:url(//x)"),
            (ConfigType::Size, "large", "100vw"),
            (ConfigType::Position, "bottom_right", "fixed"),
            (
                ConfigType::Look,
                "colours=accent;corners=round",
                "corners=4px",
            ),
            (ConfigType::Icon, "arrow_right", "<svg>"),
            (ConfigType::RichText, "Some **words**\nand more", "a\u{0}b"),
            (ConfigType::Account, "7", "7\n8"),
        ] {
            assert!(accepts(kind, good), "{kind:?}");
            assert!(!accepts(kind, bad), "{kind:?}: {bad}");
        }
    }
}
