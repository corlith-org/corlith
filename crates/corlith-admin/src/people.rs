//! `Admin/People/*`: users, role assignment and the permission matrix. The guards against
//! locking yourself (or everyone) out, and the restricted-permission rules, live in the
//! kernel's `governance` module, which applies them under a site-wide lock.

use std::collections::BTreeMap;

use axum::extract::{Path, Query, State};
use axum::response::Response;
use corlith_auth::{AUTHENTICATED_ROLE, RequestOutcome, SignUp, User, UserQuery, UserStatus};
use corlith_core::{Text, msg};
use corlith_http::session::Session;
use corlith_http::{HttpError, Inertia, Props};
use corlith_kernel::cards;
use corlith_kernel::governance::{self, UserChange, assignable, grant_refusal};
use corlith_kernel::{AppContext, Input, LargeInput, Principal};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::permissions::{ROLE_ADMINISTER, USER_ADMINISTER, USER_VIEW};
use crate::support::{Params, admin, done, offset, parse_id, text};
use crate::view::{Paginated, UserRow};

const INDEX: &str = "/admin/people";
const PERMISSIONS: &str = "/admin/people/permissions";
/// Users per page.
pub const PAGE_SIZE: i64 = 50;
/// What a role administrator must keep to stay on the role pages: the gate's own constant, which
/// the grant tools use too (forty-first review AH3).
pub const KEEP: [&str; 2] = governance::GRANTS_KEEP;
/// What a user administrator must keep when editing their own account: the gate's own constant,
/// which the role tools use too.
pub const KEEP_USERS: [&str; 2] = governance::accounts::ROLES_KEEP;

/// `{ username, email, status, roles, password? }`.
#[derive(Debug, Deserialize)]
pub struct UserInput {
    #[serde(default)]
    username: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    status: UserStatus,
    #[serde(default)]
    roles: Vec<String>,
    #[serde(default)]
    password: Option<String>,
}

impl From<UserInput> for UserChange {
    fn from(input: UserInput) -> Self {
        Self {
            username: input.username,
            email: input.email,
            status: input.status,
            roles: input.roles,
            password: input.password,
        }
    }
}

/// `{ grants, confirm_restricted? }`.
#[derive(Debug, Deserialize)]
pub struct GrantsInput {
    grants: BTreeMap<String, Vec<String>>,
    /// Confirms granting restricted permissions to every signed-in user.
    #[serde(default)]
    confirm_restricted: bool,
}

pub async fn index(
    State(ctx): State<AppContext>,
    principal: Principal,
    Query(params): Query<Params>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, USER_VIEW)?;
    let q = text(&params, "q");
    let offset = offset(&params);
    let list = ctx
        .users
        .list(&UserQuery {
            search: Some(q.clone()),
            limit: PAGE_SIZE,
            offset: i64::try_from(offset).unwrap_or(i64::MAX),
            ..UserQuery::default()
        })
        .await?;
    let ids: Vec<Uuid> = list.users.iter().map(|user| user.id).collect();
    let mut roles = ctx.users.roles_of_many(&ids).await?;
    let cards = cards::card_ids(&ctx, &ids).await?;
    let rows = list
        .users
        .iter()
        .map(|user| {
            let mut row = UserRow::new(user, roles.remove(&user.id).unwrap_or_default(), true);
            row.card = Some(cards.get(&user.id).map(|card| cards::page_path(*card)));
            row
        })
        .collect();
    let users = Paginated::new(
        rows,
        u64::try_from(list.total).unwrap_or_default(),
        PAGE_SIZE.unsigned_abs(),
        offset,
    );
    inertia
        .render(
            "Admin/People/Index",
            Props::new()
                .value("users", users)
                .value("filters", json!({ "q": q }))
                // Whether a pending sign-up's link can be sent again (sign-up is open).
                .value("registration_open", ctx.mail.registration_open()),
        )
        .await
}

async fn form(
    ctx: &AppContext,
    principal: &Principal,
    inertia: Inertia,
    user: Option<UserRow>,
    enrolment_code: Option<&str>,
) -> Result<Response, HttpError> {
    let second_step = match principal.user_id() {
        Some(own) => ctx.users.two_step_status(own).await?.enrolled(),
        None => false,
    };
    let roles: Vec<_> = assignable(&ctx.roles.list().await?)
        .map(|role| json!({ "name": role.name, "label": role.label }))
        .collect();
    inertia
        .render(
            "Admin/People/Form",
            Props::new()
                .value("user", user)
                .value("roles", roles)
                .value(
                    "can_reset_two_step",
                    principal.can(corlith_auth::TWO_STEP_RESET),
                )
                .value("second_step", second_step)
                .value("enrolment_code", enrolment_code),
        )
        .await
}

pub async fn create_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, USER_ADMINISTER)?;
    form(&ctx, &principal, inertia, None, None).await
}

pub async fn edit_form(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, USER_ADMINISTER)?;
    let user = ctx.users.get(parse_id(&id)?).await?;
    person(&ctx, &principal, inertia, &user, None).await
}

