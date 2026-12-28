//! **What a caller may see and change of content items**: the one module the content web API
//! (`crate::api`) and the content tools (`crate::tools`) both call, so neither front keeps a
//! copy of the rules (forty-first review, content tools: the handlers moved first, with no
//! change of behaviour). Every function answers with the framework's errors; the web API maps
//! them to its envelope.
//!
//! * [`type_visible`] and [`visible_type`]: whether a caller may read or write items of a
//!   content type at all (otherwise the type is not found).
//! * [`viewable`]: an item as the caller may view it — whatever it may not view answers exactly
//!   like something that does not exist, before any other check that could tell the two apart.
//! * [`changeable`]: an item the caller may view **and** change (not found, then refused).
//! * [`offered_fields`]: what a write may set, held to what the default entry form offers the
//!   caller, as the admin's content form is; references it could not see are kept.
//! * [`present`]: items as the caller may see them — field access applied before anything is
//!   built from them, references and a composition's embeds limited to what a reader may view, the
//!   languages it may read them in.

use std::collections::{BTreeMap, BTreeSet};

use crate::boxed::Boxed;
use corlith_api::query::Selection;
use corlith_api::shape::{self, ItemView};
use corlith_auth::Principal;
use corlith_core::{Error, Identifier, Result, ValidationErrors, msg};
use corlith_entity::{Entity, Subtype};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::access::{
    Operation as Access, SUBTYPE_ACTIONS, Target, subtype_permission, view_permission,
};
use crate::context::AppContext;
use crate::governance::STRUCTURE_ADMINISTER;
use crate::presented::{keep_references, reference_fields, referenced};

/// Who may list and read other accounts, with [`ADMIN_ACCESS`] (declared by `corlith-auth`).
const USER_VIEW: &str = "user.view";
/// What the administration interface requires (declared by the administration module).
pub(crate) const ADMIN_ACCESS: &str = "admin.access";

/// Whether the principal may list and read other accounts: what the admin's People page
/// needs (`admin.access` and `user.view`; eleventh review B4). `user.view` alone may be
/// granted to every signed-in account (author profile links), so it is not enough.
pub(crate) fn may_list_users(principal: &Principal) -> bool {
    principal.can(ADMIN_ACCESS) && principal.can(USER_VIEW)
}

/// Whether the principal may read or write items of `subtype` at all (otherwise the type is
/// not found): a view permission of the entity type, a permission of the subtype, or
/// structure administration.
pub fn type_visible(principal: &Principal, subtype: &Subtype) -> bool {
    let entity_type = subtype.entity_type.as_str();
    principal.can(&view_permission(entity_type, true))
        || principal.can(&view_permission(entity_type, false))
        || principal.can(STRUCTURE_ADMINISTER)
        || SUBTYPE_ACTIONS.iter().any(|action| {
            principal.can(&subtype_permission(
                entity_type,
                subtype.name.as_str(),
                action,
            ))
        })
}

/// The subtype `name` of `entity_type`, if the principal may see it ([`type_visible`]); not
/// found otherwise, exactly as one that does not exist.
pub async fn visible_type(
    ctx: &AppContext,
    principal: &Principal,
    entity_type: &str,
    name: &str,
) -> Result<Subtype> {
    let unknown = || Error::not_found(format!("type `{name}`"));
    let entity_type = Identifier::new(entity_type)?;
    let name = Identifier::new(name).map_err(|_| unknown())?;
    let subtype = match ctx.subtypes.get(&entity_type, &name).await {
        Ok(subtype) => subtype,
        Err(Error::NotFound(_)) => return Err(unknown()),
        Err(error) => return Err(error),
    };
    if type_visible(principal, &subtype) {
        Ok(subtype)
    } else {
        Err(unknown())
    }
}

