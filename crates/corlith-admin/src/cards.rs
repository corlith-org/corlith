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
//!
//! **Languages.** Once a card is saved, the form switches between its language and the site's
//! others (`?language=<code>`): in another language it edits the card's translation there —
//! its display name and per-language fields only (`cards::save_translation`, the same rules),
//! and removes it (`DELETE`, `cards::delete_translation`).

use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_core::{Error, msg};
use corlith_entity::Entity;
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::cards::{self, Audience, CardSettings, Consent, Pages};
use corlith_kernel::pages::{PageRequest, Tag};
use corlith_kernel::paths::{self, LayoutPage};
use corlith_kernel::{AppContext, Input, LargeInput, Principal};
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
/// Where the form of one's own card uploads files ([`crate::media::own_card_upload`]).
pub const OWN_FILES: &str = "/admin/account/card/files";
/// The card settings.
pub const SETTINGS: &str = "/admin/people/cards";

fn person_path(account: Uuid) -> String {
    format!("/admin/people/{}/card", account.hyphenated())
}

/// `path` for the card's translation into `code` (`None`: the card itself).
fn in_language(path: &str, code: Option<&str>) -> String {
    match code {
        Some(code) => format!("{path}?language={code}"),
        None => path.to_owned(),
    }
}

/// The language the form edits: the card's translation into `?language=` when it names another
/// language of the site and the card exists (anything else that names a language is not
/// found); `None` for the card itself.
async fn translating(
    ctx: &AppContext,
    card: Option<&Entity>,
    params: &Params,
) -> Result<Option<String>, HttpError> {
    let Some(code) = params.get("language").filter(|code| !code.is_empty()) else {
        return Ok(None);
    };
    let settings = ctx.languages.settings().await?;
    let own = card.map_or_else(
        || settings.default.clone(),
        |card| cards::card_language(card, &settings),
    );
    if *code == own {
        return Ok(None);
    }
    match card {
        Some(_) if settings.language(code).is_some() => Ok(Some(code.clone())),
        _ => Err(Error::not_found("page").into()),
    }
}

/// The card's translation into `code` as the form starts from it: the stored one, or a new one
/// holding the card's name and per-language values (as the principal may see them).
async fn translation_draft(
    ctx: &AppContext,
    principal: &Principal,
    card: &Entity,
    code: &str,
) -> corlith_core::Result<(Entity, bool)> {
    if let Some(stored) = cards::translation_in(ctx, card, code).await? {
        return Ok((stored, true));
    }
    let subtype = cards::subtype(ctx).await?;
    let mut draft = ctx
        .display
        .restrict(principal, card, card, &subtype)
        .await?;
    draft
        .fields
        .retain(|name, _| subtype.field(name).is_some_and(|field| field.per_language));
    draft.translation_of = Some(card.id);
    draft.language = code.to_owned();
    draft.status = false;
    Ok((draft, false))
}

