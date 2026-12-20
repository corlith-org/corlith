//! The operations of the web API. Each reads and writes through the services the admin
//! interface uses: [`crate::EntityAccess`] for every item (views restricted in the database,
//! the deny-wins access hooks, the save pipeline and its hooks), the authority gate for
//! tokens, the text service for formatted text, the media service's access check for files
//! and the paths service for menus and aliases.
//!
//! **Fields.** Only the fields the display layer's field access lets the caller see are shown
//! (`DisplayService::visible_fields`, decided on the stored item, hide wins), for items,
//! expanded items and revisions alike; while a content type has field access handlers, its
//! fields cannot be filtered or sorted on (which items match would reveal hidden values).
//! Writes are held to what the content type's default entry form offers the caller
//! (`DisplayService::offer`, `apply_offer`), as the admin's content form is: a field the form
//! does not offer cannot be set.
//!
//! **Existence.** Whatever a caller may not view answers exactly like something that does
//! not exist (`not_found`), before any other check that could tell the two apart: an update,
//! delete or revision read first asks whether the caller may *view* the item, and only then
//! whether they may change it (403 for an item they can see but not change).
//!
//! **Languages.** Every item is shown in the request's language ([`super::language`]) through
//! `crate::language::translation` (`localize`: its translation into that language when the
//! caller may view it — and so the item — else the language's fallbacks, else the item's
//! original; values completed and cut by one field access decision), and says its `language`
//! and the `languages` the caller may read it in. A translation's own id is not an item: it is
//! read and written as a sub-resource of its item ([`super::translations`]).

use std::collections::{BTreeMap, BTreeSet};

use axum::body::{Body, Bytes};
use axum::extract::{FromRequestParts, Path, Query, Request};
use axum::http::header::{CONTENT_LANGUAGE, CONTENT_TYPE, ETAG, IF_MATCH, LOCATION};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use corlith_api::input::{ItemChanges, MoveBody, NewItem, known_fields, merge};
use corlith_api::operations::{Operation, OperationId};
use corlith_api::query::{ListRequest, Selection};
use corlith_api::shape::{self, ItemView};
use corlith_api::{ApiError, Code, body, etag, query};
use corlith_auth::{Principal, UserQuery};
use corlith_core::{Error, Identifier, msg};
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Query as Sql};
use corlith_entity::{Entity, Subtype};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::auth::{Caller, Credential};
use super::{ApiState, error_response, framework_error};
use crate::access::{
    Operation as Access, SUBTYPE_ACTIONS, Target, subtype_permission, view_permission,
};
use crate::context::AppContext;
use crate::governance::api_tokens::{self, IDEMPOTENCY_TABLE};
use crate::governance::{STRUCTURE_ADMINISTER, Source};

type Outcome = std::result::Result<Response, ApiError>;

/// Items `expand` returns at most per response.
pub const MAX_EXPANDED: usize = 50;
/// How long an `Idempotency-Key` is remembered.
pub const IDEMPOTENCY_HOURS: i64 = 24;
/// Who may list and read other accounts, with [`ADMIN_ACCESS`] (declared by `corlith-auth`).
const USER_VIEW: &str = "user.view";
/// Who may see every account's e-mail address and search by it (declared by `corlith-auth`).
const USER_ADMINISTER: &str = "user.administer";
/// What the administration interface requires; the API's account reads and content writes
/// require it too, so a permission means the same on every surface (eleventh review B4).
const ADMIN_ACCESS: &str = "admin.access";

/// One call of an operation.
pub(super) struct Call {
    pub(super) state: ApiState,
    pub(super) caller: Caller,
    pub(super) op: &'static Operation,
    params: BTreeMap<String, String>,
    /// The query, holding exactly one `language` pair: the language decided
    /// ([`super::language::normalise`]).
    pub(super) query: Vec<(String, String)>,
    pub(super) headers: HeaderMap,
    pub(super) body: Bytes,
    /// The client's address (behind trusted proxies, the forwarded one).
    client: Option<std::net::IpAddr>,
}

impl Call {
    pub(super) fn ctx(&self) -> &AppContext {
        &self.state.ctx
    }

    pub(super) fn principal(&self) -> &Principal {
        &self.caller.principal
    }

    pub(super) fn param(&self, name: &str) -> &str {
        self.params.get(name).map_or("", String::as_str)
    }

    /// The id in path parameter `name`; anything else is not found.
    pub(super) fn id(&self, name: &str) -> std::result::Result<Uuid, ApiError> {
        Uuid::try_parse(self.param(name)).map_err(|_| ApiError::not_found())
    }

    /// No query parameters but the language.
    pub(super) fn no_query(&self) -> std::result::Result<(), ApiError> {
        match self
            .query
            .iter()
            .find(|(key, _)| !super::language::is_language(key))
        {
            None => Ok(()),
            Some((key, _)) => Err(ApiError::query(msg!(
                "kernel-api-unknown-parameter",
                key = key
            ))),
        }
    }
}

pub(super) fn json(status: StatusCode, value: &Value) -> Response {
    (status, axum::Json(value)).into_response()
}

pub(super) fn with_etag(mut response: Response, revision: Uuid) -> Response {
    if let Ok(value) = HeaderValue::from_str(&etag::of(revision)) {
        response.headers_mut().insert(ETAG, value);
    }
    response
}

/// `response` naming in `Content-Language` the languages of what it shows (twenty-first review
/// M6): `languages` in order, each once — an item shown in a fallback or as written names
/// that language, not the one asked for. With none, the request's language stays (set when
/// the response is finished: `super::finish`).
pub(super) fn served_in<'a>(
    mut response: Response,
    languages: impl IntoIterator<Item = &'a str>,
) -> Response {
    let mut named: Vec<&str> = Vec::new();
    for language in languages {
        if !named.contains(&language) {
            named.push(language);
        }
    }
    // Configured codes (checked when the languages were saved), so always a header value.
    if !named.is_empty()
        && let Ok(value) = HeaderValue::from_str(&named.join(", "))
    {
        response.headers_mut().insert(CONTENT_LANGUAGE, value);
    }
    response
}

/// The `language` of each item of `values` (as [`present`] made them).
fn languages_shown<'a>(values: impl IntoIterator<Item = &'a Value>) -> Vec<&'a str> {
    values
        .into_iter()
        .filter_map(|value| value.get("language").and_then(Value::as_str))
        .collect()
}

/// Read the request into a [`Call`] and run the operation (see [`super::mount`] for what
/// ran before).
pub(super) async fn dispatch(
    state: ApiState,
    op: &'static Operation,
    request: Request,
) -> Response {
    match prepare(state, op, request).await {
        Ok(call) => match run(call).await {
            Ok(response) => response,
            Err(error) => error_response(&error),
        },
        Err(error) => error_response(&error),
    }
}

async fn prepare(
    state: ApiState,
    op: &'static Operation,
    request: Request,
) -> std::result::Result<Call, ApiError> {
    let (mut parts, body): (Parts, Body) = request.into_parts();
    let caller = parts
        .extensions
        .get::<Caller>()
        .cloned()
        .ok_or_else(|| ApiError::new(Code::Internal))?;
    if op.needs_account && !caller.principal.is_authenticated() {
        return Err(ApiError::new(Code::Unauthenticated));
    }
    let params = if op.path.contains('{') {
        let Path(params): Path<BTreeMap<String, String>> =
            Path::from_request_parts(&mut parts, &state)
                .await
                .map_err(|_| ApiError::not_found())?;
        params
    } else {
        BTreeMap::new()
    };
    let Query(mut query): Query<Vec<(String, String)>> = Query::try_from_uri(&parts.uri)
        .map_err(|_| ApiError::query(msg!("kernel-api-query-string-invalid")))?;
    let language = parts
        .extensions
        .get::<crate::language::RequestLanguage>()
        .map(|language| language.code.clone())
        .ok_or_else(|| ApiError::new(Code::Internal))?;
    super::language::normalise(&mut query, &language);
    let bytes = read_body(&state, &parts, body, op.request.is_some()).await?;
    let client = crate::client::request_client_ip(&state.ctx, &parts.extensions, &parts.headers);
    Ok(Call {
        state,
        caller,
        op,
        params,
        query,
        headers: parts.headers,
        body: bytes,
        client,
    })
}

