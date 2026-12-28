//! Listings: the admin pages (`Admin/Listings/*`, `listings.administer`), the public listing
//! page (`Site/Listing`) and its feed. Everything a listing selects and shows is decided by
//! `corlith_kernel::listings`; this module only maps it to pages.
//!
//! The public page is reached at the listing's own path through the router's fallback, which
//! re-dispatches to `/listing/<name>[/<value>]`; a direct visit of that internal address
//! answers with a 301 to the page's path. Anonymous visitors' pages are cached like every
//! public page (keyed by the path, the canonical form of what the visitor chose and the
//! language; signed-in visitors are rendered fresh).

use axum::Json;
use axum::extract::{Path, Query, RawQuery, State};
use axum::response::Response;
use corlith_core::{Error, Identifier, msg};
use corlith_entity::{FieldDefinition, FieldKind};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::display::Kind;
use corlith_kernel::listings::{self, LISTED_TYPES, LISTINGS_ADMINISTER, Request, Row, Via};
use corlith_kernel::pages::{CacheMetadata, Context, PageRequest, Tag};
use corlith_kernel::paths::{self, LayoutPage};
use corlith_kernel::{AppContext, LargeInput, Principal, SITE_CONFIG};
use corlith_listing::{AddressParameter, Listing, VisitorInput};
use serde_json::{Map, Value, json};

use crate::presented::{fields_by_id, finish, trees_of};
use crate::support::{admin, done, parse_id, parse_name};

/// The listings page.
pub const INDEX: &str = "/admin/listings";

// ---------------------------------------------------------------------------------------
// Admin pages
// ---------------------------------------------------------------------------------------

/// `Admin/Listings/Index`: every listing.
pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, LISTINGS_ADMINISTER)?;
    let rows: Vec<Row> = listings::stored(&ctx)
        .await?
        .iter()
        .map(Row::from)
        .collect();
    inertia
        .render(
            "Admin/Listings/Index",
            Props::new()
                .value("listings", rows)
                .value("max_listings", corlith_listing::MAX_LISTINGS),
        )
        .await
}

/// What the form offers: the entity types and their subtypes with every field's kind (which
/// conditions and sorts it takes), the presentations, the languages and the bounds.
async fn options(ctx: &AppContext) -> corlith_core::Result<Value> {
    let mut types = Vec::new();
    for entity_type in LISTED_TYPES {
        let name = Identifier::new(entity_type)?;
        let mut subtypes = Vec::new();
        for subtype in ctx.subtypes.list(&name).await? {
            let fields: Vec<Value> = subtype
                .fields
                .iter()
                .map(|field| {
                    let kind = FieldKind::of(field.field_type.as_str());
                    let mut operators: Vec<&str> = kind.operators().to_vec();
                    if kind == FieldKind::DateTime {
                        operators.extend(["within_days", "upcoming"]);
                    }
                    json!({
                        "name": field.name,
                        "label": field.label,
                        "field_type": field.field_type,
                        "kind": kind_name(kind),
                        "operators": operators,
                        "sortable": kind.sortable(),
                        "terms": corlith_listing::compile::references_terms(field),
                        "groupable": corlith_listing::groups::can_group(field),
                        "multiple": field.cardinality.is_multiple(),
                        "target": target(field),
                    })
                })
                .collect();
            let presentations: Vec<String> = ctx
                .display
                .names(Kind::Presentation, &subtype)
                .await?
                .into_iter()
                .map(|(name, _)| name)
                .collect();
            subtypes.push(json!({
                "name": subtype.name,
                "label": subtype.label,
                "fields": fields,
                "presentations": presentations,
            }));
        }
        types.push(json!({
            "name": entity_type,
            "label": if entity_type == corlith_kernel::CONTENT { "Content" } else { "Terms" },
            "subtypes": subtypes,
        }));
    }
    let languages: Vec<Value> = ctx
        .languages
        .settings()
        .await?
        .languages
        .into_iter()
        .map(|language| json!({ "code": language.code, "name": language.name }))
        .collect();
    Ok(json!({
        "entity_types": types,
        "languages": languages,
        "properties": [
            { "name": "title", "operators": ["contains"] },
            { "name": "published", "operators": ["eq", "ne"] },
            { "name": "author", "operators": ["eq", "in"] },
            { "name": "created", "operators": ["gt", "gte", "lt", "lte", "within_days"] },
            { "name": "updated", "operators": ["gt", "gte", "lt", "lte", "within_days"] },
            { "name": "language", "operators": ["eq", "in"] },
        ],
        "limits": {
            "max_subtypes": corlith_listing::MAX_SUBTYPES,
            "max_criteria": corlith_listing::MAX_CRITERIA,
            "max_depth": corlith_listing::MAX_DEPTH,
            "max_sorts": corlith_listing::MAX_SORTS,
            "max_page_size": corlith_listing::MAX_PAGE_SIZE,
            "max_visitor_filters": corlith_listing::MAX_VISITOR_FILTERS,
            "max_visitor_sorts": corlith_listing::MAX_VISITOR_SORTS,
            "max_shown_fields": corlith_listing::MAX_SHOWN_FIELDS,
            "max_within_days": corlith_listing::MAX_WITHIN_DAYS,
            "max_followed": corlith_listing::MAX_FOLLOWED,
            "max_totals": corlith_listing::groups::MAX_TOTALS,
            "max_groups": corlith_listing::groups::MAX_SHOWN_GROUPS,
        },
    }))
}