/// Not found for everything that tells the caller nothing more than "no".
pub fn hidden(error: Error) -> Error {
    match error {
        Error::NotFound(_) | Error::AccessDenied(_) | Error::Unauthenticated => {
            Error::not_found("item")
        }
        other => other,
    }
}

/// The item `id` of `subtype` as the principal may view it (load hooks applied), or not found.
/// A translation's own id is not an item (its item's translations are a sub-resource).
pub async fn viewable(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    id: Uuid,
) -> Result<Entity> {
    let entity = ctx
        .entity_access
        .load(principal, id, Access::View)
        .await
        .map_err(hidden)?;
    if entity.entity_type != subtype.entity_type
        || entity.subtype != subtype.name
        || entity.is_translation()
    {
        return Err(Error::not_found("item"));
    }
    Ok(entity)
}

/// The item `id` as stored, after checking the principal may view it (else not found) and
/// may `operation` it (else refused: they know it exists).
pub async fn changeable(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    id: Uuid,
    operation: Access,
) -> Result<Entity> {
    viewable(ctx, principal, subtype, id).await?;
    ctx.entity_access.load(principal, id, operation).await
}

/// The fields a write may set: `submitted` held to what the default entry form offers the
/// principal for `stored` (a new item: `None`; a translation: its per-language fields only),
/// as the admin's content form is. Naming a field the form does not offer is a validation
/// error keyed `fields.<name>` (never silently dropped); a shared field named for a
/// translation says so.
///
/// An item named by a reference field that the principal may not view was not in what they read
/// ([`present`]), so it is not lost by what they write: it is put back where it was. Only a field
/// that takes one item, given another, names that one instead.
pub async fn offered_fields(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    stored: Option<&Entity>,
    named: impl Iterator<Item = &String>,
    submitted: serde_json::Map<String, Value>,
) -> Result<serde_json::Map<String, Value>> {
    let offer = ctx
        .display
        .offer(principal, subtype, stored, corlith_display::DEFAULT_FORM)
        .await?;
    let offered = offer.fields();
    let translation = stored.is_some_and(Entity::is_translation);
    let mut problems = ValidationErrors::new();
    let named: Vec<&String> = named.collect();
    for name in named.iter().copied() {
        if !offered.contains(name) {
            let shared =
                translation && subtype.field(name).is_some_and(|field| !field.per_language);
            let problem = if shared {
                msg!("kernel-api-field-shared")
            } else {
                msg!("kernel-api-field-not-offered")
            };
            problems.add(format!("fields.{name}"), problem);
        }
    }
    if !problems.is_empty() {
        return Err(Error::Validation(problems));
    }
    let mut submitted = submitted;
    if let Some(stored) = stored {
        keep_unseen(ctx, principal, subtype, stored, &named, &mut submitted).await?;
    }
    crate::display::apply_offer(&offer, submitted, stored.map(|entity| &entity.fields))
}

/// Which of `ids` name an item `principal` may view, and which one they may not: one decision for
/// all of them. An id that names nothing is in neither.
async fn sorted_out(
    ctx: &AppContext,
    principal: &Principal,
    ids: BTreeSet<Uuid>,
) -> Result<(BTreeSet<Uuid>, BTreeSet<Uuid>)> {
    /// Items read by one statement.
    const READ: usize = 500;
    let ids: Vec<Uuid> = ids.into_iter().collect();
    let mut rows = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(READ) {
        rows.extend(ctx.entities.get_many_raw(chunk).await?);
    }
    let viewable = ctx.entity_access.viewable_ids(principal, &rows).await?;
    let hidden = rows
        .iter()
        .map(|row| row.id)
        .filter(|id| !viewable.contains(id))
        .collect();
    Ok((viewable, hidden))
}

