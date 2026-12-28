//! Roles plugins give until a moment (`accounts:roles`, interface 0.3), through a real guest: only
//! the listed roles, never an administrative one; nothing from the moment one ends, on every
//! server; and each plugin only takes back what it gave.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{TimeDelta, Utc};
use corlith_auth::{NewRole, NewUser, User, UserStatus};
use corlith_core::Identifier;
use corlith_db::sea_query::{Expr, ExprTrait, Query as Sql};
use corlith_db::{Db, Timestamp};
use corlith_entity::{EntityData, NewEntity, RevisionMeta, Subtype};
use corlith_kernel::governance::plugins::{save_settings, uninstall};
use corlith_kernel::governance::{self, Actor, AuditQuery, Bearer, Origin, audit_log};
use corlith_kernel::plugin_mail_jobs::each_minute;
use corlith_kernel::{App, AppBuilder, AppContext};
use serde_json::{Value, json};

mod common_clerk;
use common_clerk::*;

async fn server(db: Db, dir: &Path) -> App {
    AppBuilder::testing(db)
        .plugins_dir(dir)
        .settings(|settings| {
            settings.plugins.allow_unsigned = true;
            settings.plugins.call_timeout_ms = 60_000;
        })
        .build()
        .await
        .expect("builds")
}

/// The clerk as `name`, which may give roles.
async fn hire_with_roles(ctx: &AppContext, name: &str) {
    let package = package(name, "1.0.0", |manifest| {
        manifest.replace("\"visits:read\",", "\"visits:read\", \"accounts:roles\",")
            + "\n[config.grantable_roles]\ntitle = \"Roles\"\ntype = \"list\"\n"
    });
    install_and_enable(ctx, name, &package).await;
}

async fn list_roles(ctx: &AppContext, plugin: &str, roles: &[&str]) {
    let values = BTreeMap::from([("grantable_roles".to_owned(), json!(roles))]);
    save_settings(ctx, &Actor::testing_operator(), None, &id(plugin), &values)
        .await
        .expect("saved");
}

async fn role(ctx: &AppContext, name: &str, is_admin: bool, permissions: &[&str]) {
    let operator = Actor::testing_operator();
    let new = NewRole {
        name: name.to_owned(),
        label: name.to_owned(),
        position: 0,
        is_admin,
    };
    governance::create_role(ctx, &operator, new)
        .await
        .expect("role");
    // An administrator role holds every permission.
    if is_admin {
        return;
    }
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            name,
            permissions.iter().copied(),
        )
        .await
        .expect("grants");
}

async fn user(ctx: &AppContext, name: &str, roles: &[&str]) -> User {
    let gate = corlith_auth::testing::authorized();
    let new = NewUser::new(name, format!("{name}@example.com"), "correct horse battery");
    let user = ctx.users.create(&gate, new).await.expect("user");
    ctx.users
        .assign_roles(&gate, user.id, roles.iter().copied())
        .await
        .expect("roles");
    user
}

fn grant(user: &User, role: &str, until: chrono::DateTime<Utc>) -> Value {
    json!({"do": "grant", "id": user.id, "role": role,
        "until": until.format("%Y-%m-%dT%H:%M:%SZ").to_string()})
}

fn revoke(user: &User, role: &str) -> Value {
    json!({"do": "revoke", "id": user.id, "role": role})
}

async fn holds(ctx: &AppContext, user: &User, role: &str) -> bool {
    let principal = ctx
        .access
        .principal_for(Some(user.id))
        .await
        .expect("reads");
    let session = ctx
        .access
        .principal_for_session(Some(user.id), user_epoch(ctx, user).await)
        .await
        .expect("reads");
    assert_eq!(principal, session);
    assert!(!principal.is_admin);
    assert_eq!(
        principal.has_role(role),
        principal.can("user.view"),
        "the role and what it allows come and go together"
    );
    principal.has_role(role)
}

async fn user_epoch(ctx: &AppContext, user: &User) -> i64 {
    ctx.users.credential_epoch(user.id).await.expect("epoch")
}

fn soon() -> chrono::DateTime<Utc> {
    Utc::now() + TimeDelta::days(30)
}