/// Where a listing may look through reference field `field`: the type of the items it names and
/// their subtypes (none named: every one); `null` for any other field.
fn target(field: &FieldDefinition) -> Value {
    let settings = &field.settings;
    match settings.get("target_type").and_then(Value::as_str) {
        Some(entity_type)
            if FieldKind::of(field.field_type.as_str()) == FieldKind::Reference
                && LISTED_TYPES.contains(&entity_type) =>
        {
            let subtypes = settings.get("target_subtypes").cloned();
            json!({
                "entity_type": entity_type,
                "subtypes": subtypes.unwrap_or_else(|| json!([])),
            })
        }
        _ => Value::Null,
    }
}

fn kind_name(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::Text => "text",
        FieldKind::Number { integer: true } => "integer",
        FieldKind::Number { integer: false } => "number",
        FieldKind::Boolean => "boolean",
        FieldKind::DateTime => "datetime",
        FieldKind::Reference => "reference",
        FieldKind::Opaque => "opaque",
    }
}

async fn form(
    ctx: &AppContext,
    inertia: Inertia,
    listing: Option<Listing>,
) -> Result<Response, HttpError> {
    inertia
        .render(
            "Admin/Listings/Form",
            Props::new()
                .value("listing", listing)
                .value("options", options(ctx).await?),
        )
        .await
}

/// `Admin/Listings/Form` for a new listing.
pub async fn create_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, LISTINGS_ADMINISTER)?;
    form(&ctx, inertia, None).await
}

/// `Admin/Listings/Form` for listing `name`.
pub async fn edit_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, LISTINGS_ADMINISTER)?;
    let listing = listings::get(&ctx, parse_name(&name)?.as_str()).await?;
    form(&ctx, inertia, Some(listing)).await
}

/// `POST /admin/listings` with a listing: a new one.
pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    admin(&principal, LISTINGS_ADMINISTER)?;
    let listing: Listing = input.parse()?;
    let saved = listings::save(&ctx, &principal.actor(), listing, true).await?;
    done(
        &inertia,
        &session,
        msg!("admin-listings-created", label = saved.label),
        &format!("{INDEX}/{}", saved.name),
    )
    .await
}

