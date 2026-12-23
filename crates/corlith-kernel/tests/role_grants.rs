//! A role's grants changed one permission at a time (`governance::change_grants`, behind the
//! `role.grant` and `role.revoke` tools): the gate's own step-up and the permission page's
//! rules hold whoever calls it, on every backend.

use corlith_auth::{NewUser, User};
use corlith_core::Error;
use corlith_db::Db;
use corlith_kernel::governance::{self, Actor, AuditQuery, Bearer, Origin, STEP_UP_FIELD, actions};
use corlith_kernel::{App, AppBuilder, AppContext};

const PASSWORD: &str = "correct horse battery staple";

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
}

async fn account(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            user.id,
            roles.iter().copied(),
        )
        .await
        .expect("roles");
    user
}

async fn role(ctx: &AppContext, name: &str, permissions: &[&str]) {
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        corlith_auth::NewRole {
            name: name.to_owned(),
            label: name.to_owned(),
            position: 0,
            is_admin: false,
        },
    )
    .await
    .expect("role");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            name,
            permissions.iter().copied(),
        )
        .await
        .expect("grants");
}

async fn grant_records(ctx: &AppContext) -> u64 {
    governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some(actions::ROLE_GRANTS.name().to_owned()),
            limit: 1,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .total
}

fn owned(permissions: &[&str]) -> Vec<String> {
    permissions.iter().map(|p| (*p).to_owned()).collect()
}

/// The gate asks for the step-up itself: a session that has not confirmed it is its account
/// changes no grant, whatever the tool's executor decided; and the permission page's rules hold
/// a limited actor — it grants only what it holds.
#[corlith_db::test]
async fn a_grant_change_needs_the_step_up_and_the_pages_rules(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let root = account(ctx, "root", &["administrator"]).await;
    role(ctx, "editor", &["admin.access"]).await;
    let before = grant_records(ctx).await;
    let session = Actor::user(root.id)
        .from_origin(Origin::testing(Bearer::Session, false).with_session("0123456789abcdef"));
    let refused = governance::change_grants(
        ctx,
        &session,
        "editor",
        &owned(&["content.view_published"]),
        &[],
        false,
    )
    .await;
    assert!(
        matches!(&refused, Err(Error::Validation(errors)) if !errors.get(STEP_UP_FIELD).is_empty()),
        "{refused:?}"
    );
    // A limited actor holding role administration but not what it grants.
    role(ctx, "role_admins", &["admin.access", "role.administer"]).await;
    let limited = account(ctx, "rolf", &["role_admins"]).await;
    let refused = governance::change_grants(
        ctx,
        &Actor::unattended(limited.id),
        "editor",
        &owned(&["content.view_unpublished"]),
        &[],
        false,
    )
    .await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    assert_eq!(
        ctx.roles.permissions_of("editor").await.expect("grants"),
        ["admin.access"]
    );
    assert_eq!(grant_records(ctx).await, before, "nothing was recorded");
    // A role that does not exist.
    let missing = governance::change_grants(
        ctx,
        &Actor::testing_operator(),
        "nobody",
        &owned(&["admin.access"]),
        &[],
        false,
    )
    .await;
    assert!(matches!(missing, Err(Error::NotFound(_))), "{missing:?}");
}

/// The operator grants and revokes: one `role.grants` record each, naming what changed; asking
/// for what is already so changes and records nothing.
#[corlith_db::test]
async fn a_grant_change_is_recorded_once_and_only_when_it_changes(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "editor", &["admin.access"]).await;
    let before = grant_records(ctx).await;
    let operator = Actor::testing_operator();
    let (grants, changed) = governance::change_grants(
        ctx,
        &operator,
        "editor",
        &owned(&["content.view_published"]),
        &[],
        false,
    )
    .await
    .expect("granted");
    assert!(changed);
    assert_eq!(grants, ["admin.access", "content.view_published"]);
    let (grants, changed) = governance::change_grants(
        ctx,
        &operator,
        "editor",
        &owned(&["content.view_published"]),
        &[],
        false,
    )
    .await
    .expect("already granted");
    assert!(!changed);
    assert_eq!(grants, ["admin.access", "content.view_published"]);
    let (grants, changed) = governance::change_grants(
        ctx,
        &operator,
        "editor",
        &[],
        &owned(&["admin.access"]),
        false,
    )
    .await
    .expect("revoked");
    assert!(changed);
    assert_eq!(grants, ["content.view_published"]);
    assert_eq!(grant_records(ctx).await, before + 2);
    let newest = governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some(actions::ROLE_GRANTS.name().to_owned()),
            limit: 1,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
    .remove(0);
    assert_eq!(
        newest.summary["revoked"],
        serde_json::json!(["admin.access"])
    );
    assert_eq!(newest.target, "editor");
}

