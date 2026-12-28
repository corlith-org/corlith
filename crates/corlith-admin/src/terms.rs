//! `Admin/Terms/*`: term sets and their trees, the term inputs of the content form, and the
//! public term page (`Site/Term`). Terms are ordinary items (`/admin/content/term/…` edits
//! one); everything goes through the kernel's `terms` module and `EntityAccess`.

use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_core::{Error, Identifier, msg};
use corlith_display::registry::{TermAutocompleteSettings, parse as parse_settings};
use corlith_entity::Subtype;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::access::subtype_permission;
use corlith_kernel::pages::{CacheMetadata, Context, PageRequest, Tag, authority_tag};
use corlith_kernel::paths::Via;
use corlith_kernel::terms::{self, MAX_DEPTH, PAGE_SIZE, TERM, TreeEntry};
use corlith_kernel::{AppContext, Input, LargeInput, Principal};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

use crate::permissions::{ADMIN_ACCESS, STRUCTURE_ADMINISTER};
use crate::presented::{Finished, fields_by_id, finish_page, present, present_as, trees_of};
use crate::support::{Params, admin, done, offset, parse_id, parse_name};
use crate::view::{Paginated, SubtypeView};

const INDEX: &str = "/admin/terms";

fn term_type() -> corlith_core::Result<Identifier> {
    Identifier::new(TERM)
}

/// The term sets (every `term` subtype).
async fn sets(ctx: &AppContext) -> corlith_core::Result<Vec<Subtype>> {
    ctx.subtypes.list(&term_type()?).await
}

/// `Admin/Terms/Index`: the term sets, and whether the principal may add one.
pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let list: Vec<Value> = sets(&ctx)
        .await?
        .iter()
        .map(|set| {
            json!({
                "name": set.name,
                "label": set.label,
                "description": set.description,
                "hierarchical": terms::hierarchical(set),
                "can_create": principal.can(&subtype_permission(TERM, set.name.as_str(), "create")),
            })
        })
        .collect();
    inertia
        .render(
            "Admin/Terms/Index",
            Props::new()
                .value("term_sets", list)
                .value("can_administer", principal.can(STRUCTURE_ADMINISTER)),
        )
        .await
}

/// `{ name, label, description }`.
#[derive(Debug, Deserialize)]
struct SetInput {
    #[serde(default)]
    name: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    description: String,
}

/// Create a term set (a `term` subtype with the hierarchy fields), as a structure change.
pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, STRUCTURE_ADMINISTER)?;
    let input: SetInput = input.parse()?;
    let name = Identifier::new(input.name.trim())
        .map_err(|_| Error::invalid("name", msg!("admin-display-name-invalid")))?;
    let created = terms::create_set(
        &ctx,
        &principal.actor(),
        name,
        &input.label,
        &input.description,
    )
    .await
    .map_err(|error| match error {
        Error::Conflict(_) => Error::invalid("name", msg!("admin-already-in-use")),
        other => other,
    })?;
    done(
        &inertia,
        &session,
        msg!("admin-terms-set-created", label = created.label),
        &format!("{INDEX}/{}", created.name),
    )
    .await
}

/// The term set named in the path.
async fn set(ctx: &AppContext, name: &str) -> Result<Subtype, HttpError> {
    Ok(ctx.subtypes.get(&term_type()?, &parse_name(name)?).await?)
}

/// `Admin/Terms/Tree`: the terms of a set the principal may view, as a tree to rearrange.
pub async fn tree(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let set = set(&ctx, &name).await?;
    let tree = terms::tree(&ctx, &principal, &set.name).await?;
    let may = |action: &str| principal.can(&subtype_permission(TERM, set.name.as_str(), action));
    inertia
        .render(
            "Admin/Terms/Tree",
            Props::new()
                .value("term_set", SubtypeView::from(&set))
                .value("tree", tree)
                .value("hierarchical", terms::hierarchical(&set))
                .value("max_depth", MAX_DEPTH)
                .value("can_create", may("create"))
                .value("can_edit", may("edit_any") || may("edit_own")),
        )
        .await
}

/// `{ tree: [{ id, parent, position }] }`.
#[derive(Debug, Deserialize)]
struct TreeInput {
    #[serde(default)]
    tree: Vec<TreeEntry>,
}

/// Save a rearranged tree (each moved term through the principal's own access). Errors are
/// keyed `tree`.
pub async fn save_tree(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    principal.require(ADMIN_ACCESS)?;
    let set = set(&ctx, &name).await?;
    let input: TreeInput = input.parse()?;
    let moved = terms::save_tree(&ctx, &principal, &set.name, &input.tree)
        .await
        .map_err(|error| match error {
            Error::AccessDenied(message) => Error::invalid("tree", message),
            Error::Conflict(_) => Error::invalid("tree", msg!("admin-terms-tree-conflict")),
            other => other,
        })?;
    done(
        &inertia,
        &session,
        msg!("admin-terms-tree-saved", label = set.label, moved = moved),
        &format!("{INDEX}/{}", set.name),
    )
    .await
}

