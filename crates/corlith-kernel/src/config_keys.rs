//! Configuration that names content, written so that it means the same item on another site: an
//! export names an item by its stable key (`key:<type>/<key>`) where the item has one, not by the
//! id this site made for it.
//!
//! * What names content: the links of `menu.*`, the content pieces of `theme.placements`, the
//!   home page of `system.site` and the terms the criteria of `listing.*` compare with. An import accepts an id and a key alike, and stores what it is
//!   given; the key is resolved when a page is made (`crate::keys`).
//! * **An export does not tell that an item it may not show has a key**: only an item the person
//!   exporting may view is named by it. Any other stays the id the document holds.
//! * Only what leaves the site is rewritten ([`by_key`]): a preview, and whatever compares a
//!   document with the stored one, works with the values as stored.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use corlith_core::{Identifier, KeyName, Result};
use corlith_listing::FieldMap;
use corlith_paths::menu::MENU_PREFIX;
use corlith_theme::placements::PLACEMENTS_DOCUMENT;
use serde_json::Value;
use uuid::Uuid;

use crate::context::{AppContext, SITE_CONFIG};
use crate::keys::Viewer;
use crate::themes::placements::BLOCK;

/// How the home page setting names an item by its id.
const HOME_ITEM: &str = "item:";

/// The fields of listing documents, by document: which of them hold terms.
type TermFields = BTreeMap<String, FieldMap>;

/// Which fields the criteria of the listings among `documents` compare with terms, as the types they
/// list are stored: a text that looks like an id is one only there.
async fn term_fields(ctx: &AppContext, documents: &BTreeMap<String, Value>) -> Result<TermFields> {
    let mut found = TermFields::new();
    for (name, data) in documents {
        if !name.starts_with(corlith_listing::DOCUMENT_PREFIX) {
            continue;
        }
        // One that does not read is refused, or shown as it is, by whoever takes it.
        let Ok(listing) = serde_json::from_value::<corlith_listing::Listing>(data.clone()) else {
            continue;
        };
        let all = crate::listings::looked_at(ctx, &listing).await?;
        let covered: Vec<corlith_entity::Subtype> = all
            .iter()
            .filter(|subtype| {
                subtype.entity_type == listing.entity_type
                    && listing.subtypes.contains(&subtype.name)
            })
            .cloned()
            .collect();
        // One whose types no longer agree shows nothing, and names what it names as it is.
        if let Ok(fields) = FieldMap::among(&covered, &all) {
            found.insert(name.clone(), fields);
        }
    }
    Ok(found)
}

/// Hand every place of `documents` that names an item to `visit`: the text, the entity type it
/// names, and what stands before an id there.
fn each_reference(
    documents: &mut BTreeMap<String, Value>,
    terms: &TermFields,
    visit: &mut impl FnMut(&mut String, &'static str, &'static str),
) {
    fn links(
        value: Option<&mut Value>,
        visit: &mut impl FnMut(&mut String, &'static str, &'static str),
    ) {
        for link in value.and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(target) = link.get_mut("target") {
                let entity_type = match target.get("kind").and_then(Value::as_str) {
                    Some("item") => Some(crate::CONTENT),
                    Some("term") => Some(crate::terms::TERM),
                    _ => None,
                };
                if let (Some(entity_type), Some(Value::String(id))) =
                    (entity_type, target.get_mut("id"))
                {
                    visit(id, entity_type, "");
                }
            }
            links(link.get_mut("children"), visit);
        }
    }
    for (name, document) in documents {
        if name.starts_with(MENU_PREFIX) {
            links(document.get_mut("links"), visit);
        } else if let Some(fields) = terms.get(name) {
            corlith_listing::definition::each_compared(document, &mut |through, field, text| {
                let through = through.map(Identifier::new).transpose();
                let (Ok(through), Ok(field)) = (through, Identifier::new(field)) else {
                    return;
                };
                if fields
                    .definition_at(through.as_ref(), &field)
                    .is_some_and(corlith_listing::compile::references_terms)
                {
                    visit(text, crate::terms::TERM, "");
                }
            });
        } else if name == PLACEMENTS_DOCUMENT {
            let placements = document.get_mut("placements").and_then(Value::as_array_mut);
            for placement in placements.into_iter().flatten() {
                let Some(piece) = placement.get_mut("piece") else {
                    continue;
                };
                if piece.get("kind").and_then(Value::as_str) == Some("content")
                    && let Some(Value::String(item)) = piece.get_mut("item")
                {
                    visit(item, BLOCK, "");
                }
            }
        } else if name == SITE_CONFIG
            && let Some(Value::String(home)) = document.get_mut("home_page")
        {
            visit(home, crate::CONTENT, HOME_ITEM);
        }
    }
}

/// The id `text` holds after `before`, if it holds one.
fn id_in(text: &str, before: &str) -> Option<Uuid> {
    Uuid::try_parse(text.strip_prefix(before)?.trim()).ok()
}

/// Name every item of `documents` that has a key, and that `viewer` may view, by its key. One
/// statement for the keys of all of them, and none when nothing is named by an id.
pub(crate) async fn by_key(
    ctx: &AppContext,
    viewer: Viewer<'_>,
    documents: &mut BTreeMap<String, Value>,
) -> Result<()> {
    let terms = term_fields(ctx, documents).await?;
    let mut ids = BTreeSet::new();
    each_reference(documents, &terms, &mut |text, _, before| {
        ids.extend(id_in(text, before));
    });
    let mut keyed: BTreeMap<&'static str, BTreeSet<Uuid>> = BTreeMap::new();
    let names = crate::keys::names_of(&ctx.db, &ids).await?;
    each_reference(documents, &terms, &mut |text, entity_type, before| {
        if let Some(id) = id_in(text, before)
            && names.get(&id).is_some_and(|(of, _)| of == entity_type)
        {
            keyed.entry(entity_type).or_default().insert(id);
        }
    });
    let mut written: HashMap<(&'static str, Uuid), String> = HashMap::new();
    for (entity_type, ids) in keyed {
        for item in crate::keys::viewable(ctx, viewer, entity_type, &ids).await? {
            if let Some((_, name)) = names.get(&item.id) {
                written.insert((entity_type, item.id), name.to_string());
            }
        }
    }
    each_reference(documents, &terms, &mut |text, entity_type, before| {
        let name = id_in(text, before).and_then(|id| written.get(&(entity_type, id)));
        if let Some(name) = name {
            text.clone_from(name);
        }
    });
    Ok(())
}

/// The keys `documents` name that name nothing `viewer` may view, each with its document: by a key
/// no item has and by one of an item out of the viewer's sight alike.
pub(crate) async fn unresolved(
    ctx: &AppContext,
    viewer: Viewer<'_>,
    documents: &BTreeMap<String, Value>,
) -> Result<BTreeSet<(String, String)>> {
    let terms = term_fields(ctx, documents).await?;
    let mut named = BTreeSet::new();
    for (document, value) in documents {
        let mut one = BTreeMap::from([(document.clone(), value.clone())]);
        each_reference(&mut one, &terms, &mut |text, entity_type, _| {
            if let Some(name) = KeyName::parse(text.trim()) {
                named.insert((document.clone(), (entity_type, name)));
            }
        });
    }
    let names = named.iter().map(|(_, name)| name.clone()).collect();
    let seen = crate::keys::seen(ctx, viewer, &names).await?;
    Ok(named
        .into_iter()
        .filter(|(_, name)| !seen.contains_key(name))
        .map(|(document, (_, name))| (document, name.to_string()))
        .collect())
}