/// `PUT /admin/listings/{name}` with the listing (its name cannot change).
pub async fn update(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    admin(&principal, LISTINGS_ADMINISTER)?;
    let name = parse_name(&name)?;
    let listing: Listing = input.parse()?;
    if listing.name != name {
        return Err(Error::invalid("name", msg!("admin-cannot-be-changed")).into());
    }
    let saved = listings::save(&ctx, &principal.actor(), listing, false).await?;
    done(
        &inertia,
        &session,
        msg!("admin-listings-saved", label = saved.label),
        &format!("{INDEX}/{}", saved.name),
    )
    .await
}

/// `DELETE /admin/listings/{name}`.
pub async fn delete(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, LISTINGS_ADMINISTER)?;
    let name = parse_name(&name)?;
    listings::delete(&ctx, &principal.actor(), name.as_str()).await?;
    done(&inertia, &session, msg!("admin-listings-deleted"), INDEX).await
}

/// `POST /admin/listings/preview` with a listing (saved or not): its first page as the editing
/// account would see it — every item through the same view decision and field access as on
/// the page — or the problems that keep it from running. Answers JSON.
pub async fn preview(
    State(ctx): State<AppContext>,
    principal: Principal,
    input: LargeInput,
) -> Result<Json<Value>, HttpError> {
    admin(&principal, LISTINGS_ADMINISTER)?;
    let listing: Listing = input.parse()?;
    // The definition's own problems and those against its subtypes (not its page path: a
    // preview shows results).
    let mut problems = listing.problems();
    if LISTED_TYPES.contains(&listing.entity_type.as_str()) {
        let subtypes = listings::looked_at(&ctx, &listing).await?;
        problems = listing.problems_against(&subtypes);
    } else {
        problems.add("entity_type", msg!("admin-listings-type-not-covered"));
    }
    if !problems.is_empty() {
        let first: Map<String, Value> = problems
            .iter()
            .filter_map(|(key, messages)| {
                Some((key.to_owned(), Value::String(messages.first()?.current())))
            })
            .collect();
        return Ok(Json(
            json!({ "problems": first, "unavailable": null, "results": null, "groups": null }),
        ));
    }
    let prepared = listings::prepare(&ctx, &listing).await?;
    if let Some(why) = &prepared.unavailable {
        return Ok(Json(
            json!({ "problems": {}, "unavailable": why, "results": null, "groups": null }),
        ));
    }
    let input = VisitorInput::default();
    let request = Request {
        input: &input,
        parameter: None,
        limit: None,
        language: None,
        after: None,
    };
    let groups = listings::grouped(&ctx, &principal, &prepared, &request).await?;
    let results = listings::run(&ctx, &principal, &prepared, &request).await?;
    let ids: Vec<uuid::Uuid> = results.items.iter().map(|item| item.id).collect();
    let (code, languages) = corlith_kernel::language::translation::now(&ctx).await?;
    let described = listings::describe(&ctx, &prepared, &code, &languages).await;
    let hrefs =
        listings::addresses(&ctx, &principal, listing.entity_type.as_str(), &ids, &code).await?;
    let items: Vec<Value> = results
        .items
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "title": item.title,
                "subtype": item.subtype,
                "published": item.status,
                "language": item.language,
                "created_at": item.created_at,
                "href": hrefs.get(&item.id.hyphenated().to_string()),
            })
        })
        .collect();
    Ok(Json(json!({
        "problems": {},
        "unavailable": null,
        "results": {
            "items": items,
            "total": results.total,
            "more": results.more,
            "checked": prepared.checked,
            // Not every item its references may lead to was looked at.
            "partial": !results.reached,
            "groups": groups,
        },
        "groups": described["groups"],
    })))
}

// ---------------------------------------------------------------------------------------
// The public page and its feed
// ---------------------------------------------------------------------------------------