/// `terms` of the content form: for each field the entry form edits with a term input, the
/// set it picks from, its terms (as the principal may view them) and whether the principal
/// may add terms by typing their names.
pub async fn form_terms(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    entry_form: &Value,
) -> corlith_core::Result<Value> {
    let mut out = Map::new();
    let components = entry_form
        .get("components")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for component in components {
        let control = component.get("control").and_then(Value::as_str);
        if !matches!(control, Some("term_select" | "term_autocomplete")) {
            continue;
        }
        let Some(field) = component
            .get("field")
            .and_then(Value::as_str)
            .and_then(|name| subtype.field(name))
        else {
            continue;
        };
        let Some(set) = terms::field_set(field) else {
            out.insert(
                field.name.to_string(),
                json!({ "set": null, "tree": [], "can_create": false }),
            );
            continue;
        };
        let settings: TermAutocompleteSettings =
            parse_settings(component.get("settings").unwrap_or(&Value::Null)).unwrap_or_default();
        let tree = terms::tree(ctx, principal, &set).await?;
        let can_create = control == Some("term_autocomplete")
            && settings.create_new
            && principal.can(&subtype_permission(TERM, set.as_str(), "create"));
        out.insert(
            field.name.to_string(),
            json!({ "set": set, "tree": tree, "can_create": can_create }),
        );
    }
    Ok(Value::Object(out))
}

// ---------------------------------------------------------------------------------------
// The public term page
// ---------------------------------------------------------------------------------------

/// The start of the page `requested` falls in, at most the last page there is for this
/// visitor (counted with the same restrictions the page runs under).
async fn clamped(
    ctx: &AppContext,
    principal: &Principal,
    set: &Identifier,
    id: uuid::Uuid,
    requested: u64,
) -> corlith_core::Result<u64> {
    if requested == 0 {
        return Ok(0);
    }
    let query = terms::items_query(ctx, set, id).await?.limit(1);
    let total = ctx.entity_access.query(principal, query).await?.total;
    let size = u64::from(PAGE_SIZE);
    let last = total.saturating_sub(1) / size * size;
    Ok((requested / size * size).min(last))
}