#[corlith_db::test]
async fn only_listed_roles_without_administrative_rights_are_given(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let app = server(db.clone(), dir.path()).await;
    let ctx = app.context();
    for name in ["clerk", "rival"] {
        hire_with_roles(ctx, name).await;
    }
    role(ctx, "member", false, &["user.view"]).await;
    role(ctx, "other", false, &[]).await;
    role(ctx, "chief", true, &[]).await;
    role(ctx, "staff", false, &["user.administer"]).await;
    let ann = user(ctx, "ann", &[]).await;
    // Nothing is listed yet.
    let code = refused(ctx, "clerk", grant(&ann, "member", soon())).await;
    assert_eq!(code, "capability_denied");
    let listed = [
        "member",
        "chief",
        "staff",
        "administrator",
        "authenticated",
        "gone",
    ];
    list_roles(ctx, "clerk", &listed).await;
    // A listed one that is administrative is refused all the same, and what one plugin may give
    // another may not.
    for (who, role) in [
        ("clerk", "chief"),
        ("clerk", "staff"),
        ("clerk", "administrator"),
        ("clerk", "authenticated"),
        ("clerk", "gone"),
        ("clerk", "other"),
        ("rival", "member"),
    ] {
        let code = refused(ctx, who, grant(&ann, role, soon())).await;
        assert_eq!(code, "capability_denied", "{who} {role}");
    }
    assert!(ctx.users.all_loans().await.expect("reads").is_empty());
    let past = Utc::now() - TimeDelta::minutes(1);
    let code = refused(ctx, "clerk", grant(&ann, "member", past)).await;
    assert_eq!(code, "invalid");
    let blocked = user(ctx, "bob", &[]).await;
    let operator = Actor::testing_operator();
    governance::set_user_status(ctx, &operator, blocked.id, UserStatus::Blocked)
        .await
        .expect("blocked");
    let code = refused(ctx, "clerk", grant(&blocked, "member", soon())).await;
    assert_eq!(code, "conflict");

    done(ctx, "clerk", grant(&ann, "member", soon())).await;
    assert!(holds(ctx, &ann, "member").await);
    // It is no assigned role: saving the account's roles neither shows nor keeps it.
    assert!(ctx.users.roles_of(ann.id).await.expect("reads").is_empty());
    // Made administrative afterwards, it gives nothing at once.
    let raise = |to: bool| {
        Sql::update()
            .table("roles")
            .value("is_admin", to)
            .and_where(Expr::col("name").eq("member"))
            .to_owned()
    };
    db.execute(&raise(true)).await.expect("raised");
    assert!(!holds(ctx, &ann, "member").await);
    // And within the minute it is ended.
    each_minute(ctx).await.expect("runs");
    db.execute(&raise(false)).await.expect("lowered");
    assert!(!holds(ctx, &ann, "member").await);

    let audit = AuditQuery {
        action: Some("user.role.".into()),
        limit: 50,
        ..AuditQuery::default()
    };
    let entries = audit_log(ctx, &audit).await.expect("audit").entries;
    let actions: Vec<_> = entries
        .iter()
        .map(|entry| (entry.action.as_str(), entry.source.as_str()))
        .collect();
    assert_eq!(
        actions,
        [("user.role.end", "system"), ("user.role.lend", "plugin")]
    );
}

#[corlith_db::test]
async fn a_role_gives_nothing_from_its_end_on_every_server(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let one = server(db.clone(), dir.path()).await;
    let two = server(db.clone(), dir.path()).await;
    let (a, b) = (one.context(), two.context());
    hire_with_roles(a, "clerk").await;
    role(a, "member", false, &["user.view"]).await;
    list_roles(a, "clerk", &["member"]).await;
    let ann = user(a, "ann", &[]).await;
    let end = Utc::now() + TimeDelta::seconds(20);
    done(a, "clerk", grant(&ann, "member", end)).await;
    for ctx in [a, b] {
        assert!(holds(ctx, &ann, "member").await);
        assert_eq!(ctx.users.loans_of(ann.id).await.expect("reads").len(), 1);
    }
    // Its end comes, and nothing else happens: no job runs and nothing is evicted.
    let ended = Timestamp::saturating(Utc::now());
    db.execute(
        &Sql::update()
            .table("role_loans")
            .value("ends_at", ended)
            .to_owned(),
    )
    .await
    .expect("ends");
    for ctx in [a, b] {
        assert!(!holds(ctx, &ann, "member").await);
        assert!(ctx.users.loans_of(ann.id).await.expect("reads").is_empty());
    }
    assert_eq!(done(a, "clerk", revoke(&ann, "member")).await, json!(false));
    assert_eq!(b.users.all_loans().await.expect("reads").len(), 1);
    each_minute(b).await.expect("runs");
    assert!(a.users.all_loans().await.expect("reads").is_empty());
    // Given again, with a later end.
    done(a, "clerk", grant(&ann, "member", soon())).await;
    assert!(holds(b, &ann, "member").await);
}

