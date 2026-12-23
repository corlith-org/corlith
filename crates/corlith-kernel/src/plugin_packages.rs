//! Packages asking each other for things (interface 0.3, `corlith:plugin/packages`), and the
//! pieces of one package inside the documents of another.
//!
//! [`PackagesService`] says what the broker has checked before a call arrives;
//! [`corlith_plugin::PluginManager`] finds the callee and runs it, with its own capabilities.
//! This module joins the two for the running site.
//!
//! [`slots`] draws what a document names with [`UiNode::Piece`]. Whoever shows a package's
//! document to a visitor calls it and puts each [`Slot`] where [`Slots::at`] finds it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use corlith_core::{Error, Identifier, Result};
use corlith_plugin::packages::FilterHandler;
use corlith_plugin::services::ServiceError;
use corlith_plugin::ui::{UiNode, parse_document};
use corlith_plugin::{
    Callee, NestedCall, PackagesService, PieceCache, RequestScope, ServiceResult, UiDocument,
};
use serde_json::{Map, Value, json};

use crate::context::AppContext;
use crate::host::Site;

/// Most pieces of other packages one document gets; those after them are left out.
pub const MAX_SLOTS: usize = 20;

type Settings = BTreeMap<String, Value>;

/// The service behind `package-call`, `filter-handlers` and `filter-call`.
pub(crate) fn service(site: Site) -> Arc<dyn PackagesService> {
    Arc::new(Packages { site })
}

struct Packages {
    site: Site,
}

#[async_trait]
impl PackagesService for Packages {
    async fn callee(&self, id: &Identifier) -> ServiceResult<Option<Callee>> {
        Ok(self.site.context()?.plugins.manager().callee(id))
    }

    async fn filter_handlers(
        &self,
        owner: &Identifier,
        filter: &str,
    ) -> ServiceResult<Vec<FilterHandler>> {
        let manager = self.site.context()?.plugins.manager();
        Ok(manager.filter_handlers(owner, filter))
    }

    async fn call(&self, call: NestedCall) -> ServiceResult<Value> {
        let manager = self.site.context()?.plugins.manager();
        let (callee, name) = (call.callee.clone(), call.name.clone());
        let caller = call.chain.last().map(ToString::to_string);
        manager.run_action(call).await.map_err(|error| match error {
            // What the callee answered on purpose is for its caller. How it broke is not.
            Error::NotFound(_)
            | Error::Conflict(_)
            | Error::Validation(_)
            | Error::AccessDenied(_) => ServiceError::from(error),
            error => {
                tracing::warn!(%error, %callee, name, caller, "a package did not answer another");
                ServiceError::unavailable(format!("`{callee}` did not answer"))
            }
        })
    }
}

/// A piece of another package, drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub package: Identifier,
    pub piece: String,
    /// The settings as the document gave them.
    pub settings: Settings,
    /// Without the pieces inside it. Its links and forms are `package`'s, so it is prepared
    /// for the page as one of that package.
    pub document: UiDocument,
    /// Whether it may be kept with the page around it.
    pub cache: PieceCache,
}

/// The pieces of other packages in one document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Slots(pub Vec<Slot>);

impl Slots {
    /// What to show for this node; `None`: nothing.
    pub fn at(&self, package: &str, piece: &str, settings: &Settings) -> Option<&Slot> {
        self.0.iter().find(|slot| {
            slot.package.as_str() == package && slot.piece == piece && &slot.settings == settings
        })
    }

    /// Whether the page showing them may be kept for others.
    pub fn cacheable(&self) -> bool {
        self.0.iter().all(|slot| slot.cache == PieceCache::Page)
    }
}

/// The page and the visitor pieces are drawn for.
#[derive(Debug, Clone, Default)]
pub struct Viewer {
    /// What a placed piece hears of the page (`kind`, `path`, `language`).
    pub page: Value,
    /// The request. Only a piece that is not cached can ask about the visitor.
    pub scope: RequestScope,
    pub roles: BTreeSet<String>,
}

