//! Account cards (`corlith_kernel::cards`): the card form of an account (`Admin/People/Card`,
//! one's own at [`OWN`] and anyone's from the people pages), the site's card settings
//! (`Admin/People/CardSettings`) and the public card page (`Site/Card`, `/cards/<card id>`,
//! never indexed by search engines).
//!
//! Every reader and writer goes through the kernel module's rules: what a viewer may see of a
//! card (`cards::seen`), who may change one (`cards::save`: one's own with `cards.edit_own`,
//! someone else's with `user.administer`, the takeover rule and the step-up). The form never
//! shows or takes the account's sign-in details: those are the person form's, through the
//! authority gate.

use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_core::{Error, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::cards::{self, Audience, CardSettings, Consent, Pages};
use corlith_kernel::pages::{PageRequest, Tag};
use corlith_kernel::paths::{self, LayoutPage};
use corlith_kernel::{AppContext, Input, Principal};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::content::{EntityInput, entry_form_prop, offered_fields, requested_form, stale};
use crate::permissions::USER_ADMINISTER;
use crate::presented::{fields_by_id, finish, trees_of};
use crate::site::{base_metadata, json as to_json, object, respond};
use crate::support::{Params, admin, done, parse_id};
use crate::view::{SubtypeView, entity_errors, entity_view};

/// One's own card.
pub const OWN: &str = "/admin/account/card";
/// The card settings.
pub const SETTINGS: &str = "/admin/people/cards";

fn person_path(account: Uuid) -> String {
    format!("/admin/people/{}/card", account.hyphenated())
}

// ---------------------------------------------------------------------------------------
// The form
// ---------------------------------------------------------------------------------------

/// `Admin/People/Card` for `account`: the card subtype, the card as stored (when it exists),
/// the entry form, what the inputs need (formats, files, uploads, terms), each field's
/// audience, the terms a save of one's own card agrees to (and whether the account's
/// recorded consent is behind them), whether one may turn the card on, and the card's public
/// address (when it is public). One's own card is always edited in the default entry form:
/// an entry form decides no access (eighteenth review J11).
async fn form(
    ctx: &AppContext,
    principal: &Principal,
    inertia: Inertia,
    account: &corlith_auth::User,
    own: bool,
    params: &Params,
) -> Result<Response, HttpError> {
    let subtype = cards::subtype(ctx).await?;
    let card = cards::card_with_consent(ctx, account.id).await?;
    let stored = card.as_ref().map(|(card, _)| card);
    let settings = cards::settings(ctx).await?;
    let form_name = if own {
        corlith_display::DEFAULT_FORM.to_owned()
    } else {
        requested_form(params)
    };
    let entry_form = entry_form_prop(ctx, principal, &subtype, stored, &form_name).await?;
    let offered = Consent::offered(&settings, &subtype);
    let behind = card
        .as_ref()
        .is_some_and(|(_, consent)| consent.behind(&settings, &subtype));
    let (entity, media, public) = match &card {
        Some((stored, consent)) => {
            let entity = ctx
                .display
                .restrict(principal, stored, stored, &subtype)
                .await?;
            let media = ctx.media.page_media(&subtype, &entity.fields).await?;
            let user = ctx.users.get(account.id).await?;
            let public = cards::is_public(ctx, &settings, &user, stored, consent).await?;
            (
                Some(entity_view(ctx, &entity).await?),
                media.files,
                public.then(|| cards::page_path(stored.id)),
            )
        }
        None => (None, Map::new(), None),
    };
    let audiences: Map<String, Value> = subtype
        .fields
        .iter()
        .map(|field| {
            (
                field.name.to_string(),
                json!(settings.audience(field.name.as_str())),
            )
        })
        .collect();
    let props = Props::new()
        .value(
            "account",
            json!({ "id": account.id, "username": account.username }),
        )
        .value("own", own)
        .value(
            "action",
            if own {
                OWN.to_owned()
            } else {
                person_path(account.id)
            },
        )
        .value(
            "subtype",
            SubtypeView::from(&ctx.display.shown_subtype(&subtype).await),
        )
        .value("entity", entity)
        .value("entry_form", entry_form.clone())
        .value(
            "terms",
            crate::terms::form_terms(ctx, principal, &subtype, &entry_form).await?,
        )
        .value("text_formats", ctx.text.choices(principal).await?)
        .value("media", media)
        .value("upload", crate::media::upload_rules(ctx, principal))
        .value(
            "card_settings",
            json!({
                "pages": settings.pages,
                "bylines": settings.bylines,
                "audiences": audiences,
                "terms": offered,
                "consent_behind": behind,
            }),
        )
        .value(
            "can_publish",
            own && principal.can(cards::CARDS_PUBLISH_OWN),
        )
        .value("public_url", public);
    inertia.render("Admin/People/Card", props).await
}

/// `{ agreed? }`: the terms one's own card form showed (`card_settings.terms`).
#[derive(Debug, Deserialize)]
struct AgreedInput {
    #[serde(default)]
    agreed: Option<Consent>,
}

/// Save the submitted card of `account` and go back to `to`.
async fn save(
    ctx: &AppContext,
    principal: &Principal,
    account: Uuid,
    inertia: &Inertia,
    session: &Session,
    input: Input,
    to: &str,
) -> Result<Response, HttpError> {
    let own = principal.user_id() == Some(account);
    let agreed = if own {
        input.parse::<AgreedInput>()?.agreed
    } else {
        None
    };
    let input: EntityInput = input.parse()?;
    let form_name = if own {
        corlith_display::DEFAULT_FORM.to_owned()
    } else {
        input.form_name()
    };
    let (mut edit, revision) = input.edit();
    let subtype = cards::subtype(ctx).await?;
    let stored = cards::card_of(ctx, account).await?;
    edit.fields = offered_fields(
        ctx,
        principal,
        &subtype,
        stored.as_ref(),
        &form_name,
        std::mem::take(&mut edit.fields),
    )
    .await
    .map_err(entity_errors)?;
    let revision = match revision.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(revision) => Some(
            Uuid::parse_str(revision)
                .map_err(|_| Error::invalid("revision_id", msg!("admin-not-a-revision-id")))?,
        ),
    };
    let saved = cards::save(
        ctx,
        principal,
        &principal.actor(),
        account,
        revision,
        edit,
        agreed,
    )
    .await
    .map_err(|error| match error {
        // A stale revision (the only conflict of an existing card's save).
        Error::Conflict(_) if stored.is_some() => Error::invalid("revision_id", stale()),
        other => entity_errors(other),
    })?;
    done(
        inertia,
        session,
        msg!("admin-cards-saved", name = saved.title),
        to,
    )
    .await
}