/// The request's body: at most `max_body_bytes` (413), and, when the operation takes one
/// (`takes_body`), `application/json` (415); an operation that takes none refuses one.
pub(super) async fn read_body(
    state: &ApiState,
    parts: &Parts,
    body: Body,
    takes_body: bool,
) -> std::result::Result<Bytes, ApiError> {
    let max = state.settings().max_body_bytes;
    let declared = parts
        .headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared.is_some_and(|length| length > u64::try_from(max).unwrap_or(u64::MAX)) {
        return Err(ApiError::new(Code::PayloadTooLarge));
    }
    let bytes = axum::body::to_bytes(body, max)
        .await
        .map_err(|_| ApiError::new(Code::PayloadTooLarge))?;
    if takes_body {
        let is_json = parts
            .headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"));
        if !is_json {
            return Err(ApiError::new(Code::UnsupportedMediaType));
        }
    } else if !bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(ApiError::with_message(
            Code::InvalidBody,
            msg!("kernel-api-no-body"),
        ));
    }
    Ok(bytes)
}

async fn run(call: Call) -> Outcome {
    match call.op.id {
        OperationId::Index => index(&call),
        OperationId::OpenApi => openapi(&call),
        OperationId::Me => me(&call).await,
        OperationId::ListTokens => list_tokens(&call).await,
        OperationId::RevokeCurrentToken => revoke_current_token(&call).await,
        OperationId::ListUsers => list_users(&call).await,
        OperationId::GetUser => get_user(&call).await,
        OperationId::GetCard => get_card(&call).await,
        OperationId::ListTypes => list_types(&call).await,
        OperationId::GetType => get_type(&call).await,
        OperationId::ListItems => list_items(&call).await,
        OperationId::CreateItem => create_item(&call).await,
        OperationId::GetItem => get_item(&call).await,
        OperationId::UpdateItem => update_item(&call).await,
        OperationId::DeleteItem => delete_item(&call).await,
        OperationId::ListRevisions => list_revisions(&call).await,
        OperationId::GetRevision => get_revision(&call).await,
        OperationId::MoveItem => move_item(&call).await,
        OperationId::ListTranslations => super::translations::list(&call).await,
        OperationId::GetTranslation => super::translations::get(&call).await,
        OperationId::PutTranslation => super::translations::put(&call).await,
        OperationId::DeleteTranslation => super::translations::delete(&call).await,
        OperationId::GetFile => get_file(&call).await,
        OperationId::ListMenus => list_menus(&call).await,
        OperationId::GetMenu => get_menu(&call).await,
        OperationId::ResolvePath => resolve_path(&call).await,
        OperationId::ListListingItems => list_listing_items(&call).await,
        OperationId::Search => search(&call).await,
    }
}

// ---------------------------------------------------------------------------------------
// The API itself
// ---------------------------------------------------------------------------------------

fn index(call: &Call) -> Outcome {
    call.no_query()?;
    Ok(json(
        StatusCode::OK,
        &json!({
            "name": "Corlith web API",
            "version": "v1",
            "openapi": format!("{}/openapi.json", corlith_api::BASE),
            "authenticated": call.principal().is_authenticated(),
        }),
    ))
}

fn openapi(call: &Call) -> Outcome {
    call.no_query()?;
    let mut document = corlith_api::openapi::document();
    // The tools, described from the same definitions and schemas their executor runs.
    let tools = crate::tools::registry().map_err(framework_error)?;
    if let Some(paths) = document["paths"].as_object_mut() {
        paths.extend(corlith_tools::openapi::paths(&tools.described()));
    }
    let mut response = json(StatusCode::OK, &document);
    // The same for everyone: shared caches may keep it a while.
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    Ok(response)
}

// ---------------------------------------------------------------------------------------
// Accounts and tokens
// ---------------------------------------------------------------------------------------

/// Every permission the principal holds (an administrator's session: every declared one).
fn effective_permissions(ctx: &AppContext, principal: &Principal) -> Vec<String> {
    if principal.is_admin {
        ctx.permissions.all().into_iter().map(|p| p.id).collect()
    } else {
        principal.permissions.iter().cloned().collect()
    }
}

async fn me(call: &Call) -> Outcome {
    call.no_query()?;
    let ctx = call.ctx();
    let principal = call.principal();
    let user = principal.user.as_ref().ok_or(Code::Unauthenticated)?;
    let credential = match &call.caller.credential {
        Credential::Token { id, .. } => {
            let record = api_tokens::find(ctx, *id).await.map_err(framework_error)?;
            json!({
                "kind": "token",
                "token": record.map(|record| record.to_json(chrono::Utc::now())),
            })
        }
        _ => json!({ "kind": "session", "token": null }),
    };
    Ok(json(
        StatusCode::OK,
        &json!({
            "id": user.id,
            "username": user.username,
            "email": user.email,
            "roles": principal.roles,
            "permissions": effective_permissions(ctx, principal),
            "credential": credential,
        }),
    ))
}

async fn list_tokens(call: &Call) -> Outcome {
    let (limit, offset) = query::page(&call.query, &[])?;
    let owner = call.principal().user_id().ok_or(Code::Unauthenticated)?;
    let (records, total) = api_tokens::list(call.ctx(), Some(owner), offset, u64::from(limit))
        .await
        .map_err(framework_error)?;
    let now = chrono::Utc::now();
    let returned = records.len();
    let fingerprint = corlith_api::cursor::fingerprint(&call.query);
    Ok(json(
        StatusCode::OK,
        &shape::page(
            records.iter().map(|record| record.to_json(now)).collect(),
            total,
            query::next_cursor(&fingerprint, offset, returned, total),
        ),
    ))
}