/// Take out of the reference fields of each of `of` (values of items of a content type) the items
/// `principal` may not view, as pages do ([`crate::presented`]): their ids would tell which items
/// name one, and how many (eighty-fourth review BZ4).
pub(crate) async fn withhold_references(
    ctx: &AppContext,
    principal: &Principal,
    of: &mut [(&Subtype, &mut serde_json::Map<String, Value>)],
) -> Result<()> {
    let ids: BTreeSet<Uuid> = of
        .iter()
        .flat_map(|(subtype, fields)| {
            reference_fields(ctx, subtype)
                .into_iter()
                .flat_map(|name| referenced(fields.get(name)))
        })
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let (viewable, _) = sorted_out(ctx, principal, ids).await?;
    for (subtype, fields) in of {
        keep_references(ctx, subtype, &viewable, fields);
    }
    Ok(())
}

/// Put back into `submitted` the items that the reference fields `named` of `stored` name and
/// `principal` may not view, each at its place.
async fn keep_unseen(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    stored: &Entity,
    named: &[&String],
    submitted: &mut serde_json::Map<String, Value>,
) -> Result<()> {
    let mut missing: BTreeMap<&str, Vec<(usize, Uuid)>> = BTreeMap::new();
    for name in reference_fields(ctx, subtype) {
        if !named.iter().any(|given| *given == name) {
            continue;
        }
        let given = referenced(submitted.get(name));
        let gone: Vec<(usize, Uuid)> = referenced(stored.fields.get(name))
            .into_iter()
            .enumerate()
            .filter(|(_, id)| !given.contains(id))
            .collect();
        if !gone.is_empty() {
            missing.insert(name, gone);
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let ids = missing.values().flatten().map(|(_, id)| *id).collect();
    let (_, hidden) = sorted_out(ctx, principal, ids).await?;
    for (name, gone) in missing {
        let several = matches!(stored.fields.get(name), Some(Value::Array(_)));
        for (at, id) in gone.into_iter().filter(|(_, id)| hidden.contains(id)) {
            let value = submitted.entry(name.to_owned()).or_insert(Value::Null);
            match value {
                Value::Null if several => *value = json!([id]),
                Value::Null => *value = json!(id),
                Value::Array(items) => items.insert(at.min(items.len()), json!(id)),
                // Another item, or nothing a reference can be: the write's own.
                _ => {}
            }
        }
    }
    Ok(())
}

/// The names of `owners` the principal may know: each account's username for whoever may see the
/// people list, else its byline while the site shows bylines; one not known is left out.
pub(crate) async fn owner_names(
    ctx: &AppContext,
    principal: &Principal,
    owners: &[Uuid],
) -> Result<BTreeMap<Uuid, String>> {
    if owners.is_empty() {
        return Ok(BTreeMap::new());
    }
    Ok(if may_list_users(principal) {
        ctx.users
            .summaries(owners)
            .await?
            .into_iter()
            .map(|(id, summary)| (id, summary.username))
            .collect()
    } else {
        crate::cards::bylines(ctx, owners)
            .await?
            .into_iter()
            .map(|(id, byline)| (id, byline.name))
            .collect()
    })
}

/// `items` (as shown to the principal) presented, with whether each is editable (decided
/// on the stored entity, hooks included); and the items with only the fields the principal
/// may see, which everything else in an answer is built from (`expand` included: eleventh
/// review B2).
///
/// Boxed ([`corlith_core::boxed`]).
pub fn present<'a>(
    ctx: &'a AppContext,
    principal: &'a Principal,
    subtypes: &'a BTreeMap<(String, String), Subtype>,
    items: &'a [Entity],
    select: Option<&'a Selection>,
) -> Boxed<'a, Result<(Vec<Value>, Vec<Entity>)>> {
    Box::pin(present_now(ctx, principal, subtypes, items, select))
}