/// The language switcher of a saved card: its own language, then the site's others, each with
/// whether the card has a translation there.
async fn languages_prop(
    ctx: &AppContext,
    card: Option<&Entity>,
    current: Option<&str>,
) -> Result<Value, HttpError> {
    let Some(card) = card else {
        return Ok(json!([]));
    };
    let settings = ctx.languages.settings().await?;
    if settings.languages.len() < 2 {
        return Ok(json!([]));
    }
    let own = cards::card_language(card, &settings);
    let translated: Vec<String> = cards::translations(ctx, card)
        .await?
        .into_iter()
        .map(|translation| translation.language)
        .collect();
    let mut out = Vec::new();
    for language in &settings.languages {
        let original = language.code == own;
        out.push(json!({
            "code": language.code,
            "name": language.name,
            "dir": language.direction.as_str(),
            "original": original,
            "translated": original || translated.contains(&language.code),
            "current": current.map_or(original, |code| code == language.code),
        }));
    }
    Ok(Value::Array(out))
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
    let code = translating(ctx, stored, params).await?;
    let settings = cards::settings(ctx).await?;
    let form_name = if own {
        corlith_display::DEFAULT_FORM.to_owned()
    } else {
        requested_form(params)
    };
    // In another language: the card's translation there, whose form offers its per-language
    // fields only.
    let draft = match (&code, stored) {
        (Some(code), Some(card)) => Some(translation_draft(ctx, principal, card, code).await?),
        _ => None,
    };
    let edited = match &draft {
        Some((translation, _)) => Some(translation),
        None => stored,
    };
    let entry_form = entry_form_prop(ctx, principal, &subtype, edited, &form_name).await?;
    let offered = Consent::offered(&settings, &subtype);
    let behind = card
        .as_ref()
        .is_some_and(|(_, consent)| consent.behind(&settings, &subtype));
    let (entity, media, public) = match &card {
        Some((stored, consent)) => {
            let shown = edited.unwrap_or(stored);
            let entity = ctx
                .display
                .restrict(principal, shown, shown, &subtype)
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
    let base = if own {
        OWN.to_owned()
    } else {
        person_path(account.id)
    };
    let language = match &code {
        Some(code) => {
            let languages = ctx.languages.settings().await?;
            let language = languages.language(code);
            json!({
                "code": code,
                "name": language.map_or_else(|| code.clone(), |language| language.name.clone()),
                "dir": language.map_or("ltr", |language| language.direction.as_str()),
                "saved": draft.as_ref().is_some_and(|(_, saved)| *saved),
            })
        }
        None => Value::Null,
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
        .value("action", in_language(&base, code.as_deref()))
        .value("base", base.clone())
        .value("translation", language)
        .value(
            "languages",
            languages_prop(ctx, stored, code.as_deref()).await?,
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
        .value(
            "upload",
            crate::media::card_upload_rules(ctx, principal, own),
        )
        .value("kept_versions", cards::KEPT_REVISIONS.saturating_sub(1))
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
            own && code.is_none() && principal.can(cards::CARDS_PUBLISH_OWN),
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

/// How a card form is answered: through the page and the session, back to the form's address
/// (`to`, in the card's own language).
struct Reply<'a> {
    inertia: &'a Inertia,
    session: &'a Session,
    to: &'a str,
}

/// Save the submitted card of `account` (or its translation, `?language=`) and go back to the
/// form (in the same language).
async fn save(
    ctx: &AppContext,
    principal: &Principal,
    account: Uuid,
    reply: &Reply<'_>,
    input: LargeInput,
    params: &Params,
) -> Result<Response, HttpError> {
    let stored = cards::card_of(ctx, account).await?;
    if let Some(code) = translating(ctx, stored.as_ref(), params).await? {
        let card = stored.ok_or_else(|| Error::not_found("page"))?;
        return save_translation(ctx, principal, account, reply, input, &card, &code).await;
    }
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
        reply.inertia,
        reply.session,
        msg!("admin-cards-saved", name = saved.title),
        reply.to,
    )
    .await
}

/// Save the submitted translation of `account`'s `card` into `code`.
async fn save_translation(
    ctx: &AppContext,
    principal: &Principal,
    account: Uuid,
    reply: &Reply<'_>,
    input: LargeInput,
    card: &Entity,
    code: &str,
) -> Result<Response, HttpError> {
    let input: EntityInput = input.parse()?;
    let form_name = if principal.user_id() == Some(account) {
        corlith_display::DEFAULT_FORM.to_owned()
    } else {
        input.form_name()
    };
    let (mut edit, revision) = input.edit();
    let subtype = cards::subtype(ctx).await?;
    let (draft, saved) = translation_draft(ctx, principal, card, code).await?;
    // Held to the translation's form: its per-language fields only.
    edit.fields = offered_fields(
        ctx,
        principal,
        &subtype,
        Some(&Entity {
            fields: if saved {
                draft.fields.clone()
            } else {
                Map::new()
            },
            ..draft
        }),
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
    let written = cards::save_translation(
        ctx,
        principal,
        &principal.actor(),
        account,
        code,
        revision,
        edit,
    )
    .await
    .map_err(|error| match error {
        Error::Conflict(_) if saved => Error::invalid("revision_id", stale()),
        other => entity_errors(other),
    })?;
    done(
        reply.inertia,
        reply.session,
        msg!("admin-cards-saved", name = written.title),
        &in_language(reply.to, Some(code)),
    )
    .await
}

/// Remove the translation of `account`'s card named by `?language=`, then the card's form.
async fn delete_translation(
    ctx: &AppContext,
    principal: &Principal,
    account: Uuid,
    reply: &Reply<'_>,
    params: &Params,
) -> Result<Response, HttpError> {
    let stored = cards::card_of(ctx, account).await?;
    let code = translating(ctx, stored.as_ref(), params)
        .await?
        .ok_or_else(|| Error::not_found("page"))?;
    cards::delete_translation(ctx, principal, &principal.actor(), account, &code).await?;
    done(
        reply.inertia,
        reply.session,
        msg!("admin-cards-translation-removed"),
        reply.to,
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
    Query(params): Query<Params>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    // A second line: the cards module asks the same.
    principal.require(cards::CARDS_EDIT_OWN)?;
    let reply = Reply {
        inertia: &inertia,
        session: &session,
        to: OWN,
    };
    save(&ctx, &principal, account, &reply, input, &params).await
}

/// Remove a translation of one's own card (`?language=`).
pub async fn own_delete_translation(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    let account = principal.user_id().ok_or(Error::Unauthenticated)?;
    // A second line: the cards module asks the same.
    principal.require(cards::CARDS_EDIT_OWN)?;
    let reply = Reply {
        inertia: &inertia,
        session: &session,
        to: OWN,
    };
    delete_translation(&ctx, &principal, account, &reply, &params).await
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
    Query(params): Query<Params>,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    // Before the id is looked at. A second line: the gate asks for `user.administer`, too
    // (`governance::run_account_action`).
    admin(&principal, USER_ADMINISTER)?;
    let account = parse_id(&id)?;
    let to = person_path(account);
    let reply = Reply {
        inertia: &inertia,
        session: &session,
        to: &to,
    };
    save(&ctx, &principal, account, &reply, input, &params).await
}

/// Remove a translation of someone's card (`?language=`; the save's rules).
pub async fn person_delete_translation(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    Query(params): Query<Params>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    // Before the id is looked at. A second line: the gate asks for `user.administer`, too
    // (`governance::run_account_action`).
    admin(&principal, USER_ADMINISTER)?;
    let account = parse_id(&id)?;
    let to = person_path(account);
    let reply = Reply {
        inertia: &inertia,
        session: &session,
        to: &to,
    };
    delete_translation(&ctx, &principal, account, &reply, &params).await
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
    // A second line: the cards module asks for `cards.administer`, too.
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
        page: corlith_kernel::pages::CachedPage::Card,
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