/// One's own card: any signed-in account with `cards.edit_own`, whether or not it holds
/// `admin.access` (the account menu links it for those who do; others open its address).
pub async fn own_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    principal.require(cards::CARDS_EDIT_OWN)?;
    let user = ctx.users.get(account).await?;
    form(&ctx, &principal, inertia, &user, true, &params).await
}

pub async fn own_save(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    principal.require(cards::CARDS_EDIT_OWN)?;
    save(&ctx, &principal, account, &inertia, &session, input, OWN).await
}

/// Someone's card, from the people pages (`user.administer`; the save adds the takeover rule
/// and the step-up).
pub async fn person_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, USER_ADMINISTER)?;
    let user = ctx.users.get(parse_id(&id)?).await?;
    let own = principal.user_id() == Some(user.id);
    form(&ctx, &principal, inertia, &user, own, &params).await
}

pub async fn person_save(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, USER_ADMINISTER)?;
    let account = parse_id(&id)?;
    save(
        &ctx,
        &principal,
        account,
        &inertia,
        &session,
        input,
        &person_path(account),
    )
    .await
}

// ---------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------

/// `Admin/People/CardSettings`: whose cards are public, bylines, each field's audience.
pub async fn settings_page(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, cards::CARDS_ADMINISTER)?;
    let settings = cards::settings(&ctx).await?;
    let subtype = ctx
        .display
        .shown_subtype(&cards::subtype(&ctx).await?)
        .await;
    let fields: Vec<Value> = subtype
        .fields
        .iter()
        .map(|field| {
            json!({
                "name": field.name,
                "label": field.label,
                "audience": settings.audience(field.name.as_str()),
            })
        })
        .collect();
    inertia
        .render(
            "Admin/People/CardSettings",
            Props::new()
                .value("pages", settings.pages)
                .value("bylines", settings.bylines)
                .value("fields", fields),
        )
        .await
}