async fn present_now(
    ctx: &AppContext,
    principal: &Principal,
    subtypes: &BTreeMap<(String, String), Subtype>,
    items: &[Entity],
    select: Option<&Selection>,
) -> Result<(Vec<Value>, Vec<Entity>)> {
    if items.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let ids: Vec<Uuid> = items.iter().map(|item| item.id).collect();
    let stored = ctx.entities.get_many_raw(&ids).await?;
    // An item's owner is named by username only to callers who may see the people list;
    // anyone else gets the author's byline (a public card's display name, while the site
    // shows bylines) or nothing: an account is never disclosed by default.
    let owners: Vec<Uuid> = items.iter().filter_map(|item| item.owner_id).collect();
    let names = owner_names(ctx, principal, &owners).await?;
    let settings = ctx.languages.settings().await?;
    // The translations the caller may view, decided once for the page (twenty-first review
    // M3: not per item and language).
    let versions = if settings.languages.len() > 1 {
        crate::language::translation::viewable_versions(ctx, principal, &stored).await?
    } else {
        BTreeMap::new()
    };
    let none = BTreeMap::new();
    let mut out = Vec::with_capacity(items.len());
    let mut shown = Vec::with_capacity(items.len());
    let mut items: Vec<(&Subtype, Entity)> = items
        .iter()
        .filter_map(|item| {
            let key = (item.entity_type.to_string(), item.subtype.to_string());
            Some((subtypes.get(&key)?, item.clone()))
        })
        .collect();
    let mut fields: Vec<(&Subtype, &mut serde_json::Map<String, Value>)> = items
        .iter_mut()
        .map(|(subtype, item)| (*subtype, &mut item.fields))
        .collect();
    withhold_references(ctx, principal, &mut fields).await?;
    for (subtype, item) in &items {
        let Some(raw) = stored.iter().find(|raw| raw.id == item.id) else {
            continue;
        };
        let editable = ctx
            .entity_access
            .allows(principal, Access::Update, &Target::entity(raw))
            .await?;
        // Hidden fields are in nothing the answer is built from (rendered text included).
        let mut item = ctx.display.restrict(principal, item, raw, subtype).await?;
        // A caller who may not edit the item reads a composition's embeds of items it may
        // view only (an editor gets the value as stored, to write it back unchanged).
        if !editable {
            crate::design::render::withhold(
                &ctx.entities,
                subtype,
                raw.item_id(),
                &mut item.fields,
            )
            .await?;
            crate::composition::viewable_embeds(ctx, principal, subtype, &mut item.fields).await?;
        }
        let item = &item;
        let rendered = ctx.text.rendered_fields(subtype, &item.fields).await?;
        let owner = item
            .owner_id
            .and_then(|id| names.get(&id))
            .map(String::as_str);
        let mut value = shape::item(
            item,
            &ItemView {
                subtype,
                owner,
                editable,
                rendered: &rendered,
                select,
            },
        );
        languages_of(
            &settings,
            raw,
            versions.get(&raw.id).unwrap_or(&none),
            item,
            &mut value,
        );
        out.push(value);
        shown.push(item.clone());
    }
    Ok((out, shown))
}

/// What `value` (item `shown`, the version of `stored` shown to the principal) says of its
/// languages: the `language` of the version shown, the `languages` the principal may read the
/// item in (its own and, of `versions` — its translations the principal may view, by
/// language — the enabled ones), and the translation shown, if one is (its revision; the
/// item's `revision` stays the original's, what `If-Match` of the item names).
fn languages_of(
    settings: &crate::language::LanguageSettings,
    stored: &Entity,
    versions: &BTreeMap<String, Entity>,
    shown: &Entity,
    value: &mut Value,
) {
    let own = crate::language::translation::original_language(stored, settings);
    let mut languages = vec![own.clone()];
    languages.extend(
        versions
            .keys()
            .filter(|code| {
                settings
                    .language(code)
                    .is_some_and(|language| language.enabled)
            })
            .cloned(),
    );
    let translated = shown.language != stored.language && shown.language != own;
    let Value::Object(map) = value else {
        return;
    };
    map.insert(
        "language".to_owned(),
        json!(if translated { &shown.language } else { &own }),
    );
    map.insert("languages".to_owned(), json!(languages));
    if translated {
        map.insert("revision".to_owned(), json!(stored.revision_id));
        map.insert(
            "translation".to_owned(),
            json!({ "language": shown.language, "revision": shown.revision_id }),
        );
    } else {
        map.insert("translation".to_owned(), Value::Null);
    }
}