/// `Site/Listing` without the address parameter.
pub async fn page(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(name): Path<String>,
    Query(query): Query<Vec<(String, String)>>,
    RawQuery(raw): RawQuery,
    via: Via,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    // A listing shown as the home page is at `/`: its own page's address goes there.
    if corlith_kernel::home::listing(&ctx)
        .await?
        .is_some_and(|home| home.name.as_str() == name)
    {
        let mut location = localized(&ctx, "/").await?;
        if let Some(raw) = raw.filter(|raw| !raw.is_empty()) {
            location.push('?');
            location.push_str(&raw);
        }
        return Ok(paths::found(&location));
    }
    let shown = Shown::Page(via);
    render(&ctx, &principal, &name, None, &query, shown, inertia).await
}

/// `/` showing listing `name` (`corlith_kernel::home`).
pub(crate) async fn home(
    ctx: &AppContext,
    principal: &Principal,
    name: &str,
    query: &[(String, String)],
    inertia: Inertia,
) -> Result<Response, HttpError> {
    render(ctx, principal, name, None, query, Shown::Home, inertia).await
}

/// Where a listing's results are shown.
enum Shown {
    /// Its own page, reached this way.
    Page(Via),
    /// The home page.
    Home,
}

/// `Site/Listing` with the address parameter's value.
pub async fn page_with(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path((name, value)): Path<(String, String)>,
    Query(query): Query<Vec<(String, String)>>,
    via: Via,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let shown = Shown::Page(via);
    render(
        &ctx,
        &principal,
        &name,
        Some(&value),
        &query,
        shown,
        inertia,
    )
    .await
}

fn not_found() -> HttpError {
    Error::not_found("page").into()
}

/// The listing named in an internal address, with a page (anything else: not found).
async fn with_page(ctx: &AppContext, name: &str) -> Result<Listing, HttpError> {
    let name = parse_name(name)?;
    match listings::get(ctx, name.as_str()).await {
        Ok(listing) if listing.page.is_some() => Ok(listing),
        Ok(_) | Err(Error::NotFound(_)) => Err(not_found()),
        Err(error) => Err(error.into()),
    }
}

/// `path` with the language prefix of the request.
async fn localized(ctx: &AppContext, path: &str) -> corlith_core::Result<String> {
    let (code, languages) = corlith_kernel::language::translation::now(ctx).await?;
    Ok(languages.localized_path(&code, &corlith_paths::encode(path)))
}

