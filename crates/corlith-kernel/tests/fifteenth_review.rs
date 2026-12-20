//! Exploit tests for the fifteenth security review, kernel side, on every backend. Each test
//! failed against the code the review read (`f1f3027`) and passes with its fix.

use corlith_auth::{NewUser, time_step};
use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_kernel::governance::{self, Actor, AuditQuery, SiteKeyName, audit_log};
use corlith_kernel::{App, AppBuilder, AppContext};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
}

fn auth() -> Identifier {
    Identifier::new("auth").expect("namespace")
}

/// An account with a confirmed authenticator. Returns its id.
async fn enrolled(ctx: &AppContext, username: &str) -> Uuid {
    let witness = corlith_auth::testing::authorized();
    let user = ctx
        .users
        .create(
            &witness,
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    let key = governance::two_step::two_step_key(ctx).await.expect("key");
    for _ in 0..3 {
        let setup = ctx
            .users
            .start_two_step(&witness, user.id, &key)
            .await
            .expect("setup");
        let code = format!(
            "{:06}",
            setup.secret.code_at(time_step(chrono::Utc::now()) - 1)
        );
        if ctx
            .users
            .confirm_two_step(&witness, user.id, &setup.binding, &code, &key)
            .await
            .is_ok()
        {
            return user.id;
        }
    }
    panic!("could not enrol");
}

// -- F6 -------------------------------------------------------------------------------------

/// F6: a stored two-step key that does not parse (a truncated restore, a manual edit) was
/// silently replaced by a new one, so every sealed secret stopped opening and every enrolled
/// account was locked out with nothing in the log. Now it is a loud error and the stored
/// value is left as it is.
#[corlith_db::test]
async fn f6_an_unreadable_site_key_is_never_replaced(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let alice = enrolled(ctx, "alice").await;
    let damaged = Value::String("zz".to_owned());
    ctx.kv
        .namespace(auth())
        .set("two_step_key", &damaged)
        .await
        .expect("damaged");
    for _ in 0..2 {
        match governance::two_step::two_step_key(ctx).await {
            Err(Error::Config(message)) => {
                assert!(message.contains("auth/two_step_key"), "{message}");
                assert!(message.contains("site-key-reset"), "{message}");
            }
            other => panic!("F6: an unreadable key gave {other:?}"),
        }
        assert_eq!(
            ctx.kv
                .namespace(auth())
                .get("two_step_key")
                .await
                .expect("read"),
            Some(damaged.clone()),
            "F6: the stored key was replaced"
        );
    }
    // A value of the wrong type is unreadable too.
    ctx.kv
        .namespace(auth())
        .set("two_step_key", &json!(42))
        .await
        .expect("damaged");
    assert!(governance::two_step::two_step_key(ctx).await.is_err());
    assert!(
        ctx.users
            .two_step_status(alice)
            .await
            .expect("status")
            .enrolled(),
        "nothing else changed"
    );
}

/// F6's recovery: only the operator replaces the key, audited, and what the old one sealed
/// goes with it (the accounts set up again); the API token key the same way.
#[corlith_db::test]
async fn f6_the_operator_replaces_an_unreadable_key_explicitly(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    let alice = enrolled(ctx, "alice").await;
    let epoch = ctx.users.credential_epoch(alice).await.expect("epoch");
    ctx.kv
        .namespace(auth())
        .set("two_step_key", &json!("zz"))
        .await
        .expect("damaged");
    assert!(matches!(
        governance::reset_site_key(ctx, &Actor::unattended(alice), SiteKeyName::TwoStep).await,
        Err(Error::AccessDenied(_))
    ));
    let affected =
        governance::reset_site_key(ctx, &Actor::testing_operator(), SiteKeyName::TwoStep)
            .await
            .expect("replaced");
    assert_eq!(affected, 1);
    governance::two_step::two_step_key(ctx)
        .await
        .expect("a readable key again");
    let status = ctx.users.two_step_status(alice).await.expect("status");
    assert!(!status.enrolled());
    assert_eq!(status.recovery_codes_left, 0);
    assert_eq!(
        ctx.users.credential_epoch(alice).await.expect("epoch"),
        epoch + 1,
        "the account's sessions end"
    );
    governance::reset_site_key(ctx, &Actor::testing_operator(), SiteKeyName::ApiToken)
        .await
        .expect("replaced");
    let audit = audit_log(
        ctx,
        &AuditQuery {
            action: Some(governance::SITE_KEY_RESET.name().to_owned()),
            limit: 5,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("audit");
    assert_eq!(audit.entries.len(), 2);
}