/// `subtype` alone, keyed as [`present`] reads its subtypes.
pub fn one_subtype(subtype: &Subtype) -> BTreeMap<(String, String), Subtype> {
    BTreeMap::from([(
        (subtype.entity_type.to_string(), subtype.name.to_string()),
        subtype.clone(),
    )])
}

// ---------------------------------------------------------------------------------------
// What a write would save (the content tools' plan and commit, one function each)
// ---------------------------------------------------------------------------------------

/// The most bytes one field's value may take in a write, as JSON (forty-first review, content
/// tools: inputs are capped).
pub const MAX_FIELD_BYTES: usize = 256 * 1024;
/// The most values one field may be given in a write.
pub const MAX_FIELD_VALUES: usize = 500;

/// Refuse a value over the caps (keyed `fields.<name>`): [`MAX_FIELD_BYTES`] as JSON, and for a
/// list [`MAX_FIELD_VALUES`] values.
pub fn capped(fields: &serde_json::Map<String, Value>) -> Result<()> {
    let mut problems = ValidationErrors::new();
    for (name, value) in fields {
        let bytes = serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len());
        let values = value.as_array().map_or(1, Vec::len);
        if bytes > MAX_FIELD_BYTES || values > MAX_FIELD_VALUES {
            problems.add(
                format!("fields.{name}"),
                msg!(
                    "kernel-items-field-too-large",
                    bytes = MAX_FIELD_BYTES,
                    values = MAX_FIELD_VALUES
                ),
            );
        }
    }
    problems.into_result()
}

/// A save a tool would make, decided as the caller (the plan) and decided again the same way
/// as the caller when it is made (the commit): never trusted from the plan alone, since the
/// type, the entry form, a format's permission or the caller's own permissions may have changed
/// between the two (forty-first review, "plan time and commit time").
#[derive(Debug, Clone)]
pub struct Save {
    pub subtype: Subtype,
    /// The item, as stored (`None`: a new item).
    pub stored: Option<Entity>,
    /// The revision the save is made against: the latest version's (the pending one of a
    /// staged item the caller may see).
    pub expected: Option<Uuid>,
    pub edit: crate::EntityEdit,
    /// What it changes: `title` and the names of the fields whose value changes (empty: the
    /// save would change nothing, and is not made).
    pub changes: Vec<String>,
}

/// Refuse what a draft save of `edit` would meet (the save's own checks, run as the caller with
/// nothing written: formats, files, references, field types), keyed as the save keys them.
async fn checked(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    stored: Option<&Entity>,
    edit: &crate::EntityEdit,
) -> Result<()> {
    ctx.entity_access
        .check_draft(principal, subtype, stored, edit.clone())
        .await?
        .into_result()
}

/// What `edit` changes of `before` (its title and fields): `title`, and `fields.<name>` for each
/// field `named` (given by the caller) whose value differs — a field not named keeps its value
/// whatever the entry form's offer writes back for it.
fn changes_of(
    title: &str,
    fields: &serde_json::Map<String, Value>,
    named: &[String],
    edit: &crate::EntityEdit,
) -> Vec<String> {
    let mut changes = Vec::new();
    if edit.title != title {
        changes.push("title".to_owned());
    }
    for name in named {
        if fields.get(name) != edit.fields.get(name) {
            changes.push(format!("fields.{name}"));
        }
    }
    changes
}