/// `Site/Term`: a term (in its `full` presentation), the terms below it and one page of the
/// published content that references it — all as the visitor may see them, counted in the
/// query (hidden items are neither listed nor counted). Cached for anonymous visitors like
/// every public page. Reached at its alias (re-dispatched here) or at `/term/<id>`, which
/// redirects to the alias once the page showed the visitor may view the term; a translation's
/// own id redirects to its term's address in its language.
pub async fn page(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    Query(params): Query<Params>,
    via: Via,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let id = parse_id(&id)?;
    // Visibility first (a term the visitor may not view is not found, whatever its offset).
    if !terms::may_view(&ctx, &principal, id).await? {
        return Err(Error::not_found("page").into());
    }
    let stored = ctx.entities.get_raw(id).await?;
    if stored.entity_type.as_str() != TERM {
        return Err(Error::not_found("page").into());
    }
    if let Some(location) =
        corlith_kernel::language::translation::translation_page(&ctx, &principal, id).await?
    {
        return Ok(corlith_kernel::paths::moved_to(&ctx, &location).await?);
    }
    let offset = clamped(&ctx, &principal, &stored.subtype, id, offset(&params)).await?;
    let request = PageRequest {
        page: corlith_kernel::pages::CachedPage::Term,
        path: format!("/term/{}", id.hyphenated()),
        query: format!("offset={offset}"),
    };
    let page = ctx
        .pages
        .render(&principal, &request, || async {
            // The term (and the items) in the version the visitor sees in the page's language.
            let term =
                corlith_kernel::language::translation::load_shown(&ctx, &principal, id).await?;
            let set = ctx.subtypes.get(&term.entity_type, &term.subtype).await?;
            let presented = present(&ctx, &principal, &term, &set, corlith_display::FULL).await?;
            let content = Identifier::new(corlith_kernel::CONTENT)?;
            let mut metadata = CacheMetadata::new()
                .with_max_age(ctx.pages.max_age())
                .with_context(Context::new(Context::URL_PATH)?)
                .with_context(Context::url_query())
                .with_tag(authority_tag()?)
                .with_tag(Tag::entity(&term.entity_type, term.id))
                .with_tag(Tag::subtype_list(&term.entity_type, &term.subtype))
                .with_tag(Tag::entity_list(&content));
            let query = terms::items_query(&ctx, &set.name, id)
                .await?
                .limit(PAGE_SIZE)
                .offset(offset);
            // Restricted in the database to what the visitor may view: the total agrees.
            let mut listed = ctx.entity_access.query(&principal, query).await?;
            listed.items = corlith_kernel::language::translation::localize(
                &ctx,
                &principal,
                std::mem::take(&mut listed.items),
            )
            .await?;
            let mut shown = Vec::new();
            let mut displays = Map::new();
            let mut media = presented.media.clone();
            // The items as stored and their types, each read once for the page.
            let stored = crate::presented::stored(&ctx, &listed.items).await?;
            let mut subtypes: BTreeMap<Identifier, Subtype> = BTreeMap::new();
            for item in &listed.items {
                metadata = metadata.with_tag(Tag::entity(&content, item.id));
                // Deleted since the list was read.
                let Some(raw) = stored.get(&item.id) else {
                    continue;
                };
                if !subtypes.contains_key(&item.subtype) {
                    let subtype = ctx.subtypes.get(&content, &item.subtype).await?;
                    subtypes.insert(item.subtype.clone(), subtype);
                }
                let Some(subtype) = subtypes.get(&item.subtype) else {
                    continue;
                };
                let summary = corlith_kernel::design::live::among_others(present_as(
                    &ctx,
                    &principal,
                    item,
                    raw,
                    subtype,
                    corlith_display::SUMMARY,
                ))
                .await?;
                displays.insert(item.id.to_string(), to(&summary.tree)?);
                media.add(summary.media);
                shown.push(summary.entity);
            }
            metadata = metadata.merged(&media.metadata());
            let children = terms::children(&ctx, &principal, &set.name, id).await?;
            let mut props = Map::new();
            props.insert("term_set".to_owned(), to(&SubtypeView::from(&set))?);
            props.insert(
                "term".to_owned(),
                to(&crate::view::public_entity_view(&ctx, &presented.entity).await?)?,
            );
            props.insert("display".to_owned(), to(&presented.tree)?);
            props.insert("children".to_owned(), to(&children)?);
            props.insert(
                "items".to_owned(),
                to(&Paginated::from_page(
                    &listed,
                    crate::view::public_entity_views(&ctx, &shown).await?,
                ))?,
            );
            props.insert("displays".to_owned(), Value::Object(displays));
            props.insert("media".to_owned(), Value::Object(media.files));
            Ok((props, metadata))
        })
        .await?;
    // A term with an alias is at its alias (only now, once the page showed the visitor may
    // view it); the page offset is kept.
    if let Some(redirect) =
        corlith_kernel::paths::internal_redirect(&ctx, &principal, &via, TERM, id).await?
    {
        let query = if offset == 0 {
            String::new()
        } else {
            format!("offset={offset}")
        };
        return Ok(crate::support::with_query(redirect, &query));
    }
    let mut page = page;
    let mut entities: Vec<Value> = page
        .props
        .get("items")
        .and_then(|items| items.get("items"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    entities.extend(page.props.get("term").cloned());
    let listed = trees_of(page.props.get("displays"));
    let mut finished = Finished::default();
    if let Some(mut tree) = trees_of(page.props.get("display")).pop() {
        finished = finish_page(&ctx, &mut tree, &listed, &fields_by_id(&entities)).await?;
        page.props.insert("display".to_owned(), to(&tree)?);
    }
    let Finished {
        markup,
        mut urls,
        outline,
    } = finished;
    // The listed items' own addresses (aliases), and the child terms'.
    let listed: Vec<(String, uuid::Uuid)> = entities
        .iter()
        .filter_map(|entity| {
            let id = entity.get("id")?.as_str()?.parse().ok()?;
            let entity_type = entity.get("entity_type")?.as_str()?.to_owned();
            Some((entity_type, id))
        })
        .chain(children_ids(page.props.get("children")))
        .collect();
    if let Value::Object(urls) = &mut urls {
        urls.extend(corlith_kernel::display::item_urls(&ctx, &listed).await?);
    }
    page.props.insert("markup".to_owned(), markup);
    page.props.insert("urls".to_owned(), urls);
    // The term's own page: its address, menu trail, breadcrumbs and page metadata (from its
    // set's patterns) as for an item.
    let term = page.props.get("term").cloned().unwrap_or(Value::Null);
    let layout = corlith_kernel::paths::layout(
        &ctx,
        &principal,
        corlith_kernel::paths::LayoutPage::Entity {
            entity: &term,
            outline: &outline,
        },
    );
    let layout = corlith_kernel::design::live::round(page.props.get("display"), layout).await?;
    page.props.insert("layout".to_owned(), layout);
    let mut props = Props::new();
    for (key, value) in page.props {
        props = props.value(key, value);
    }
    let mut response = inertia.without_forms().render("Site/Term", props).await?;
    corlith_kernel::pages::apply_policy(&mut response, &page.policy);
    Ok(response)
}

/// The ids of the terms in a `children` prop (a forest), as `(term, id)`.
fn children_ids(value: Option<&Value>) -> Vec<(String, uuid::Uuid)> {
    let mut out = Vec::new();
    fn walk(nodes: &[Value], out: &mut Vec<(String, uuid::Uuid)>) {
        for node in nodes {
            if let Some(id) = node
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| id.parse().ok())
            {
                out.push((TERM.to_owned(), id));
            }
            if let Some(children) = node.get("children").and_then(Value::as_array) {
                walk(children, out);
            }
        }
    }
    if let Some(Value::Array(nodes)) = value {
        walk(nodes, &mut out);
    }
    out
}

/// A page prop as JSON.
fn to<T: serde::Serialize>(value: &T) -> corlith_core::Result<Value> {
    serde_json::to_value(value)
        .map_err(|error| corlith_core::Error::internal(format!("page props: {error}")))
}
