//! What the pages of the site are made of, and what is wrong with them: which kinds of part are
//! used, how often and where, and the pages whose parts, files or designs are missing or cannot
//! be read. Every item is looked at as it is stored now; nothing is changed.

use std::collections::{BTreeMap, BTreeSet};

use corlith_auth::Principal;
use corlith_composition::{Composition, Design, Part};
use corlith_core::{Error, Result};
use corlith_entity::{Direction, EntityQuery, SortKey};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use super::site::{self, DESIGN_SITE_ADMINISTER};
use super::{allows_design, designed_values, serve};
use crate::context::AppContext;

/// Most pages named for one kind, and most pages with problems that are named.
pub const NAMED: usize = 50;

/// A page of the survey.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Place {
    pub entity_type: String,
    pub id: Uuid,
    pub title: String,
    pub language: String,
    pub field: String,
}

/// How a kind of part is used.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Used {
    /// Parts of the kind on all pages.
    pub parts: u64,
    /// Pages with at least one.
    pub pages: u64,
    /// The first [`NAMED`] of them.
    pub places: Vec<Place>,
}

/// What is wrong with a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Wrong {
    /// The value is no composition: visitors see nothing of it.
    Unreadable,
    /// The design was written by a newer Corlith.
    Newer,
    /// The design cannot be made into a sheet: the page is shown without it.
    NotCompiled,
    /// A picture or another file is gone.
    FileMissing,
    /// A piece whose package does not run, or no longer has it.
    PieceMissing,
    /// An item shown or linked in it is gone.
    ItemMissing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub place: Place,
    pub wrong: BTreeSet<Wrong>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Survey {
    /// Fields that were looked at.
    pub pages: u64,
    /// By kind; a piece as `<plugin>/<name>`, as the list of parts has it.
    pub kinds: BTreeMap<String, Used>,
    /// Pages with something wrong.
    pub broken: u64,
    /// The first [`NAMED`] of them.
    pub problems: Vec<Problem>,
}

/// How the list of parts, and [`site::SiteStyles::parts_off`], name the kind of `part`.
fn key(part: &Part) -> String {
    match part {
        Part::Piece { plugin, name, .. } => piece_key(plugin.as_str(), name.as_str()),
        other => other.kind().to_owned(),
    }
}

/// How a package's piece is named among the kinds.
pub fn piece_key(plugin: &str, name: &str) -> String {
    format!("{plugin}/{name}")
}

/// Look at every page that `principal`, who may change the site's styles, may see.
pub async fn survey(ctx: &AppContext, principal: &Principal) -> Result<Survey> {
    principal.require(DESIGN_SITE_ADMINISTER)?;
    look(ctx, Some(principal)).await
}

/// [`survey`] for the operator at the command line: every page, whoever may see it.
pub async fn survey_all(ctx: &AppContext) -> Result<Survey> {
    look(ctx, None).await
}

async fn look(ctx: &AppContext, principal: Option<&Principal>) -> Result<Survey> {
    let mut out = Survey::default();
    let mut known = Known::new(ctx).await?;
    for subtype in ctx.subtypes.list_all().await? {
        let designs = subtype.fields.iter().any(|field| {
            field.field_type.as_str() == corlith_composition::COMPOSITION && allows_design(field)
        });
        if !designs || corlith_core::is_closed_entity_type(subtype.entity_type.as_str()) {
            continue;
        }
        let query = EntityQuery::new(subtype.entity_type.clone())
            .subtype(subtype.name.clone())
            .every_row()
            .sort(SortKey::CreatedAt, Direction::Asc)
            .limit(corlith_entity::MAX_LIMIT);
        let mut offset = 0u64;
        loop {
            let query = query.clone().offset(offset);
            let page = match principal {
                Some(principal) => ctx.entity_access.query(principal, query).await?,
                None => ctx.entities.storage().query(&query).await?,
            };
            if page.items.is_empty() {
                break;
            }
            offset += page.items.len() as u64;
            for item in &page.items {
                for (field, value) in designed_values(&subtype, &item.fields) {
                    if !allows_design(field) {
                        continue;
                    }
                    let place = Place {
                        entity_type: item.entity_type.to_string(),
                        id: item.id,
                        title: item.title.clone(),
                        language: item.language.clone(),
                        field: field.name.to_string(),
                    };
                    known.add(&mut out, place, value).await?;
                }
            }
        }
    }
    Ok(out)
}

/// What was looked up already: a picture is on many pages.
struct Known<'a> {
    ctx: &'a AppContext,
    devices: Vec<corlith_design::Device>,
    pieces: BTreeSet<String>,
    files: BTreeMap<Uuid, bool>,
    items: BTreeMap<Uuid, bool>,
}

impl<'a> Known<'a> {
    async fn new(ctx: &'a AppContext) -> Result<Self> {
        let choices = crate::plugin_public::pieces::choices(ctx).await?;
        let pieces = choices
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|piece| {
                Some(piece_key(
                    piece["plugin"].as_str()?,
                    piece["name"].as_str()?,
                ))
            })
            .collect();
        Ok(Self {
            ctx,
            devices: site::sheet(ctx).await.devices.clone(),
            pieces,
            files: BTreeMap::new(),
            items: BTreeMap::new(),
        })
    }

    async fn has_file(&mut self, id: Uuid) -> Result<bool> {
        if let Some(there) = self.files.get(&id) {
            return Ok(*there);
        }
        let there = there(self.ctx.media.files().get(id).await)?;
        self.files.insert(id, there);
        Ok(there)
    }

    async fn has_item(&mut self, id: Uuid) -> Result<bool> {
        if let Some(there) = self.items.get(&id) {
            return Ok(*there);
        }
        let there = there(self.ctx.entities.get_raw(id).await)?;
        self.items.insert(id, there);
        Ok(there)
    }

    async fn add(&mut self, out: &mut Survey, place: Place, value: &Value) -> Result<()> {
        out.pages += 1;
        let mut wrong = BTreeSet::new();
        if let Some(composition) = Composition::from_value(value) {
            let mut counts: BTreeMap<String, u64> = BTreeMap::new();
            for (part, _) in composition.walk() {
                let key = key(part);
                if matches!(part, Part::Piece { .. }) && !self.pieces.contains(&key) {
                    wrong.insert(Wrong::PieceMissing);
                }
                *counts.entry(key).or_default() += 1;
            }
            for (kind, count) in counts {
                let used = out.kinds.entry(kind).or_default();
                used.parts += count;
                used.pages += 1;
                if used.places.len() < NAMED {
                    used.places.push(place.clone());
                }
            }
            for (file, _) in composition.files() {
                if !self.has_file(file).await? {
                    wrong.insert(Wrong::FileMissing);
                }
            }
            for (_, item) in composition.embeds() {
                if !self.has_item(item).await? {
                    wrong.insert(Wrong::ItemMissing);
                }
            }
            match &composition.design {
                Some(Design::Own(own)) if serve::compile(own, &self.devices).is_err() => {
                    wrong.insert(Wrong::NotCompiled);
                }
                Some(Design::Newer(_)) => {
                    wrong.insert(Wrong::Newer);
                }
                _ => {}
            }
        } else {
            wrong.insert(Wrong::Unreadable);
        }
        if !wrong.is_empty() {
            out.broken += 1;
            if out.problems.len() < NAMED {
                out.problems.push(Problem { place, wrong });
            }
        }
        Ok(())
    }
}

fn there<T>(found: Result<T>) -> Result<bool> {
    match found {
        Ok(_) => Ok(true),
        Err(Error::NotFound(_)) => Ok(false),
        Err(error) => Err(error),
    }
}