/// Refuse what a save of `fields` — values naming items that are still to be made, each under a
/// stand-in id — would meet once they are (forty-seventh review AN3): every field known and
/// offered by the entry form for `stored` (a new item: `None`), within the caps, and a value of
/// its field — its shape, how many values it takes. Whether the items exist is the one thing not
/// asked; of what type each may be is the caller's to check.
pub async fn coming(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    stored: Option<&Entity>,
    fields: serde_json::Map<String, Value>,
) -> Result<()> {
    corlith_api::input::known_fields(subtype, &fields)?;
    capped(&fields)?;
    let named: Vec<String> = fields.keys().cloned().collect();
    let offered = offered_fields(
        ctx,
        principal,
        subtype,
        stored,
        named.iter(),
        fields.clone(),
    )
    .await?;
    let mut problems = ValidationErrors::new();
    for name in &named {
        let (Some(field), Some(value)) = (subtype.field(name), offered.get(name)) else {
            continue;
        };
        for problem in corlith_entity::value_problems(field, value, ctx.subtypes.field_types()) {
            problems.add(format!("fields.{name}"), problem);
        }
    }
    problems.into_result()
}

/// A new item of `subtype` by the principal: allowed to create one, every field named known and
/// offered to it by the entry form, every value within the caps and passing the save's checks.
/// Created unpublished (in its stage set's starting stage for a staged type): publishing is a
/// change of its own.
pub async fn new_item(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    title: String,
    fields: serde_json::Map<String, Value>,
    published: bool,
) -> Result<Save> {
    ctx.entity_access
        .authorize(
            principal,
            Access::Create,
            &Target::new_entity(&subtype.entity_type, &subtype.name),
        )
        .await?;
    corlith_api::input::known_fields(subtype, &fields)?;
    capped(&fields)?;
    let named: Vec<String> = fields.keys().cloned().collect();
    let fields = offered_fields(ctx, principal, subtype, None, named.iter(), fields).await?;
    let edit = crate::EntityEdit {
        title,
        published,
        fields,
    };
    checked(ctx, principal, subtype, None, &edit).await?;
    let changes = changes_of("", &serde_json::Map::new(), &named, &edit);
    Ok(Save {
        subtype: subtype.clone(),
        stored: None,
        expected: None,
        edit,
        changes,
    })
}

/// A new translation held to what a save of it asks, as [`new_item`] holds an item: `unsaved` says
/// into which language and of which item. Who may add it is the caller's to decide.
pub(crate) async fn new_translation(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    unsaved: &Entity,
    title: String,
    fields: serde_json::Map<String, Value>,
    published: bool,
) -> Result<Save> {
    corlith_api::input::known_fields(subtype, &fields)?;
    capped(&fields)?;
    let named: Vec<String> = fields.keys().cloned().collect();
    let fields =
        offered_fields(ctx, principal, subtype, Some(unsaved), named.iter(), fields).await?;
    let edit = crate::EntityEdit {
        title,
        published,
        fields,
    };
    checked(ctx, principal, subtype, Some(unsaved), &edit).await?;
    let changes = changes_of("", &serde_json::Map::new(), &named, &edit);
    Ok(Save {
        subtype: subtype.clone(),
        stored: None,
        expected: None,
        edit,
        changes,
    })
}

/// A change of item `id` of `subtype` by the principal: it may view the item (else not found)
/// and change it (else refused); for a staged item, its latest version (the pending one, which
/// the caller must be allowed to see); `expected` — when given — must be that version's
/// revision (else a conflict), and is that revision when not; `title` and the `fields` given
/// replace the version's (`null` empties a field), every one named known, offered by the entry
/// form, within the caps and passing the save's checks. Never a change of the published state
/// (one tool, one effect).
pub async fn changed_item(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    id: Uuid,
    expected: Option<Uuid>,
    title: Option<String>,
    fields: serde_json::Map<String, Value>,
) -> Result<Save> {
    let stored = changeable(ctx, principal, subtype, id, Access::Update).await?;
    changed_version(ctx, principal, subtype, stored, expected, title, fields).await
}