/// The form of `user`, with the enrolment code this request made for the account, if it did:
/// shown in this one response. The caller has asked for [`USER_ADMINISTER`].
pub(crate) async fn person(
    ctx: &AppContext,
    principal: &Principal,
    inertia: Inertia,
    user: &User,
    enrolment_code: Option<&str>,
) -> Result<Response, HttpError> {
    let roles = ctx.users.roles_of(user.id).await?;
    let mut row = UserRow::new(user, roles, false);
    row.two_step_enrolled = Some(ctx.users.two_step_status(user.id).await?.enrolled());
    row.two_step_required = Some(ctx.users.two_step_required(user.id).await?);
    row.lent_roles = Some(ctx.users.loans_of(user.id).await?);
    form(ctx, principal, inertia, Some(row), enrolment_code).await
}

pub async fn create(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, USER_ADMINISTER)?;
    let input: UserInput = input.parse()?;
    let user = governance::create_user(&ctx, &principal.actor(), input.into()).await?;
    done(
        &inertia,
        &session,
        msg!("admin-people-created", name = user.username),
        INDEX,
    )
    .await
}

pub async fn update(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
    input: Input,
) -> Result<Response, HttpError> {
    admin(&principal, USER_ADMINISTER)?;
    let input: UserInput = input.parse()?;
    let id = parse_id(&id)?;
    let user =
        governance::update_user(&ctx, &principal.actor(), id, input.into(), &KEEP_USERS).await?;
    done(
        &inertia,
        &session,
        msg!("admin-people-saved", name = user.username),
        INDEX,
    )
    .await
}

pub async fn delete(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, USER_ADMINISTER)?;
    let target = governance::delete_user(&ctx, &principal.actor(), parse_id(&id)?).await?;
    done(
        &inertia,
        &session,
        msg!("admin-people-deleted", name = target.username),
        INDEX,
    )
    .await
}

pub async fn permissions(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
) -> Result<Response, HttpError> {
    admin(&principal, ROLE_ADMINISTER)?;
    let matrix = ctx.roles.matrix().await?;
    let roles: Vec<_> = matrix
        .roles
        .iter()
        .map(|role| json!({ "name": role.name, "label": role.label, "is_admin": role.is_admin }))
        .collect();
    let permissions: Vec<_> = matrix
        .permissions
        .iter()
        .map(|p| {
            // Role name -> why this permission can never be granted to it.
            let unavailable: BTreeMap<&str, String> = matrix
                .roles
                .iter()
                .filter_map(|role| {
                    let refusal = grant_refusal(&role.name, p)?;
                    Some((
                        role.name.as_str(),
                        corlith_core::Text::from(refusal).current(),
                    ))
                })
                .collect();
            // The title shown may come from a catalogue or an override; what was declared (the
            // manifest's or the framework's English, which the install review showed) is shown
            // beside it, with the permission's key (seventeenth review H6).
            let named = crate::permissions::PermissionName::of(p);
            json!({
                "id": named.id, "title": named.title, "declared_title": named.declared_title,
                "description": p.description,
                "restricted": p.restricted, "provider": p.provider,
                "unavailable": unavailable,
            })
        })
        .collect();
    inertia
        .render(
            "Admin/People/Permissions",
            Props::new()
                .value("roles", roles)
                .value("permissions", permissions)
                .value("grants", matrix.grants)
                .value("confirm_restricted_roles", [AUTHENTICATED_ROLE]),
        )
        .await
}

pub async fn save_permissions(
    State(ctx): State<AppContext>,
    principal: Principal,
    inertia: Inertia,
    session: Session,
    input: LargeInput,
) -> Result<Response, HttpError> {
    admin(&principal, ROLE_ADMINISTER)?;
    let input: GrantsInput = input.parse()?;
    governance::save_grants(
        &ctx,
        &principal.actor(),
        input.grants,
        input.confirm_restricted,
        &KEEP,
    )
    .await?;
    done(
        &inertia,
        &session,
        msg!("admin-people-permissions-saved"),
        PERMISSIONS,
    )
    .await
}

/// Send a pending sign-up a fresh verification link, through the same request path as the
/// public form (`AccountRequests`), audited as `user.resend_verification`. Only while
/// sign-up is open: a closed site sends no sign-up mail.
pub async fn resend_verification(
    State(ctx): State<AppContext>,
    principal: Principal,
    Path(id): Path<String>,
    inertia: Inertia,
    session: Session,
) -> Result<Response, HttpError> {
    admin(&principal, USER_ADMINISTER)?;
    let user = ctx.users.get(parse_id(&id)?).await?;
    if user.status != UserStatus::Pending {
        return Err(corlith_core::Error::conflict(
            Text::from(msg!("admin-people-link-pending-only")).current(),
        )
        .into());
    }
    if !ctx.mail.registration_open() {
        return Err(corlith_core::Error::conflict(
            Text::from(msg!("admin-people-link-sign-up-closed")).current(),
        )
        .into());
    }
    let requests = ctx.mail.requests()?;
    let parts = inertia.parts();
    let ip = corlith_kernel::client::request_client_ip(&ctx, &parts.extensions, &parts.headers);
    let outcome = governance::run_user_action(
        &ctx,
        &principal.actor(),
        governance::USER_RESEND_VERIFICATION,
        &user,
        json!({}),
        || requests.request_registration(SignUp::new(user.email.clone()), ip),
        |outcome| json!({ "outcome": format!("{outcome:?}") }),
    )
    .await?;
    let message = match outcome {
        RequestOutcome::Throttled { .. } => msg!("admin-people-link-throttled"),
        _ => msg!("admin-people-link-sent", email = user.email),
    };
    done(&inertia, &session, message, INDEX).await
}