/// The pieces `document` of package `owner` shows of other packages. Refused if `owner`'s
/// manifest declares no slot for one of them. A piece whose package does not run in a version
/// `owner` works with, or whose answer is refused (logged), is left out.
pub async fn slots(
    ctx: &AppContext,
    owner: &Identifier,
    document: &UiDocument,
    viewer: &Viewer,
) -> Result<Slots> {
    let mut slots = Slots::default();
    let wanted = named(document);
    if wanted.is_empty() {
        return Ok(slots);
    }
    let manager = ctx.plugins.manager();
    let manifest = manager
        .running_manifest(owner)
        .ok_or_else(|| Error::not_found("plugin"))?;
    manifest.check_slots(document)?;
    if wanted.len() > MAX_SLOTS {
        tracing::warn!(%owner, "a document shows too many pieces of other packages; some are left out");
    }
    for (package, piece, settings) in wanted.into_iter().take(MAX_SLOTS) {
        let Ok(package) = Identifier::new(package) else {
            continue;
        };
        let works = manager.callee(&package).is_some_and(|callee| {
            manifest
                .dependency(&package)
                .is_some_and(|range| range.matches(&callee.version))
        });
        if !works {
            continue;
        }
        match draw(ctx, &package, piece, settings, viewer).await {
            Ok(slot) => slots.0.push(slot),
            Err(error) => {
                tracing::warn!(%error, %owner, %package, piece, "a piece inside a document is left out");
            }
        }
    }
    Ok(slots)
}

/// The pieces `document` names, each combination with its settings once.
fn named(document: &UiDocument) -> Vec<(&str, &str, &Settings)> {
    let mut found = Vec::new();
    for node in &document.body {
        node.walk(&mut |node| {
            if let UiNode::Piece {
                package,
                piece,
                settings,
            } = node
            {
                let named = (package.as_str(), piece.as_str(), settings);
                if !found.contains(&named) {
                    found.push(named);
                }
            }
        });
    }
    found
}

async fn draw(
    ctx: &AppContext,
    package: &Identifier,
    name: &str,
    given: &Settings,
    viewer: &Viewer,
) -> Result<Slot> {
    let manager = ctx.plugins.manager();
    let manifest = manager
        .running_manifest(package)
        .ok_or_else(|| Error::not_found("plugin"))?;
    let piece = manifest
        .pieces
        .iter()
        .find(|piece| piece.name == name)
        .ok_or_else(|| Error::not_found("piece"))?;
    let known = |key: &str| {
        let mut fields = piece.settings.iter();
        fields.find(|(known, _)| known.as_str() == key)
    };
    if let Some((key, _)) = given
        .iter()
        .find(|(key, value)| !known(key).is_some_and(|(_, field)| field.accepts(value)))
    {
        return Err(Error::plugin(format!(
            "the piece takes no such value of a setting `{key}`"
        )));
    }
    let mut settings = Map::new();
    for (key, field) in &piece.settings {
        match given.get(key.as_str()).or(field.default.as_ref()) {
            Some(value) => {
                settings.insert(key.to_string(), value.clone());
            }
            None if field.required => {
                return Err(Error::plugin(format!(
                    "the piece needs its setting `{key}`"
                )));
            }
            None => {}
        }
    }
    let input = Map::from_iter([
        ("settings".to_owned(), Value::Object(settings)),
        ("page".to_owned(), viewer.page.clone()),
    ]);
    let answer = manager
        .draw_piece(package, name, input, viewer.scope.clone(), &viewer.roles)
        .await?;
    let bytes = serde_json::to_vec(&answer).map_err(Error::internal)?;
    let mount = corlith_plugin::manifest::mount_for(package);
    parse_document(&bytes, &mount)?;
    // A piece inside a piece would have to be drawn in turn, without end.
    let mut answer = answer;
    drop_pieces(&mut answer);
    let document = serde_json::from_value(answer).map_err(Error::internal)?;
    Ok(Slot {
        package: package.clone(),
        piece: name.to_owned(),
        settings: given.clone(),
        document,
        cache: piece.cache,
    })
}

/// Remove every [`UiNode::Piece`] of a checked document, wherever a list of nodes holds one.
fn drop_pieces(value: &mut Value) {
    match value {
        Value::Array(items) => {
            let piece = |item: &Value| {
                item.get("type") == Some(&json!("piece")) && item.get("package").is_some()
            };
            items.retain(|item| !piece(item));
            items.iter_mut().for_each(drop_pieces);
        }
        Value::Object(map) => map.values_mut().for_each(drop_pieces),
        _ => {}
    }
}