/// [`changed_item`] of `stored`, an item or a translation that the principal was found to be
/// allowed to change just now.
pub(crate) async fn changed_version(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    stored: Entity,
    expected: Option<Uuid>,
    title: Option<String>,
    fields: serde_json::Map<String, Value>,
) -> Result<Save> {
    let id = stored.id;
    corlith_api::input::known_fields(subtype, &fields)?;
    capped(&fields)?;
    let base = if ctx.entity_access.stage_set_of(&stored).await?.is_some() {
        ctx.entity_access.load_latest(principal, id).await?.1
    } else {
        stored.clone()
    };
    if expected.is_some_and(|expected| expected != base.revision_id) {
        return Err(stale_revision());
    }
    let named: Vec<String> = fields.keys().cloned().collect();
    let merged = corlith_api::input::merge(&base.fields, fields);
    let fields = offered_fields(ctx, principal, subtype, Some(&base), named.iter(), merged).await?;
    let edit = crate::EntityEdit {
        title: title.unwrap_or_else(|| base.title.clone()),
        published: stored.status,
        fields,
    };
    checked(ctx, principal, subtype, Some(&base), &edit).await?;
    let changes = changes_of(&base.title, &base.fields, &named, &edit);
    Ok(Save {
        subtype: subtype.clone(),
        expected: Some(base.revision_id),
        stored: Some(stored),
        edit,
        changes,
    })
}

/// Item `id` of `subtype` published (`true`) or unpublished by the principal: it may view and
/// change it, and the type has no review stages (an item of a staged type is published or taken
/// down by a stage move, which this is not). Its title and values are kept as stored; when it
/// already is so, the save changes nothing.
pub async fn published_item(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    id: Uuid,
    published: bool,
) -> Result<Save> {
    let stored = changeable(ctx, principal, subtype, id, Access::Update).await?;
    if ctx.entity_access.stage_set_of(&stored).await?.is_some() {
        return Err(Error::invalid("published", crate::stages::needs_a_move()));
    }
    let edit = crate::EntityEdit {
        title: stored.title.clone(),
        published,
        fields: stored.fields.clone(),
    };
    let changes = if stored.status == published {
        Vec::new()
    } else {
        vec!["published".to_owned()]
    };
    Ok(Save {
        subtype: subtype.clone(),
        expected: Some(stored.revision_id),
        stored: Some(stored),
        edit,
        changes,
    })
}

/// The conflict of a change made against a revision that is no longer the item's.
pub fn stale_revision() -> Error {
    Error::conflict(corlith_core::Text::from(msg!("kernel-items-stale-revision")).current())
}

/// What a deletion refused for a reference answers: that something refers to the item, never
/// which item or field — the entity crate's message may name referrers the caller cannot see
/// (forty-third review AJ7: one rule for the web API and the tools).
pub fn masked_deletion(error: Error) -> Error {
    match error {
        Error::Conflict(_) => {
            Error::conflict(corlith_core::Text::from(msg!("kernel-api-referenced")).current())
        }
        other => other,
    }
}

/// Delete item `id` as the principal (and what a `cascade` reference removes with it), held to
/// revision `expected` of it when given (its latest version: a change made since is a conflict,
/// forty-third review AJ8), compared inside the deletion's transaction (forty-fourth review AK9);
/// a refusal for a reference names no referrer ([`masked_deletion`]).
pub async fn delete(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    expected: Option<Uuid>,
) -> Result<Entity> {
    match ctx
        .entity_access
        .delete_against(principal, id, expected)
        .await
    {
        Ok(deleted) => Ok(deleted),
        Err(error @ Error::Conflict(_)) => {
            // Which conflict it was, for the answer only: nothing was deleted either way.
            if let Some(expected) = expected
                && let Ok(stored) = ctx.entities.get_raw(id).await
                && stored.latest_revision_id() != expected
            {
                return Err(stale_revision());
            }
            Err(masked_deletion(error))
        }
        Err(error) => Err(masked_deletion(error)),
    }
}