#[corlith_db::test]
async fn each_plugin_takes_back_only_what_it_gave(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let app = server(db, dir.path()).await;
    let ctx = app.context();
    role(ctx, "member", false, &["user.view"]).await;
    for name in ["clerk", "rival"] {
        hire_with_roles(ctx, name).await;
        list_roles(ctx, name, &["member"]).await;
    }
    let ann = user(ctx, "ann", &[]).await;
    // One an administrator assigned is nobody's to take back.
    let kept = user(ctx, "kay", &["member"]).await;
    assert_eq!(
        done(ctx, "clerk", revoke(&kept, "member")).await,
        json!(false)
    );
    assert!(holds(ctx, &kept, "member").await);

    for name in ["clerk", "rival"] {
        done(ctx, name, grant(&ann, "member", soon())).await;
    }
    assert_eq!(
        done(ctx, "clerk", revoke(&ann, "member")).await,
        json!(true)
    );
    assert_eq!(
        done(ctx, "clerk", revoke(&ann, "member")).await,
        json!(false)
    );
    assert!(holds(ctx, &ann, "member").await, "the rival's still holds");
    // Off the list, it ends with the change of the setting.
    list_roles(ctx, "rival", &[]).await;
    assert!(!holds(ctx, &ann, "member").await);
    // And with the plugin.
    done(ctx, "clerk", grant(&ann, "member", soon())).await;
    let operator = Actor::testing_operator();
    uninstall(ctx, &operator, None, &id("clerk"), None)
        .await
        .expect("uninstalls");
    assert!(!holds(ctx, &ann, "member").await);
    assert!(ctx.users.all_loans().await.expect("reads").is_empty());
}

/// What a lent role allows is as much worth taking over, and as much a reason for a second step,
/// as what an assigned one does.
#[corlith_db::test]
async fn a_lent_role_counts_where_accounts_are_protected(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let app = server(db, dir.path()).await;
    let ctx = app.context();
    hire_with_roles(ctx, "clerk").await;
    role(ctx, "member", false, &["user.view"]).await;
    role(ctx, "helper", false, &["user.administer"]).await;
    list_roles(ctx, "clerk", &["member"]).await;
    let ann = user(ctx, "ann", &[]).await;
    let helper = user(ctx, "hal", &["helper"]).await;
    let helper = Actor::user(helper.id).from_origin(Origin::testing(Bearer::Session, true));
    let reset = || governance::set_password(ctx, &helper, ann.id, "another long password");
    reset().await.expect("an account without more rights");
    done(ctx, "clerk", grant(&ann, "member", soon())).await;
    reset()
        .await
        .expect_err("an account with rights the helper lacks");
    // Marked afterwards, it counts for who holds it, until the minute ends it.
    assert!(!ctx.users.two_step_required(ann.id).await.expect("reads"));
    ctx.roles
        .set_two_step_required(&corlith_auth::testing::authorized(), "member", true)
        .await
        .expect("marked");
    assert!(ctx.users.two_step_required(ann.id).await.expect("reads"));
    each_minute(ctx).await.expect("runs");
    assert!(!holds(ctx, &ann, "member").await);
    // And it is not lent to a session that signed in with a password alone.
    let code = refused(ctx, "clerk", grant(&ann, "member", soon())).await;
    assert_eq!(code, "capability_denied");
}

/// A loan that ran out and goes with its plugin, before the minutely job settled it: the change
/// names its borrower too, whose preview links end with it (eighty-fifth review CB7).
#[corlith_db::test]
async fn a_loan_that_ran_out_ends_its_links_with_the_plugin(db: Db) {
    use corlith_kernel::editorial::share;
    let dir = tempfile::tempdir().expect("dir");
    let app = server(db.clone(), dir.path()).await;
    let ctx = app.context();
    hire_with_roles(ctx, "clerk").await;
    let content = Identifier::new("content").expect("name");
    let story = Subtype::new(
        content.clone(),
        Identifier::new("story").expect("name"),
        "Story",
    );
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), story.clone())
        .await
        .expect("subtype");
    let held = [
        "admin.access",
        "content.story.edit_any",
        "content.view_published",
        "content.view_unpublished",
        share::PUBLISHING_SHARE_PREVIEWS,
    ];
    role(ctx, "sharer", false, &held).await;
    let ann = user(ctx, "ann", &[]).await;
    let loan = corlith_auth::RoleLoan {
        user_id: ann.id,
        role: "sharer".to_owned(),
        given_by: "plugin:clerk".to_owned(),
        ends_at: soon(),
    };
    let gate = corlith_auth::testing::authorized();
    ctx.users.lend_role(&gate, &loan).await.expect("lent");
    let draft = NewEntity::new(content.clone(), story.name, EntityData::new("Draft"));
    let draft = ctx.entities.create(draft, RevisionMeta::default()).await;
    let principal = ctx.access.principal_for(Some(ann.id)).await.expect("ann");
    let actor = Actor::unattended(ann.id);
    let item = draft.expect("item").id;
    share::make(ctx, &principal, &actor, &content, item, None)
        .await
        .expect("shared");
    let ended = Sql::update()
        .table("role_loans")
        .value("ends_at", Timestamp::saturating(Utc::now()))
        .to_owned();
    db.execute(&ended).await.expect("ends");
    uninstall(ctx, &Actor::testing_operator(), None, &id("clerk"), None)
        .await
        .expect("uninstalls");
    let links = Sql::select().column("id").from(share::LINKS).to_owned();
    let links: Vec<(uuid::Uuid,)> = db.fetch_all(&links).await.expect("reads");
    assert_eq!(links, []);
}