/// `{ pages, bylines, fields: { <name>: audience } }`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsInput {
    pages: Pages,
    #[serde(default)]
    bylines: bool,
    #[serde(default)]
    fields: std::collections::BTreeMap<String, Audience>,
}

pub async fn save_settings(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, cards::CARDS_ADMINISTER)?;
    let input: SettingsInput = input.parse()?;
    cards::save_settings(
        &ctx,
        &principal.actor(),
        CardSettings {
            pages: input.pages,
            bylines: input.bylines,
            fields: input.fields,
        },
    )
    .await?;
    done(
        &inertia,
        &session,
        msg!("admin-cards-settings-saved"),
        SETTINGS,
    )
    .await
}

// ---------------------------------------------------------------------------------------
// The public page
// ---------------------------------------------------------------------------------------

/// `Site/Card`: a card as the visitor may see it, through its `full` presentation. Anything
/// else — an unknown id, an id that is no card, a card that is not for this visitor — is the
/// same "not found". Cached for anonymous visitors like every public page (keyed by the
/// shared change counter, which every card save, settings change and account change moves).
pub async fn page(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    let id = parse_id(&id)?;
    let request = PageRequest {
        name: "site.card",
        path: cards::page_path(id),
        query: String::new(),
    };
    let page = ctx
        .pages
        .render(&principal, &request, || async {
            let not_found = || corlith_core::Error::not_found("page");
            let seen = cards::seen(&ctx, &principal, id)
                .await?
                .ok_or_else(not_found)?;
            let subtype = cards::subtype(&ctx).await?;
            let stored = ctx.entities.get_raw(id).await?;
            let presented = corlith_kernel::presented::present_as(
                &ctx,
                &principal,
                &seen.card,
                &stored,
                &subtype,
                corlith_display::FULL,
            )
            .await?;
            let mut metadata = base_metadata(&ctx)?
                .merged(&presented.media.metadata())
                .with_tag(Tag::entity(&subtype.entity_type, id))
                .with_tag(Tag::config(&corlith_entity::Subtype::config_name(
                    &subtype.entity_type,
                    &subtype.name,
                ))?);
            for tag in cards::tags()? {
                metadata = metadata.with_tag(tag);
            }
            let props = object([
                (
                    "card",
                    json!({ "id": id, "title": presented.entity.title, "fields": presented.entity.fields }),
                ),
                ("display", to_json(&presented.tree)?),
                ("media", Value::Object(presented.media.files)),
            ]);
            Ok((props, metadata))
        })
        .await?;
    let mut page = page;
    let (markup, urls) = finish(
        &ctx,
        &trees_of(page.props.get("display")),
        &fields_by_id(page.props.get("card")),
    )
    .await?;
    page.props.insert("markup".to_owned(), markup);
    page.props.insert("urls".to_owned(), urls);
    let path = cards::page_path(id);
    let title = page
        .props
        .get("card")
        .and_then(|card| card.get("title"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let layout = paths::layout(
        &ctx,
        &principal,
        LayoutPage::Page {
            path: &path,
            title: &title,
        },
    )
    .await?;
    let mut layout = layout;
    // Self-published pages are not offered to search engines (eighteenth review J5).
    if let Some(meta) = layout.get_mut("meta").and_then(Value::as_object_mut) {
        meta.insert("noindex".to_owned(), Value::Bool(true));
    }
    page.props.insert("layout".to_owned(), layout);
    let mut response = respond(inertia, "Site/Card", page).await?;
    response.headers_mut().insert(
        "x-robots-tag",
        axum::http::HeaderValue::from_static("noindex, nofollow"),
    );
    Ok(response)
}