/// [`delete`] held to the whole set `held`: what goes with the item and what loses a reference to
/// it, each at its revision. A conflict says that something changed, or that something refers to
/// the item, and never what.
pub(crate) async fn delete_set(
    ctx: &AppContext,
    principal: &Principal,
    id: Uuid,
    held: &corlith_entity::DeletionHold,
) -> Result<()> {
    match ctx.entity_access.delete_exactly(principal, id, held).await {
        Ok(_) => Ok(()),
        Err(error @ Error::Conflict(_)) => {
            // Which conflict it was, for the answer only: nothing was deleted either way.
            if let Ok(now) = ctx.entities.deletion_effects(id).await
                && corlith_entity::DeletionHold::of(&now) != *held
            {
                return Err(stale_revision());
            }
            Err(masked_deletion(error))
        }
        Err(error) => Err(error),
    }
}

/// Revision `revision` of item `id` of `subtype`, for the principal to restore: it may view and
/// change the item, the revision is the item's and one it may see, and restoring it does not
/// publish or take down the item (one tool, one effect: an item of a type without stages takes
/// its revision's published state; a staged item keeps its own). Returns the item as stored.
pub async fn revertible(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    id: Uuid,
    revision: Uuid,
) -> Result<Entity> {
    let stored = changeable(ctx, principal, subtype, id, Access::Update).await?;
    let unknown = || Error::not_found(format!("revision {revision}"));
    let restored = match ctx.entities.get_revision(revision).await {
        Ok(restored) if restored.entity_id == stored.id => restored,
        Ok(_) | Err(Error::NotFound(_)) => return Err(unknown()),
        Err(error) => return Err(error),
    };
    let revisions = ctx.entities.revisions(stored.id).await?;
    if ctx
        .entity_access
        .hidden_revisions(principal, &stored, &revisions)
        .await?
        .contains(&revision)
    {
        return Err(unknown());
    }
    let staged = ctx.entity_access.stage_set_of(&stored).await?.is_some();
    if !staged && restored.status != stored.status {
        return Err(Error::invalid(
            "revision",
            msg!("kernel-items-revert-publishes"),
        ));
    }
    Ok(stored)
}

/// What a run of deletions has done so far: what the later ones of the same run find changed by
/// it (`content.prune`, and what a preview brings).
#[derive(Debug, Default)]
pub(crate) struct Gone {
    pub removed: std::collections::BTreeSet<Uuid>,
    /// The new revision of each item the run rewrote.
    pub rewritten: BTreeMap<Uuid, Uuid>,
}

impl Gone {
    /// The set a deletion is held to, after what the run did already: what was `listed` for it,
    /// less what an earlier deletion of the run removed, each item the run rewrote at the
    /// revision that gave it.
    pub fn hold(&self, listed: &corlith_entity::DeletionHold) -> corlith_entity::DeletionHold {
        let now = |id: &Uuid, revision: Uuid| self.rewritten.get(id).copied().unwrap_or(revision);
        let left = |id: &Uuid| !self.removed.contains(id);
        corlith_entity::DeletionHold {
            removes: listed
                .removes
                .iter()
                .filter(|(id, _)| left(id))
                .map(|(id, held)| {
                    let current = now(id, held.current);
                    // A version in review is not changed by a deletion's rewriting.
                    let latest = if held.latest == held.current {
                        current
                    } else {
                        held.latest
                    };
                    (*id, corlith_entity::HeldVersions { current, latest })
                })
                .collect(),
            rewrites: listed
                .rewrites
                .iter()
                .filter(|(id, _)| left(id))
                .map(|(id, revision)| (*id, now(id, *revision)))
                .collect(),
            embeds: listed
                .embeds
                .as_ref()
                .map(|embeds| embeds.iter().filter(|id| left(id)).copied().collect()),
        }
    }
}