/// Forty-first review AH1 (exploit): granting to or revoking from an administrator role reported
/// a change (`changed: true`) though nothing was written or recorded. It is refused, through the
/// gate and through the tools, and the stored grants and the audit log are as they were.
#[corlith_db::test]
async fn ah1_an_administrator_role_is_refused_not_reported_changed(db: Db) {
    use corlith_kernel::tools::{self, Flags, Invoker, OperatorKey};
    let app = app(db).await;
    let ctx = app.context();
    let before = grant_records(ctx).await;
    let stored = ctx
        .roles
        .permissions_of("administrator")
        .await
        .expect("grants");
    let operator = Actor::testing_operator();
    for (add, remove) in [
        (owned(&["user.administer"]), Vec::new()),
        (Vec::new(), owned(&["user.administer"])),
    ] {
        let refused =
            governance::change_grants(ctx, &operator, "administrator", &add, &remove, false).await;
        assert!(
            matches!(&refused, Err(Error::Validation(errors)) if !errors.get("role").is_empty()),
            "{refused:?}"
        );
    }
    let invoker = Invoker::operator(&OperatorKey::testing());
    for tool in ["role.grant", "role.revoke"] {
        let ran = tools::run(
            ctx,
            &invoker,
            tool,
            serde_json::json!({ "role": "administrator", "permissions": ["user.administer"] }),
            Flags::default(),
        )
        .await;
        assert!(
            matches!(&ran, Err(Error::Validation(errors)) if !errors.get("role").is_empty()),
            "{tool}: {ran:?}"
        );
    }
    assert_eq!(
        ctx.roles
            .permissions_of("administrator")
            .await
            .expect("grants"),
        stored
    );
    assert_eq!(grant_records(ctx).await, before, "nothing was recorded");
    // The other direction: an ordinary role still changes and reports it.
    role(ctx, "editor", &[]).await;
    let (grants, changed) = governance::change_grants(
        ctx,
        &operator,
        "editor",
        &owned(&["admin.access"]),
        &[],
        false,
    )
    .await
    .expect("granted");
    assert!(changed);
    assert_eq!(grants, ["admin.access"]);
    assert_eq!(grant_records(ctx).await, before + 1);
}

/// Forty-first review AH3 (exploit): the tool's grant change left out the permission page's
/// self-lock-out rule — a limited role administrator could revoke `admin.access` from the role
/// it holds itself (`role.administer` is restricted: only administrators revoke it, by another
/// rule). It is the page's rule, whole: refused; and revoking a permission it does not need to
/// keep is not.
#[corlith_db::test]
async fn ah3_a_limited_role_administrator_cannot_lock_itself_out(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    account(ctx, "root", &["administrator"]).await;
    role(
        ctx,
        "role_admins",
        &["admin.access", "role.administer", "content.view_published"],
    )
    .await;
    let limited = account(ctx, "rolf", &["role_admins"]).await;
    let actor = Actor::unattended(limited.id);
    let before = grant_records(ctx).await;
    for permission in ["admin.access"] {
        let refused = governance::change_grants(
            ctx,
            &actor,
            "role_admins",
            &[],
            &owned(&[permission]),
            false,
        )
        .await;
        assert!(
            matches!(&refused, Err(Error::Validation(errors)) if !errors.get("grants").is_empty()),
            "{permission}: {refused:?}"
        );
    }
    assert_eq!(grant_records(ctx).await, before, "nothing was recorded");
    let (grants, changed) = governance::change_grants(
        ctx,
        &actor,
        "role_admins",
        &[],
        &owned(&["content.view_published"]),
        false,
    )
    .await
    .expect("a permission it need not keep");
    assert!(changed);
    assert_eq!(grants, ["admin.access", "role.administer"]);
}

/// Forty-first review AH3 (exploit): a grant change that would change nothing answered with the
/// role's grants before any authority was read — an actor with none, or without role
/// administration, learned any role's grants and whether a role exists. It is refused first;
/// the operator's no-op is still answered.
#[corlith_db::test]
async fn ah3_a_no_op_is_answered_only_to_a_role_administrator(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "editor", &["admin.access"]).await;
    let plain = account(ctx, "plain", &[]).await;
    for actor in [
        Actor::unattended(uuid::Uuid::now_v7()),
        Actor::unattended(plain.id),
    ] {
        for role in ["editor", "nobody"] {
            let refused =
                governance::change_grants(ctx, &actor, role, &owned(&["admin.access"]), &[], false)
                    .await;
            assert!(
                matches!(refused, Err(Error::AccessDenied(_))),
                "{role}: {refused:?}"
            );
        }
    }
    let (grants, changed) = governance::change_grants(
        ctx,
        &Actor::testing_operator(),
        "editor",
        &owned(&["admin.access"]),
        &[],
        false,
    )
    .await
    .expect("answered");
    assert!(!changed);
    assert_eq!(grants, ["admin.access"]);
}