async fn render(
    ctx: &AppContext,
    principal: &Principal,
    name: &str,
    value: Option<&str>,
    pairs: &[(String, String)],
    place: Shown,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let listing = with_page(ctx, name).await?;
    // The page's title and description in the request's language (configuration translation;
    // its path is never translated).
    let Some(spec) = ctx
        .config_translations
        .shown(
            &format!("{}{}", corlith_listing::DOCUMENT_PREFIX, listing.name),
            listing.clone(),
        )
        .await
        .page
    else {
        return Err(not_found());
    };
    let at_home = matches!(place, Shown::Home);
    let here = match value {
        _ if at_home => "/".to_owned(),
        Some(value) => format!("{}/{}", spec.path, value.to_lowercase()),
        None => spec.path.clone(),
    };
    // A visit of the internal address goes to the page's own address.
    if matches!(&place, Shown::Page(via) if via.0.is_none()) {
        return Ok(paths::moved_to(ctx, &localized(ctx, &here).await?).await?);
    }
    let prepared = listings::prepare(ctx, &listing).await?;
    // The address parameter: an id, and for a term one the visitor may view (anything else
    // is not found, as the term's own page would be).
    let (parameter, parameter_prop, title) = match (value, &prepared.listing.parameter) {
        (None, Some(parameter)) if parameter.required() => return Err(not_found()),
        (None, _) => (None, Value::Null, spec.title.clone()),
        (Some(_), None) => return Err(not_found()),
        (Some(raw), Some(AddressParameter::Term { .. })) => {
            let id = parse_id(raw)?;
            let term = listings::term_parameter(ctx, principal, &prepared, id)
                .await?
                .ok_or_else(not_found)?;
            (
                Some(id),
                json!({ "kind": "term", "id": id, "title": term.title }),
                format!("{}: {}", spec.title, term.title),
            )
        }
        (Some(raw), Some(AddressParameter::Author { .. })) => {
            let id = parse_id(raw)?;
            (
                Some(id),
                json!({ "kind": "author", "id": id }),
                spec.title.clone(),
            )
        }
    };
    // What the visitor chose (lenient: anything undeclared or invalid is ignored, and is in
    // neither the query nor the cache key).
    let mut input = VisitorInput::parse(&prepared.listing, &prepared.fields, pairs, false, &[])
        .unwrap_or_default();
    // What a continuation is bound to: the visitor's choices, whatever the page.
    let scope = {
        let mut first = input.clone();
        first.page = 0;
        first.canonical(&prepared.listing)
    };
    let base = Request {
        input: &input,
        parameter,
        limit: None,
        language: None,
        after: None,
    };
    let after = if prepared.checked {
        // While access hooks decide, a later page is reached only through the continuation
        // the page before it gave (fifteenth review F1); anything else is the first page.
        let token = pairs
            .iter()
            .find(|(key, _)| key == corlith_listing::AFTER_KEY)
            .map(|(_, token)| token.as_str());
        match token {
            Some(token) => {
                listings::resume(ctx, principal, &prepared, &base, &scope, token).await?
            }
            None => None,
        }
    } else {
        None
    };
    if prepared.checked {
        input.page = after.map_or(0, |after| after.page);
    } else if input.page > 0 {
        // Only a real page becomes part of the key: past the last page is the last page.
        if let Some(total) = listings::count(ctx, principal, &prepared, &base).await? {
            input.page = input
                .page
                .min(listings::last_page(total, prepared.listing.page_size));
        }
    }
    let request = PageRequest {
        page: if at_home {
            corlith_kernel::pages::CachedPage::Home
        } else {
            corlith_kernel::pages::CachedPage::Listing
        },
        path: here.clone(),
        query: input.canonical(&prepared.listing),
    };
    let rendered = ctx
        .pages
        .render(principal, &request, || async {
            let request = Request {
                input: &input,
                parameter,
                limit: None,
                language: None,
                after,
            };
            // Groups until the visitor chooses one of them, then its items.
            let groups = listings::grouped(ctx, principal, &prepared, &request).await?;
            let results = match &groups {
                Some(_) => listings::Results {
                    page_size: prepared.listing.page_size,
                    ..listings::Results::default()
                },
                None => listings::run(ctx, principal, &prepared, &request).await?,
            };
            let shown = listings::show(ctx, principal, &prepared, &results).await?;
            // While access hooks decide the next page is linked by its sealed continuation
            // (pages are numbered, but reached only one after the other).
            let next = match results.next {
                Some(next) if prepared.checked => {
                    Some(listings::seal(ctx, principal, &prepared, &request, &scope, next).await?)
                }
                _ => None,
            };
            let mut metadata = CacheMetadata::new()
                .with_max_age(ctx.pages.max_age())
                .with_context(Context::new(Context::URL_PATH)?)
                .with_context(Context::url_query())
                .merged(&shown.media.metadata());
            for tag in listings::tags(&listing, &results.items)? {
                metadata = metadata.with_tag(tag);
            }
            if at_home {
                metadata = metadata.with_tag(Tag::config(SITE_CONFIG)?);
            }
            let mut props = Map::new();
            props.insert(
                "results".to_owned(),
                json!({
                    "items": crate::view::public_entity_views(ctx, &shown.items).await?,
                    "total": results.total,
                    "page": results.page + 1,
                    "page_size": results.page_size,
                    "pages": results.pages(),
                    "more": results.more,
                    "next": next,
                    "groups": groups,
                }),
            );
            props.insert("displays".to_owned(), Value::Object(shown.trees));
            props.insert("media".to_owned(), Value::Object(shown.media.files));
            Ok((props, metadata))
        })
        .await?;
    let mut page = rendered;
    // Per response, after the cache: rendered text, the items' addresses, the layout.
    let items: Vec<Value> = page
        .props
        .get("results")
        .and_then(|results| results.get("items"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (markup, mut urls) = finish(
        ctx,
        &trees_of(page.props.get("displays")),
        &fields_by_id(&items),
    )
    .await?;
    let (code, languages) = corlith_kernel::language::translation::now(ctx).await?;
    let ids: Vec<uuid::Uuid> = items
        .iter()
        .filter_map(|item| item.get("id")?.as_str()?.parse().ok())
        .collect();
    if let Value::Object(urls) = &mut urls {
        urls.extend(
            listings::addresses(ctx, principal, listing.entity_type.as_str(), &ids, &code).await?,
        );
    }
    page.props.insert("markup".to_owned(), markup);
    page.props.insert("urls".to_owned(), urls);
    let mut described = listings::describe(ctx, &prepared, &code, &languages).await;
    // The choices and pages of a listing shown as the home page are links to `/`.
    if at_home {
        described["path"] = Value::String(languages.localized_path(&code, "/"));
    }
    page.props.insert("listing".to_owned(), described);
    page.props.insert("parameter".to_owned(), parameter_prop);
    page.props.insert(
        "chosen".to_owned(),
        json!({
            "filters": input.shown(&prepared.listing),
            "sort": input.sort_key(&prepared.listing),
        }),
    );
    let layout = paths::layout(
        ctx,
        principal,
        LayoutPage::Listing {
            path: &here,
            title: &title,
            description: &spec.description,
            noindex: spec.noindex,
        },
    )
    .await?;
    page.props.insert("layout".to_owned(), layout);
    let mut props = Props::new();
    for (key, value) in page.props {
        props = props.value(key, value);
    }
    let mut response = inertia
        .without_forms()
        .render(if at_home { "Site/Home" } else { "Site/Listing" }, props)
        .await?;
    corlith_kernel::pages::apply_policy(&mut response, &page.policy);
    Ok(response)
}

/// `GET /listing/{name}/feed` (reached at `<path>/feed`): the listing's feed, as a visitor who
/// is not signed in sees it, whoever asks.
pub async fn feed(
    State(ctx): State<AppContext>,
    Path(name): Path<String>,
    via: Via,
    language: corlith_kernel::language::RequestLanguage,
    request: axum::http::HeaderMap,
) -> Result<Response, HttpError> {
    let listing = with_page(&ctx, &name).await?;
    if via.0.is_none() {
        let Some(spec) = &listing.page else {
            return Err(not_found());
        };
        let path = format!("{}/{}", spec.path, listings::FEED_SEGMENT);
        return Ok(paths::moved_to(&ctx, &localized(&ctx, &path).await?).await?);
    }
    // Bounded by what the listing declares (a "within the last N days" criterion; thirty-first
    // review X1): the feed's max-age is no longer than its items hold.
    let (feed, bound) =
        corlith_kernel::pages::bounded(listings::feed(&ctx, listing.name.as_str())).await;
    let Some((kind, document)) = feed? else {
        return Err(not_found());
    };
    // What anonymous visitors may view, the same for everyone in a language, under the pages'
    // HTTP policy (twenty-ninth review V7), varying by the header when it chose the language.
    let mut response = ctx
        .pages
        .public_document(&request, kind, document.into_bytes(), &bound);
    language.vary(&mut response);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_have_names_the_form_understands() {
        assert_eq!(kind_name(FieldKind::Text), "text");
        assert_eq!(kind_name(FieldKind::Number { integer: true }), "integer");
        assert_eq!(kind_name(FieldKind::Number { integer: false }), "number");
        assert_eq!(kind_name(FieldKind::Boolean), "boolean");
        assert_eq!(kind_name(FieldKind::DateTime), "datetime");
        assert_eq!(kind_name(FieldKind::Reference), "reference");
        assert_eq!(kind_name(FieldKind::Opaque), "opaque");
    }
}