async fn revoke_current_token(call: &Call) -> Outcome {
    call.no_query()?;
    let Credential::Token { id, .. } = &call.caller.credential else {
        return Err(ApiError::with_message(
            Code::Forbidden,
            msg!("kernel-api-revoke-needs-token"),
        ));
    };
    call.principal().user_id().ok_or(Code::Unauthenticated)?;
    let actor = call.caller.actor(Source::Api);
    api_tokens::revoke(call.ctx(), &actor, *id)
        .await
        .map_err(framework_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn user_json(
    ctx: &AppContext,
    principal: &Principal,
    user: &corlith_auth::User,
) -> std::result::Result<Value, ApiError> {
    let roles = ctx.users.roles_of(user.id).await.map_err(framework_error)?;
    Ok(shape::user(
        user.id,
        &user.username,
        may_see_email(principal, user.id).then_some(user.email.as_str()),
        user.status.as_str(),
        &roles,
    ))
}

/// Whether the principal may list and read other accounts: what the admin's People page
/// needs (`admin.access` and `user.view`; eleventh review B4). `user.view` alone may be
/// granted to every signed-in account (author profile links), so it is not enough.
fn may_list_users(principal: &Principal) -> bool {
    principal.can(ADMIN_ACCESS) && principal.can(USER_VIEW)
}

/// Whether the principal may see `user`'s e-mail address: their own, or as someone who
/// administers accounts.
fn may_see_email(principal: &Principal, user: Uuid) -> bool {
    principal.user_id() == Some(user) || principal.can(USER_ADMINISTER)
}

async fn list_users(call: &Call) -> Outcome {
    let principal = call.principal();
    if !may_list_users(principal) {
        return Err(ApiError::new(Code::Forbidden));
    }
    let (limit, offset) = query::page(&call.query, &["q"])?;
    let search = call
        .query
        .iter()
        .find(|(key, _)| key == "q")
        .map(|(_, value)| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    // `q` matches e-mail addresses too: only for those who may see them (no address
    // oracle).
    if search.is_some() && !principal.can(USER_ADMINISTER) {
        return Err(ApiError::with_message(
            Code::Forbidden,
            msg!("kernel-api-search-accounts-permission"),
        ));
    }
    if search
        .as_ref()
        .is_some_and(|q| q.chars().count() > query::MAX_VALUE_CHARS)
    {
        return Err(ApiError::query(msg!("kernel-api-q-too-long")));
    }
    let ctx = call.ctx();
    let list = ctx
        .users
        .list(&UserQuery {
            search,
            status: None,
            limit: i64::from(limit),
            offset: i64::try_from(offset).unwrap_or(i64::MAX),
        })
        .await
        .map_err(framework_error)?;
    let ids: Vec<Uuid> = list.users.iter().map(|user| user.id).collect();
    let roles = ctx
        .users
        .roles_of_many(&ids)
        .await
        .map_err(framework_error)?;
    let total = u64::try_from(list.total).unwrap_or_default();
    let items: Vec<Value> = list
        .users
        .iter()
        .map(|user| {
            shape::user(
                user.id,
                &user.username,
                may_see_email(principal, user.id).then_some(user.email.as_str()),
                user.status.as_str(),
                roles.get(&user.id).map_or(&[][..], Vec::as_slice),
            )
        })
        .collect();
    let fingerprint = corlith_api::cursor::fingerprint(&call.query);
    let next = query::next_cursor(&fingerprint, offset, items.len(), total);
    Ok(json(StatusCode::OK, &shape::page(items, total, next)))
}

async fn get_user(call: &Call) -> Outcome {
    call.no_query()?;
    let id = call.id("id")?;
    let principal = call.principal();
    // Another account than one's own is not found without what the People page needs.
    if principal.user_id() != Some(id) && !may_list_users(principal) {
        return Err(ApiError::not_found());
    }
    let user = call.ctx().users.get(id).await.map_err(framework_error)?;
    Ok(json(
        StatusCode::OK,
        &user_json(call.ctx(), principal, &user).await?,
    ))
}

/// An account card as the caller may see it (`crate::cards::seen`), in the request's language
/// where it has a translation; formatted text as the items' (rendered; the source only to
/// whoever may change the card).
async fn get_card(call: &Call) -> Outcome {
    call.no_query()?;
    let id = call.id("id")?;
    let ctx = call.ctx();
    let principal = call.principal();
    let seen = crate::cards::seen(ctx, principal, id)
        .await
        .map_err(framework_error)?
        .ok_or_else(ApiError::not_found)?;
    let subtype = crate::cards::subtype(ctx).await.map_err(framework_error)?;
    let rendered = ctx
        .text
        .rendered_fields(&subtype, &seen.card.fields)
        .await
        .map_err(framework_error)?;
    let editable = seen.reach == crate::cards::Audience::Own;
    Ok(served_in(
        json(
            StatusCode::OK,
            &json!({
                "id": seen.card.id,
                "name": seen.card.title,
                "public": seen.public,
                "url": seen.public.then(|| crate::cards::page_path(seen.card.id)),
                "language": seen.language,
                "fields": shape::fields(&subtype, &seen.card.fields, &rendered, editable, None),
            }),
        ),
        [seen.language.as_str()],
    ))
}

// ---------------------------------------------------------------------------------------
// Content types
// ---------------------------------------------------------------------------------------

fn content_type_name() -> std::result::Result<Identifier, ApiError> {
    Identifier::new(crate::CONTENT).map_err(framework_error)
}

/// Whether the principal may read or write items of `subtype` at all (otherwise the type is
/// not found): a view permission of the entity type, a permission of the subtype, or
/// structure administration.
fn type_visible(principal: &Principal, subtype: &Subtype) -> bool {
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

/// The content type in the path, if the caller may see it.
pub(super) async fn visible_type(call: &Call) -> std::result::Result<Subtype, ApiError> {
    let name = Identifier::new(call.param("type")).map_err(|_| ApiError::not_found())?;
    let subtype = call
        .ctx()
        .subtypes
        .get(&content_type_name()?, &name)
        .await
        .map_err(framework_error)?;
    if type_visible(call.principal(), &subtype) {
        Ok(subtype)
    } else {
        Err(ApiError::not_found())
    }
}

async fn list_types(call: &Call) -> Outcome {
    call.no_query()?;
    let subtypes = call
        .ctx()
        .subtypes
        .list(&content_type_name()?)
        .await
        .map_err(framework_error)?;
    let items: Vec<Value> = subtypes
        .iter()
        .filter(|subtype| type_visible(call.principal(), subtype))
        .map(shape::content_type)
        .collect();
    Ok(json(StatusCode::OK, &json!({ "items": items })))
}

async fn get_type(call: &Call) -> Outcome {
    call.no_query()?;
    let subtype = visible_type(call).await?;
    Ok(json(StatusCode::OK, &shape::content_type(&subtype)))
}

// ---------------------------------------------------------------------------------------
// Items
// ---------------------------------------------------------------------------------------

/// Not found for everything that tells the caller nothing more than "no".
pub(super) fn hidden(error: Error) -> ApiError {
    match error {
        Error::NotFound(_) | Error::AccessDenied(_) | Error::Unauthenticated => {
            ApiError::not_found()
        }
        other => framework_error(other),
    }
}

/// The item `id` of `subtype` as the principal may view it (load hooks applied), or not found.
/// A translation's own id is not an item (its item's translations are a sub-resource).
pub(super) async fn viewable(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    id: Uuid,
) -> std::result::Result<Entity, ApiError> {
    let entity = ctx
        .entity_access
        .load(principal, id, Access::View)
        .await
        .map_err(hidden)?;
    if entity.entity_type != subtype.entity_type
        || entity.subtype != subtype.name
        || entity.is_translation()
    {
        return Err(ApiError::not_found());
    }
    Ok(entity)
}

/// The item `id` as stored, after checking the principal may view it (else not found) and
/// may `operation` it (else forbidden: they know it exists).
pub(super) async fn changeable(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    id: Uuid,
    operation: Access,
) -> std::result::Result<Entity, ApiError> {
    viewable(ctx, principal, subtype, id).await?;
    ctx.entity_access
        .load(principal, id, operation)
        .await
        .map_err(|error| match error {
            Error::NotFound(_) => ApiError::not_found(),
            Error::AccessDenied(message) => ApiError::with_message(Code::Forbidden, message),
            Error::Unauthenticated => ApiError::new(Code::Unauthenticated),
            other => framework_error(other),
        })
}

/// `items` (as shown to the principal) presented, with whether each is editable (decided
/// on the stored entity, hooks included); and the items with only the fields the principal
/// may see, which everything else in the response is built from (`expand` included:
/// eleventh review B2).
async fn present(
    ctx: &AppContext,
    principal: &Principal,
    subtypes: &BTreeMap<(String, String), Subtype>,
    items: &[Entity],
    select: Option<&Selection>,
) -> std::result::Result<(Vec<Value>, Vec<Entity>), ApiError> {
    if items.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let ids: Vec<Uuid> = items.iter().map(|item| item.id).collect();
    let stored = ctx
        .entities
        .get_many_raw(&ids)
        .await
        .map_err(framework_error)?;
    // An item's owner is named by username only to callers who may see the people list;
    // anyone else gets the author's byline (a public card's display name, while the site
    // shows bylines) or nothing: an account is never disclosed by default.
    let owners: Vec<Uuid> = items.iter().filter_map(|item| item.owner_id).collect();
    let names: BTreeMap<Uuid, String> = if owners.is_empty() {
        BTreeMap::new()
    } else if may_list_users(principal) {
        ctx.users
            .summaries(&owners)
            .await
            .map_err(framework_error)?
            .into_iter()
            .map(|(id, summary)| (id, summary.username))
            .collect()
    } else {
        crate::cards::bylines(ctx, &owners)
            .await
            .map_err(framework_error)?
            .into_iter()
            .map(|(id, byline)| (id, byline.name))
            .collect()
    };
    let settings = ctx.languages.settings().await.map_err(framework_error)?;
    // The translations the caller may view, decided once for the page (twenty-first review
    // M3: not per item and language).
    let versions = if settings.languages.len() > 1 {
        crate::language::translation::viewable_versions(ctx, principal, &stored)
            .await
            .map_err(framework_error)?
    } else {
        BTreeMap::new()
    };
    let none = BTreeMap::new();
    let mut out = Vec::with_capacity(items.len());
    let mut shown = Vec::with_capacity(items.len());
    for item in items {
        let key = (item.entity_type.to_string(), item.subtype.to_string());
        let Some(subtype) = subtypes.get(&key) else {
            continue;
        };
        let Some(raw) = stored.iter().find(|raw| raw.id == item.id) else {
            continue;
        };
        let editable = ctx
            .entity_access
            .allows(principal, Access::Update, &Target::entity(raw))
            .await
            .map_err(framework_error)?;
        // Hidden fields are in nothing the answer is built from (rendered text included).
        let mut item = ctx
            .display
            .restrict(principal, item, raw, subtype)
            .await
            .map_err(framework_error)?;
        // A caller who may not edit the item reads a composition's embeds of items it may
        // view only (an editor gets the value as stored, to write it back unchanged).
        if !editable {
            crate::composition::viewable_embeds(ctx, principal, subtype, &mut item.fields)
                .await
                .map_err(framework_error)?;
        }
        let item = &item;
        let rendered = ctx
            .text
            .rendered_fields(subtype, &item.fields)
            .await
            .map_err(framework_error)?;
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

fn one_subtype(subtype: &Subtype) -> BTreeMap<(String, String), Subtype> {
    BTreeMap::from([(
        (subtype.entity_type.to_string(), subtype.name.to_string()),
        subtype.clone(),
    )])
}

/// The items `fields` of `items` reference, as far as the principal may view them (at most
/// [`MAX_EXPANDED`]; content items only; one level). `items` are as [`present`] left them,
/// with only the fields the principal may see: expanding a hidden field is expanding an
/// empty one. An item the caller may not view is left out exactly as one that does not exist.
async fn expanded(
    ctx: &AppContext,
    principal: &Principal,
    items: &[Entity],
    fields: &[Identifier],
) -> std::result::Result<Map<String, Value>, ApiError> {
    let mut wanted: Vec<Uuid> = Vec::new();
    for item in items {
        for field in fields {
            let values = match item.fields.get(field.as_str()) {
                Some(Value::Array(values)) => values.clone(),
                Some(value) => vec![value.clone()],
                None => Vec::new(),
            };
            for value in values {
                if let Some(id) = value.as_str().and_then(|text| Uuid::try_parse(text).ok())
                    && !wanted.contains(&id)
                    && wanted.len() < MAX_EXPANDED
                {
                    wanted.push(id);
                }
            }
        }
    }
    let mut out = Map::new();
    if wanted.is_empty() {
        return Ok(out);
    }
    let content = content_type_name()?;
    let stored = ctx
        .entities
        .get_many_raw(&wanted)
        .await
        .map_err(framework_error)?;
    let mut visible = Vec::new();
    for raw in &stored {
        if raw.entity_type == content
            && ctx
                .entity_access
                .allows(principal, Access::View, &Target::entity(raw))
                .await
                .map_err(framework_error)?
        {
            visible.push(raw.id);
        }
    }
    let shown = ctx
        .entities
        .get_many(&visible)
        .await
        .map_err(framework_error)?;
    // Each in the request's language, as the caller may view it.
    let shown = crate::language::translation::localize(ctx, principal, shown)
        .await
        .map_err(framework_error)?;
    let mut subtypes = BTreeMap::new();
    for item in &shown {
        let key = (item.entity_type.to_string(), item.subtype.to_string());
        if let std::collections::btree_map::Entry::Vacant(slot) = subtypes.entry(key) {
            match ctx.subtypes.get(&item.entity_type, &item.subtype).await {
                Ok(subtype) => {
                    slot.insert(subtype);
                }
                Err(Error::NotFound(_)) => {}
                Err(error) => return Err(framework_error(error)),
            }
        }
    }
    for value in present(ctx, principal, &subtypes, &shown, None).await?.0 {
        if let Some(id) = value.get("id").and_then(Value::as_str) {
            out.insert(id.to_owned(), value);
        }
    }
    Ok(out)
}

/// The fields a write may set: `submitted` held to what the default entry form offers the
/// principal for `stored` (a new item: `None`; a translation: its per-language fields only),
/// as the admin's content form is. Naming a field the form does not offer is a validation
/// error (never silently dropped); a shared field named for a translation says so.
pub(super) async fn offered_fields(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    stored: Option<&Entity>,
    named: impl Iterator<Item = &String>,
    submitted: Map<String, Value>,
) -> std::result::Result<Map<String, Value>, ApiError> {
    let offer = ctx
        .display
        .offer(principal, subtype, stored, corlith_display::DEFAULT_FORM)
        .await
        .map_err(framework_error)?;
    let offered = offer.fields();
    let translation = stored.is_some_and(Entity::is_translation);
    let mut problems = BTreeMap::new();
    for name in named {
        if !offered.contains(name) {
            let shared =
                translation && subtype.field(name).is_some_and(|field| !field.per_language);
            let problem = if shared {
                msg!("kernel-api-field-shared")
            } else {
                msg!("kernel-api-field-not-offered")
            };
            problems.insert(
                format!("fields.{name}"),
                vec![corlith_core::Text::from(problem).current()],
            );
        }
    }
    if !problems.is_empty() {
        return Err(ApiError {
            fields: Some(problems),
            ..ApiError::new(Code::ValidationFailed)
        });
    }
    crate::display::apply_offer(&offer, submitted, stored.map(|entity| &entity.fields))
        .map_err(framework_error)
}

async fn list_items(call: &Call) -> Outcome {
    let ctx = call.ctx();
    let principal = call.principal();
    let subtype = visible_type(call).await?;
    let request = ListRequest::parse(&subtype, &call.query)?;
    if request.uses_fields() && ctx.display.field_access_hooked(&subtype) {
        return Err(ApiError::query(msg!("kernel-api-fields-hidden")));
    }
    // Restricted in the database to what the principal may view: the total counts only those.
    let page = ctx
        .entity_access
        .query(principal, request.to_query(&subtype, principal.user_id()))
        .await
        .map_err(framework_error)?;
    // Each in the request's language (conditions and sorts were decided on the originals).
    let localized = crate::language::translation::localize(ctx, principal, page.items.clone())
        .await
        .map_err(framework_error)?;
    let (items, shown) = present(
        ctx,
        principal,
        &one_subtype(&subtype),
        &localized,
        request.select.as_ref(),
    )
    .await?;
    let expanded = expanded(ctx, principal, &shown, &request.expand).await?;
    let languages: Vec<String> = languages_shown(items.iter().chain(expanded.values()))
        .into_iter()
        .map(str::to_owned)
        .collect();
    Ok(served_in(
        json(
            StatusCode::OK,
            &json!({
                "items": items,
                "total": page.total,
                "next_cursor": request.next_cursor(page.items.len(), page.total),
                "expanded": expanded,
            }),
        ),
        languages.iter().map(String::as_str),
    ))
}

/// `GET /api/v1/listings/{name}/items`: one page of a listing's results for the caller, run
/// exactly as its page runs it (`crate::listings::run`: restricted in the database, each item
/// through the full view decision, the caller's field access on every item). Only listings
/// that offer the API; the visitor filters and sorts the listing declares (strictly: anything
/// else is refused), `param` for its address parameter, `cursor` for the page.
async fn list_listing_items(call: &Call) -> Outcome {
    let ctx = call.ctx();
    let principal = call.principal();
    let listing = match crate::listings::get(ctx, call.param("name")).await {
        Ok(listing) if listing.api => listing,
        Ok(_) | Err(Error::NotFound(_)) => return Err(ApiError::not_found()),
        Err(error) => return Err(framework_error(error)),
    };
    if call.query.iter().any(|(key, _)| key == "page") {
        return Err(ApiError::query(msg!("kernel-api-page-with-cursor")));
    }
    let prepared = crate::listings::prepare(ctx, &listing)
        .await
        .map_err(framework_error)?;
    let input = corlith_listing::VisitorInput::parse(
        &prepared.listing,
        &prepared.fields,
        &call.query,
        true,
        &["cursor", "param", corlith_api::LANGUAGE_PARAM],
    )
    .map_err(|errors| {
        let message = errors.iter().next().map_or_else(
            || msg!("kernel-api-query-invalid"),
            |(key, messages)| {
                msg!(
                    "kernel-api-query-problem",
                    key = key,
                    problem = messages
                        .iter()
                        .map(corlith_core::Text::current)
                        .collect::<Vec<_>>()
                        .join("; ")
                )
            },
        );
        ApiError::query(message)
    })?;
    let single = |key: &str| -> std::result::Result<Option<&str>, ApiError> {
        let mut values = call.query.iter().filter(|(name, _)| name == key);
        match (values.next(), values.next()) {
            (None, _) => Ok(None),
            (Some((_, value)), None) => Ok(Some(value.as_str())),
            (Some(_), Some(_)) => Err(ApiError::query(msg!("kernel-api-given-once", key = key))),
        }
    };
    let parameter = match (single("param")?, &prepared.listing.parameter) {
        (None, Some(parameter)) if parameter.required() => {
            return Err(ApiError::query(msg!("kernel-api-param-required")));
        }
        (None, _) => None,
        (Some(_), None) => return Err(ApiError::query(msg!("kernel-api-param-unused"))),
        (Some(raw), Some(parameter)) => {
            let id = Uuid::try_parse(raw)
                .map_err(|_| ApiError::query(msg!("kernel-api-param-is-id")))?;
            match parameter {
                corlith_listing::AddressParameter::Term { .. } => {
                    // A term the caller may not view is not found, like the term itself.
                    crate::listings::term_parameter(ctx, principal, &prepared, id)
                        .await
                        .map_err(framework_error)?
                        .ok_or_else(ApiError::not_found)?;
                    Some(id)
                }
                corlith_listing::AddressParameter::Author { .. } => Some(id),
            }
        }
    };
    // The cursor is a sealed continuation (fifteenth review F1): bound to this listing, query,
    // parameter, language and caller, so a forged or borrowed one is refused for the cost of
    // one decryption, and it never says how many hidden rows a page skipped.
    let fingerprint = corlith_api::cursor::fingerprint(&call.query);
    let base = crate::listings::Request {
        input: &input,
        parameter,
        limit: None,
        language: None,
        after: None,
    };
    let after = match single("cursor")? {
        Some(cursor) => Some(
            crate::listings::resume(ctx, principal, &prepared, &base, &fingerprint, cursor)
                .await
                .map_err(framework_error)?
                .ok_or_else(|| ApiError::new(Code::InvalidCursor))?,
        ),
        None => None,
    };
    // (`page` is refused above: the page is the continuation's.)
    let request = crate::listings::Request { after, ..base };
    let results = crate::listings::run(ctx, principal, &prepared, &request)
        .await
        .map_err(framework_error)?;
    let subtypes: BTreeMap<(String, String), Subtype> = prepared
        .subtypes
        .iter()
        .map(|subtype| {
            (
                (subtype.entity_type.to_string(), subtype.name.to_string()),
                subtype.clone(),
            )
        })
        .collect();
    let (items, _) = present(ctx, principal, &subtypes, &results.items, None).await?;
    let next_cursor = match results.next {
        Some(next) => Some(
            crate::listings::seal(ctx, principal, &prepared, &request, &fingerprint, next)
                .await
                .map_err(framework_error)?,
        ),
        None => None,
    };
    let languages: Vec<String> = languages_shown(&items)
        .into_iter()
        .map(str::to_owned)
        .collect();
    Ok(served_in(
        json(
            StatusCode::OK,
            &json!({
                "listing": listing.name,
                "items": items,
                "total": results.total,
                "next_cursor": next_cursor,
            }),
        ),
        languages.iter().map(String::as_str),
    ))
}

/// `GET /api/v1/search`: one page of search results for the caller, run exactly as the search
/// page runs it (`crate::search::run`: restricted in the database, each row through the full
/// view decision, checked, ranked and quoted on text the caller may see), in the request's
/// language. `q` (required), `type` and `cursor`; anything else is refused. Searches take from
/// the caller's search budget (`crate::search::SearchService::admit`).
async fn search(call: &Call) -> Outcome {
    let ctx = call.ctx();
    let principal = call.principal();
    let mut q = None;
    let mut entity_type = None;
    let mut cursor = None;
    for (key, value) in &call.query {
        let slot = match key.as_str() {
            "q" => &mut q,
            "type" => &mut entity_type,
            "cursor" => &mut cursor,
            key if super::language::is_language(key) => continue,
            other => {
                return Err(ApiError::query(msg!(
                    "kernel-api-unknown-parameter",
                    key = other
                )));
            }
        };
        if slot.replace(value.as_str()).is_some() {
            return Err(ApiError::query(msg!("kernel-api-given-once", key = key)));
        }
    }
    let q = q.ok_or_else(|| ApiError::query(msg!("kernel-api-q-required")))?;
    if let Some(wanted) = entity_type
        && (corlith_core::is_closed_entity_type(wanted)
            || !corlith_search::settings::SEARCHED_TYPES.contains(&wanted))
    {
        return Err(ApiError::query(msg!("kernel-api-type-values")));
    }
    let fingerprint = corlith_api::cursor::fingerprint(&call.query);
    let page = match cursor {
        Some(cursor) => {
            let page = corlith_api::cursor::decode(cursor, &fingerprint)?;
            if page >= crate::search::MAX_PAGES {
                return Err(ApiError::new(Code::InvalidCursor));
            }
            page
        }
        None => 0,
    };
    ctx.search
        .admit(ctx, principal, call.client)
        .map_err(|wait| ApiError::rate_limited(wait.as_secs().saturating_add(1)))?;
    let (code, _) = crate::language::translation::now(ctx)
        .await
        .map_err(framework_error)?;
    let found = crate::search::run(
        ctx,
        principal,
        &crate::search::Request {
            text: q,
            page,
            page_size: None,
            languages: crate::search::Languages::One(&code),
            entity_type,
            subtype: None,
            status: None,
        },
    )
    .await
    .map_err(framework_error)?;
    let items = crate::search::describe(ctx, principal, &found, &code)
        .await
        .map_err(framework_error)?;
    let next_cursor = (found.more && found.page == page)
        .then(|| corlith_api::cursor::encode(page + 1, &fingerprint));
    Ok(json(
        StatusCode::OK,
        &json!({
            "terms": found.terms.as_slice(),
            "items": items,
            "total": found.total,
            "next_cursor": next_cursor,
        }),
    ))
}

/// `{"item", "expanded"}` for one item, with its `ETag`.
async fn item_response(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    entity: &Entity,
    select: Option<&Selection>,
    expand: &[Identifier],
    status: StatusCode,
) -> Outcome {
    // In the request's language, as the caller may view it.
    let localized = crate::language::translation::localize(ctx, principal, vec![entity.clone()])
        .await
        .map_err(framework_error)?;
    let (mut items, shown) =
        present(ctx, principal, &one_subtype(subtype), &localized, select).await?;
    let mut item = items.pop().ok_or_else(|| ApiError::new(Code::Internal))?;
    // An item of a staged content type carries its stage (its pending version only for
    // callers who may view it unpublished) and the moves the caller may make.
    let stored = ctx
        .entities
        .get_raw(entity.id)
        .await
        .map_err(framework_error)?;
    if let Some(stage) = ctx
        .entity_access
        .item_stage(principal, &stored)
        .await
        .map_err(framework_error)?
        && let Value::Object(item) = &mut item
    {
        item.insert(
            "stage".to_owned(),
            serde_json::to_value(stage).map_err(|error| framework_error(Error::internal(error)))?,
        );
    }
    let expanded = expanded(ctx, principal, &shown, expand).await?;
    let languages: Vec<String> = languages_shown(std::iter::once(&item).chain(expanded.values()))
        .into_iter()
        .map(str::to_owned)
        .collect();
    Ok(served_in(
        with_etag(
            json(status, &json!({ "item": item, "expanded": expanded })),
            entity.revision_id,
        ),
        languages.iter().map(String::as_str),
    ))
}

async fn get_item(call: &Call) -> Outcome {
    let ctx = call.ctx();
    let subtype = visible_type(call).await?;
    let (select, expand) = query::read_options(&subtype, &call.query)?;
    let id = call.id("id")?;
    let entity = viewable(ctx, call.principal(), &subtype, id).await?;
    item_response(
        ctx,
        call.principal(),
        &subtype,
        &entity,
        select.as_ref(),
        &expand,
        StatusCode::OK,
    )
    .await
}

/// The `Idempotency-Key` of the request, if any (checked).
pub(super) fn idempotency_key(
    headers: &HeaderMap,
) -> std::result::Result<Option<String>, ApiError> {
    let Some(value) = headers.get("idempotency-key") else {
        return Ok(None);
    };
    let key = value.to_str().unwrap_or_default();
    if key.is_empty()
        || key.len() > 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return Err(ApiError::field(
            "Idempotency-Key",
            msg!("kernel-api-idempotency-key"),
        ));
    }
    Ok(Some(key.to_owned()))
}

/// What an idempotent create found: run it (the claim is ours), or the item an earlier
/// create with the key made (answered with a fresh read for the caller).
pub(super) enum Claim {
    Run(Uuid),
    Replay(Uuid),
}

/// The stored form of `key` for the credential `credential` (a token, or the account's
/// session): keys are per credential, so one token's create is never answered to another
/// credential of the same account (eleventh review B11).
pub(super) fn credential_key(credential: &Credential, key: &str) -> String {
    let tag = match credential {
        Credential::Token { id, .. } => format!("token:{id}"),
        Credential::Session => "session".to_owned(),
        Credential::Anonymous => "anonymous".to_owned(),
    };
    let mut hasher = Sha256::new();
    hasher.update(tag.as_bytes());
    hasher.update(b"\0");
    hasher.update(key.as_bytes());
    hex::encode(hasher.finalize())
}

/// Claim `key` (as [`credential_key`] stores it) for `user`'s create with `digest`, or find
/// the item it made.
pub(super) async fn claim(
    ctx: &AppContext,
    user: Uuid,
    key: &str,
    digest: &str,
) -> std::result::Result<Claim, ApiError> {
    let now = chrono::Utc::now();
    let cutoff = Timestamp::from_datetime(now - chrono::TimeDelta::hours(IDEMPOTENCY_HOURS))
        .map_err(framework_error)?;
    // Forget results past their lifetime (indexed by time; cheap).
    ctx.db
        .execute(
            &Sql::delete()
                .from_table(IDEMPOTENCY_TABLE)
                .and_where(Expr::col("created_at").lt(cutoff))
                .to_owned(),
        )
        .await
        .map_err(framework_error)?;
    let id = Uuid::now_v7();
    // Whether this request's row is the one stored decides who runs the create (the number
    // of rows an ignored insert reports differs between backends).
    ctx.db
        .execute(
            &Sql::insert()
                .into_table(IDEMPOTENCY_TABLE)
                .columns([
                    "id",
                    "user_id",
                    "idempotency_key",
                    "request_digest",
                    "created_at",
                ])
                .values([
                    id.into(),
                    user.into(),
                    key.into(),
                    digest.into(),
                    Timestamp::from_datetime(now)
                        .map_err(framework_error)?
                        .into(),
                ])
                .map_err(|error| framework_error(Error::internal(error)))?
                .on_conflict(corlith_db::insert_ignore(&["user_id", "idempotency_key"]))
                .to_owned(),
        )
        .await
        .map_err(framework_error)?;
    let found: Option<(Uuid, String, Option<i32>, Option<String>)> = ctx
        .db
        .fetch_optional(
            &Sql::select()
                .columns(["id", "request_digest", "status", "response"])
                .from(IDEMPOTENCY_TABLE)
                .and_where(Expr::col("user_id").eq(user))
                .and_where(Expr::col("idempotency_key").eq(key))
                .to_owned(),
        )
        .await
        .map_err(framework_error)?;
    match found {
        Some((owner, _, _, _)) if owner == id => Ok(Claim::Run(id)),
        Some((_, stored, _, _)) if stored != digest => {
            Err(ApiError::new(Code::IdempotencyMismatch))
        }
        // Only the created item's id is stored; the answer is read afresh for the caller.
        Some((_, _, Some(_), Some(body))) => serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|stored| stored.get("id")?.as_str()?.parse().ok())
            .map(Claim::Replay)
            .ok_or_else(|| ApiError::new(Code::Internal)),
        // Running now (or the row went between the two statements): try again shortly.
        _ => Err(ApiError::new(Code::IdempotencyInProgress)),
    }
}

/// Store the result of claim `id` (or give the claim up after a failure).
pub(super) async fn settle(ctx: &AppContext, id: Uuid, result: Option<(StatusCode, &Value)>) {
    let written = match result {
        Some((status, body)) => {
            ctx.db
                .execute(
                    &Sql::update()
                        .table(IDEMPOTENCY_TABLE)
                        .value("status", i32::from(status.as_u16()))
                        .value("response", body.to_string())
                        .and_where(Expr::col("id").eq(id))
                        .to_owned(),
                )
                .await
        }
        None => {
            ctx.db
                .execute(
                    &Sql::delete()
                        .from_table(IDEMPOTENCY_TABLE)
                        .and_where(Expr::col("id").eq(id))
                        .to_owned(),
                )
                .await
        }
    };
    if let Err(error) = written {
        tracing::warn!(%error, "could not record an idempotent create");
    }
}

async fn create_item(call: &Call) -> Outcome {
    call.no_query()?;
    let ctx = call.ctx();
    let principal = call.principal();
    let user = principal.user_id().ok_or(Code::Unauthenticated)?;
    let subtype = visible_type(call).await?;
    may_write(principal)?;
    let input: NewItem = body::decode(&call.body)?;
    known_fields(&subtype, &input.fields)?;
    let named: Vec<String> = input.fields.keys().cloned().collect();
    let fields = offered_fields(ctx, principal, &subtype, None, named.iter(), input.fields).await?;
    let claim = match idempotency_key(&call.headers)? {
        Some(key) => {
            let mut hasher = Sha256::new();
            hasher.update(subtype.name.as_str().as_bytes());
            hasher.update(b"\0");
            hasher.update(&call.body);
            let digest = hex::encode(hasher.finalize());
            let key = credential_key(&call.caller.credential, &key);
            match claim(ctx, user, &key, &digest).await? {
                Claim::Replay(id) => return replay(call, &subtype, id).await,
                Claim::Run(id) => Some(id),
            }
        }
        None => None,
    };
    let request = move_request(input.stage_move.as_deref(), input.note.as_deref());
    let created = ctx
        .entity_access
        .create_moving(
            principal,
            subtype.entity_type.clone(),
            subtype.name.clone(),
            crate::EntityEdit {
                title: input.title,
                published: input.published,
                fields,
            },
            request.as_ref(),
        )
        .await;
    let entity = match created {
        Ok(entity) => entity,
        Err(error) => {
            if let Some(id) = claim {
                settle(ctx, id, None).await;
            }
            return Err(framework_error(error));
        }
    };
    let response = item_response(
        ctx,
        principal,
        &subtype,
        &entity,
        None,
        &[],
        StatusCode::CREATED,
    )
    .await;
    let mut response = match response {
        Ok(response) => response,
        Err(error) => {
            if let Some(id) = claim {
                settle(ctx, id, None).await;
            }
            return Err(error);
        }
    };
    with_location(&mut response, &subtype, entity.id);
    if let Some(id) = claim {
        // Only the created item's id is kept: a replay reads it afresh for its caller.
        settle(
            ctx,
            id,
            Some((StatusCode::CREATED, &json!({ "id": entity.id }))),
        )
        .await;
    }
    Ok(response)
}

fn with_location(response: &mut Response, subtype: &Subtype, id: Uuid) {
    let location = format!("{}/types/{}/items/{id}", corlith_api::BASE, subtype.name);
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(LOCATION, value);
    }
}

/// The answer to a repeated create: the item it made, read now as the caller may see it
/// (not found when they may not), never a stored response — a replay discloses nothing a
/// fresh read would not (eleventh review B11).
async fn replay(call: &Call, subtype: &Subtype, id: Uuid) -> Outcome {
    let ctx = call.ctx();
    let entity = viewable(ctx, call.principal(), subtype, id).await?;
    let mut response = item_response(
        ctx,
        call.principal(),
        subtype,
        &entity,
        None,
        &[],
        StatusCode::CREATED,
    )
    .await?;
    with_location(&mut response, subtype, id);
    response
        .headers_mut()
        .insert("idempotent-replayed", HeaderValue::from_static("true"));
    Ok(response)
}

/// Content writes need what the admin's content forms need (`admin.access`) beside the
/// content permission itself, so a role that cannot reach the forms cannot write through
/// the API either (eleventh review B4).
pub(super) fn may_write(principal: &Principal) -> std::result::Result<(), ApiError> {
    if principal.can(ADMIN_ACCESS) {
        Ok(())
    } else {
        Err(ApiError::with_message(
            Code::Forbidden,
            msg!("kernel-api-write-permission"),
        ))
    }
}

/// The revision `If-Match` names: required for updates (428 without), optional for deletes.
pub(super) fn if_match(
    headers: &HeaderMap,
    required: bool,
) -> std::result::Result<Option<Uuid>, ApiError> {
    let mut values = headers.get_all(IF_MATCH).iter();
    let Some(value) = values.next() else {
        return if required {
            Err(ApiError::new(Code::PreconditionRequired))
        } else {
            Ok(None)
        };
    };
    if values.next().is_some() {
        return Err(ApiError::new(Code::PreconditionFailed));
    }
    value
        .to_str()
        .ok()
        .and_then(etag::parse_if_match)
        .map(Some)
        .ok_or_else(|| ApiError::new(Code::PreconditionFailed))
}

async fn update_item(call: &Call) -> Outcome {
    call.no_query()?;
    let ctx = call.ctx();
    let principal = call.principal();
    let subtype = visible_type(call).await?;
    let id = call.id("id")?;
    let stored = changeable(ctx, principal, &subtype, id, Access::Update).await?;
    may_write(principal)?;
    let expected = if_match(&call.headers, true)?.ok_or(Code::PreconditionRequired)?;
    let changes: ItemChanges = body::decode(&call.body)?;
    if let Some(fields) = &changes.fields {
        known_fields(&subtype, fields)?;
    }
    // An item with review stages is changed in its latest version (the pending one when the
    // caller may see it), whose revision `If-Match` names; its stage decides whether it is
    // published, so `published` may only repeat what it is.
    let staged = ctx
        .entity_access
        .stage_set_of(&stored)
        .await
        .map_err(framework_error)?
        .is_some();
    let base = if staged {
        if changes
            .published
            .is_some_and(|published| published != stored.status)
        {
            return Err(framework_error(Error::invalid(
                "published",
                crate::stages::needs_a_move(),
            )));
        }
        ctx.entity_access
            .load_latest(principal, id)
            .await
            .map_err(framework_error)?
            .1
    } else {
        stored.clone()
    };
    if expected != base.revision_id {
        return Err(ApiError::new(Code::PreconditionFailed));
    }
    let request = move_request(changes.stage_move.as_deref(), changes.note.as_deref());
    let changed = changes.fields.unwrap_or_default();
    let named: Vec<String> = changed.keys().cloned().collect();
    let merged = merge(&base.fields, changed);
    let fields =
        offered_fields(ctx, principal, &subtype, Some(&base), named.iter(), merged).await?;
    let edit = crate::EntityEdit {
        title: changes.title.unwrap_or_else(|| base.title.clone()),
        published: changes.published.unwrap_or(stored.status),
        fields,
    };
    let saved = ctx
        .entity_access
        .update_moving(principal, id, expected, edit, request.as_ref())
        .await
        .map_err(|error| match error {
            Error::Conflict(_) => ApiError::new(Code::PreconditionFailed),
            other => framework_error(other),
        })?;
    let shown = viewable(ctx, principal, &subtype, saved.id)
        .await
        .unwrap_or(saved);
    item_response(ctx, principal, &subtype, &shown, None, &[], StatusCode::OK).await
}

async fn delete_item(call: &Call) -> Outcome {
    call.no_query()?;
    let ctx = call.ctx();
    let principal = call.principal();
    let subtype = visible_type(call).await?;
    let id = call.id("id")?;
    let stored = changeable(ctx, principal, &subtype, id, Access::Delete).await?;
    may_write(principal)?;
    if let Some(expected) = if_match(&call.headers, false)?
        && expected != stored.revision_id
    {
        return Err(ApiError::new(Code::PreconditionFailed));
    }
    ctx.entity_access
        .delete(principal, id)
        .await
        .map_err(|error| match error {
            // The entity crate's message may name referrers the caller cannot see.
            Error::Conflict(_) => {
                ApiError::with_message(Code::Conflict, msg!("kernel-api-referenced"))
            }
            Error::AccessDenied(message) => ApiError::with_message(Code::Forbidden, message),
            other => framework_error(other),
        })?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn usernames(
    ctx: &AppContext,
    ids: impl IntoIterator<Item = Option<Uuid>>,
) -> std::result::Result<BTreeMap<Uuid, String>, ApiError> {
    let ids: Vec<Uuid> = ids
        .into_iter()
        .flatten()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    Ok(ctx
        .users
        .summaries(&ids)
        .await
        .map_err(framework_error)?
        .into_iter()
        .map(|(id, summary)| (id, summary.username))
        .collect())
}

async fn list_revisions(call: &Call) -> Outcome {
    call.no_query()?;
    let ctx = call.ctx();
    let subtype = visible_type(call).await?;
    let id = call.id("id")?;
    // As in the admin: an item's history is for those who may edit it, and its pending
    // version's revisions for those who may view it unpublished.
    let stored = changeable(ctx, call.principal(), &subtype, id, Access::Update).await?;
    let mut revisions = ctx.entities.revisions(id).await.map_err(framework_error)?;
    let hidden = ctx
        .entity_access
        .hidden_revisions(call.principal(), &stored, &revisions)
        .await
        .map_err(framework_error)?;
    revisions.retain(|revision| !hidden.contains(&revision.id));
    let pending = stored.pending.as_ref().map(|pending| pending.revision_id);
    let authors = usernames(ctx, revisions.iter().map(|r| r.author_id)).await?;
    let items: Vec<Value> = revisions
        .iter()
        .map(|revision| {
            let mut summary = shape::revision_summary(
                revision,
                revision
                    .author_id
                    .and_then(|a| authors.get(&a))
                    .map(String::as_str),
                revision.id == stored.revision_id,
            );
            summary["pending"] = json!(Some(revision.id) == pending);
            summary
        })
        .collect();
    Ok(json(StatusCode::OK, &json!({ "items": items })))
}

async fn get_revision(call: &Call) -> Outcome {
    call.no_query()?;
    let ctx = call.ctx();
    let subtype = visible_type(call).await?;
    let id = call.id("id")?;
    let stored = changeable(ctx, call.principal(), &subtype, id, Access::Update).await?;
    let revision_id = call.id("revision")?;
    let revision = ctx
        .entities
        .get_revision(revision_id)
        .await
        .map_err(hidden)?;
    if revision.entity_id != id {
        return Err(ApiError::not_found());
    }
    let revisions = ctx.entities.revisions(id).await.map_err(framework_error)?;
    if ctx
        .entity_access
        .hidden_revisions(call.principal(), &stored, &revisions)
        .await
        .map_err(framework_error)?
        .contains(&revision.id)
    {
        return Err(ApiError::not_found());
    }
    let authors = usernames(ctx, [revision.author_id]).await?;
    let visible = ctx
        .display
        .visible_fields(call.principal(), &stored, &subtype)
        .await
        .map_err(framework_error)?;
    let mut revision = revision;
    revision.fields.retain(|field, _| visible.contains(field));
    let rendered = ctx
        .text
        .rendered_fields(&subtype, &revision.fields)
        .await
        .map_err(framework_error)?;
    Ok(json(
        StatusCode::OK,
        &shape::revision(
            &revision,
            &subtype,
            revision
                .author_id
                .and_then(|a| authors.get(&a))
                .map(String::as_str),
            revision.id == stored.revision_id,
            &rendered,
        ),
    ))
}

/// The move named in a body, if one is (an empty name is none).
pub(super) fn move_request(
    name: Option<&str>,
    note: Option<&str>,
) -> Option<crate::stages::items::MoveRequest> {
    let name = name.map(str::trim).filter(|name| !name.is_empty())?;
    Some(crate::stages::items::MoveRequest::new(
        name,
        note.unwrap_or_default(),
    ))
}

/// `POST /types/{type}/items/{id}/moves`: one of the item's moves, under the admin's checks.
async fn move_item(call: &Call) -> Outcome {
    call.no_query()?;
    let ctx = call.ctx();
    let principal = call.principal();
    let subtype = visible_type(call).await?;
    let id = call.id("id")?;
    changeable(ctx, principal, &subtype, id, Access::Update).await?;
    may_write(principal)?;
    let expected = if_match(&call.headers, true)?.ok_or(Code::PreconditionRequired)?;
    let body: MoveBody = body::decode(&call.body)?;
    let version = crate::stages::items::Version::parse(body.version.as_deref().unwrap_or(""))
        .ok_or_else(|| {
            framework_error(Error::invalid("version", msg!("kernel-api-version-values")))
        })?;
    let request =
        crate::stages::items::MoveRequest::new(body.stage_move, body.note.unwrap_or_default());
    let moved = ctx
        .entity_access
        .make_move(principal, id, expected, version, &request)
        .await
        .map_err(|error| match error {
            Error::Conflict(_) => ApiError::new(Code::PreconditionFailed),
            other => framework_error(other),
        })?;
    let shown = viewable(ctx, principal, &subtype, moved.id)
        .await
        .unwrap_or(moved);
    item_response(ctx, principal, &subtype, &shown, None, &[], StatusCode::OK).await
}

// ---------------------------------------------------------------------------------------
// Files, menus and paths
// ---------------------------------------------------------------------------------------

async fn get_file(call: &Call) -> Outcome {
    call.no_query()?;
    let ctx = call.ctx();
    let id = call.id("id")?;
    let file = ctx.media.files().get(id).await.map_err(hidden)?;
    if !ctx
        .media
        .may_view(ctx, call.principal(), &file)
        .await
        .map_err(framework_error)?
    {
        return Err(ApiError::not_found());
    }
    let view = serde_json::to_value(ctx.media.view(&file))
        .map_err(|error| framework_error(Error::internal(error)))?;
    Ok(json(StatusCode::OK, &view))
}

async fn menus(
    call: &Call,
) -> std::result::Result<BTreeMap<String, Vec<corlith_paths::menu::ResolvedLink>>, ApiError> {
    crate::paths::resolved_menus(call.ctx(), call.principal())
        .await
        .map_err(framework_error)
}

async fn list_menus(call: &Call) -> Outcome {
    call.no_query()?;
    let items: Vec<Value> = menus(call)
        .await?
        .into_iter()
        .map(|(name, links)| json!({ "name": name, "links": links }))
        .collect();
    Ok(json(StatusCode::OK, &json!({ "items": items })))
}

async fn get_menu(call: &Call) -> Outcome {
    call.no_query()?;
    let name = call.param("name").to_owned();
    let links = menus(call)
        .await?
        .remove(&name)
        .ok_or_else(ApiError::not_found)?;
    Ok(json(
        StatusCode::OK,
        &json!({ "name": name, "links": links }),
    ))
}

/// `GET /api/v1/paths/resolve`: what a visit of the caller to `path` in the request's language
/// finds — the same lookups as the site's own (`crate::paths::alias_for_visit`,
/// `crate::paths::redirect_location`): the language's alias (a translation's, only for callers
/// who may view that translation), then the site-wide one, then a redirect; an item the caller
/// may not view, or of a type without pages, answers like an unknown path.
async fn resolve_path(call: &Call) -> Outcome {
    let ctx = call.ctx();
    let principal = call.principal();
    let mut path = None;
    for (key, value) in &call.query {
        match (key.as_str(), &path) {
            (key, _) if super::language::is_language(key) => {}
            ("path", None) => path = Some(value.clone()),
            ("path", Some(_)) => return Err(ApiError::query(msg!("kernel-api-path-once"))),
            _ => {
                return Err(ApiError::query(msg!(
                    "kernel-api-unknown-parameter",
                    key = key
                )));
            }
        }
    }
    let path = path.ok_or_else(|| ApiError::query(msg!("kernel-api-path-required")))?;
    if path.chars().count() > 2048 || !path.starts_with('/') {
        return Err(ApiError::query(msg!("kernel-api-path-shape")));
    }
    let canonical =
        corlith_paths::canonical::canonicalise(&path).ok_or_else(ApiError::not_found)?;
    let (code, _) = crate::language::translation::now(ctx)
        .await
        .map_err(framework_error)?;
    match crate::paths::alias_for_visit(ctx, principal, &canonical, &code)
        .await
        .map_err(framework_error)?
    {
        crate::paths::AliasFound::Hidden => return Err(ApiError::not_found()),
        crate::paths::AliasFound::Item(alias) => {
            // Only items of a type with public pages (content, terms), and only one the
            // caller may view: the same answer as an unknown path otherwise.
            if !ctx.paths.routed().contains(&alias.entity_type) {
                return Err(ApiError::not_found());
            }
            let entity = ctx
                .entity_access
                .load(principal, alias.entity_id, Access::View)
                .await
                .map_err(hidden)?;
            let shown = crate::language::translation::localize(ctx, principal, vec![entity])
                .await
                .map_err(framework_error)?
                .pop()
                .ok_or_else(ApiError::not_found)?;
            let settings = ctx.languages.settings().await.map_err(framework_error)?;
            let stored = ctx
                .entities
                .get_raw(shown.id)
                .await
                .map_err(framework_error)?;
            let language = if shown.language == stored.language {
                crate::language::translation::original_language(&stored, &settings)
            } else {
                shown.language.clone()
            };
            return Ok(served_in(
                json(
                    StatusCode::OK,
                    &json!({
                        "kind": "item",
                        "path": alias.path,
                        "item": shown.id,
                        "entity_type": shown.entity_type,
                        "type": shown.subtype,
                        "language": language,
                    }),
                ),
                [language.as_str()],
            ));
        }
        crate::paths::AliasFound::Nothing => {}
    }
    if let Some(redirect) = ctx
        .paths
        .redirect_at_in(&canonical, &code)
        .await
        .map_err(framework_error)?
    {
        use corlith_paths::store::StoredTarget;
        let location = crate::paths::redirect_location(ctx, principal, &redirect, &code)
            .await
            .map_err(framework_error)?
            .ok_or_else(ApiError::not_found)?;
        let location = match &redirect.target {
            StoredTarget::Path { .. } => corlith_paths::encode(&location),
            StoredTarget::Url { .. } | StoredTarget::Item { .. } => location,
        };
        return Ok(json(
            StatusCode::OK,
            &json!({
                "kind": "redirect",
                "path": canonical,
                "status": redirect.status.code(),
                "location": location,
            }),
        ));
    }
    Err(ApiError::not_found())
}
