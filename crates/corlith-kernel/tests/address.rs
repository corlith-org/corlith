//! Whose own address the gate confirms and changes (`governance::address`): the account's, by a
//! person in a session, whatever a page or a tool would ask it for.

use std::collections::BTreeSet;
use std::sync::Arc;

use corlith_auth::testing::authorized;
use corlith_auth::{AddressAsk, NewUser, RequestOutcome};
use corlith_core::{Error, Result};
use corlith_db::Db;
use corlith_http::session::Session;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{self, Actor, Bearer, Origin, address};
use corlith_kernel::jobs::JobFilter;
use corlith_kernel::{AppBuilder, AppContext};
use corlith_mail::testing::MemoryTransport;
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";
const NEW: &str = "new@example.com";

fn denied<T>(result: &Result<T>) -> bool {
    matches!(result, Err(Error::AccessDenied(_)))
}

async fn unconfirmed(ctx: &AppContext) -> Uuid {
    let account = NewUser::new("ann", "first@example.com", PASSWORD);
    let ann = ctx.users.create(&authorized(), account).await;
    let ann = ann.expect("an account").id;
    let change = governance::UserChange {
        username: "ann".into(),
        email: "ann@example.com".into(),
        status: corlith_auth::UserStatus::Active,
        roles: Vec::new(),
        password: None,
    };
    governance::update_user(ctx, &Actor::testing_operator(), ann, change, &[])
        .await
        .expect("changed");
    ann
}

#[corlith_db::test]
async fn only_the_account_itself_in_a_session_does_any_of_it(db: Db) {
    let app = AppBuilder::testing(db)
        .mail_transport(Arc::new(MemoryTransport::new()))
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let ann = unconfirmed(ctx).await;

    let session = || Origin::testing(Bearer::Session, true);
    let token = || Origin::testing(Bearer::Token, true);
    let person = || Actor::user(ann).from_origin(session());
    let agent = session().testing_agent(Uuid::now_v7());
    let actors = [
        ("a token", Actor::user(ann).from_origin(token())),
        ("an agent", Actor::user(ann).from_origin(agent)),
        ("a scope", person().within(&BTreeSet::new())),
        ("no session", Actor::user(ann)),
        ("the operator", Actor::testing_operator()),
    ];
    let store = Arc::new(tower_sessions::MemoryStore::default());
    let browser = Session::new(None, store, None);
    for (which, actor) in &actors {
        let change = address::ask_to_change(ctx, actor, NEW, PASSWORD, None).await;
        assert!(denied(&change), "{which}: {change:?}");
        let again = address::ask_to_confirm(ctx, actor).await;
        assert!(denied(&again), "{which}: {again:?}");
        let awaited = address::awaited(ctx, actor).await;
        assert!(denied(&awaited), "{which}: {awaited:?}");
        let confirm = address::confirm(ctx, &browser, actor, "none").await;
        assert!(denied(&confirm), "{which}: {confirm:?}");
    }

    // The person may, and only with the password.
    let wrong = address::ask_to_change(ctx, &person(), NEW, "not the password", None).await;
    assert!(matches!(wrong, Err(Error::Validation(_))), "{wrong:?}");
    // A form that only looks like another address is no address of a sign-up, nor one here.
    let alike = "\u{FF4E}ew@example.com";
    let alike = address::ask_to_change(ctx, &person(), alike, PASSWORD, None).await;
    assert!(matches!(alike, Err(Error::Validation(_))), "{alike:?}");
    let change = address::ask_to_change(ctx, &person(), NEW, PASSWORD, None).await;
    assert_eq!(change.expect("asked"), RequestOutcome::Accepted);
    let again = address::ask_to_confirm(ctx, &person()).await;
    assert_eq!(again.expect("asked"), RequestOutcome::Accepted);
    assert_eq!(address::awaited(ctx, &person()).await.expect("reads"), None);

    // Not once the account is blocked, whatever the session says.
    let blocked = corlith_auth::UserStatus::Blocked;
    governance::set_user_status(ctx, &Actor::testing_operator(), ann, blocked)
        .await
        .expect("blocked");
    let again = address::ask_to_confirm(ctx, &person()).await;
    assert!(denied(&again), "{again:?}");
    let awaited = address::awaited(ctx, &person()).await;
    assert!(denied(&awaited), "{awaited:?}");
}

/// A site that sends no mail takes no request, also from a caller that forgot to ask; and one that
/// was queued before it stopped sending is dropped.
#[corlith_db::test]
async fn without_mail_nothing_is_asked_or_carried_out(db: Db) {
    let app = AppBuilder::testing(db.clone())
        .mail_transport(Arc::new(MemoryTransport::new()))
        .build()
        .await
        .expect("builds");
    let ann = unconfirmed(app.context()).await;
    let person = Actor::user(ann).from_origin(Origin::testing(Bearer::Session, true));
    address::ask_to_confirm(app.context(), &person)
        .await
        .expect("asked");
    drop(app);

    let silent = AppBuilder::testing(db).build().await.expect("builds");
    let ctx = silent.context();
    let asked = address::ask_to_confirm(ctx, &person).await;
    assert!(matches!(asked, Err(Error::NotFound(_))), "{asked:?}");
    let ran = InlineRunner::new(ctx.jobs.jobs().clone()).run_due().await;
    assert!(ran.expect("runs").succeeded > 0);
    let kept = ctx
        .users
        .awaited_addresses_about(&[ann], "ann@example.com")
        .await;
    assert!(kept.expect("reads").is_empty(), "no link was made");
}

/// What tells requests apart in the queue is made with a key of the site's (eighty-second review
/// BW5): without the key the same request reads differently, so nobody can try addresses on it.
#[corlith_db::test]
async fn requests_are_told_apart_under_the_sites_key(db: Db) {
    let app = AppBuilder::testing(db)
        .mail_transport(Arc::new(MemoryTransport::new()))
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let ann = unconfirmed(ctx).await;
    let person = Actor::user(ann).from_origin(Origin::testing(Bearer::Session, true));
    let keys = async || {
        let filter = JobFilter {
            job_type: Some("mail.account_request".to_owned()),
            ..JobFilter::default()
        };
        let jobs = ctx.jobs.jobs().list(&filter).await.expect("lists");
        let keys = jobs.into_iter().map(|job| job.unique_key.expect("a key"));
        keys.collect::<BTreeSet<_>>()
    };
    for _ in 0..2 {
        let asked = address::ask_to_confirm(ctx, &person).await;
        asked.expect("asked");
    }
    assert_eq!(keys().await.len(), 1, "one waits");
    let namespace = corlith_core::Identifier::new("listings").expect("valid");
    let store = ctx.kv.namespace(namespace);
    assert!(store.delete("continuation_key").await.expect("deleted"));
    address::ask_to_confirm(ctx, &person).await.expect("asked");
    assert_eq!(keys().await.len(), 2);
}

/// Links whose time is over are deleted on the schedule, and with them the addresses that waited,
/// also when no sign-up is over.
#[corlith_db::test]
async fn an_address_whose_link_is_over_is_not_kept(db: Db) {
    use corlith_db::sea_query::Query;

    let app = AppBuilder::testing(db.clone())
        .mail_transport(Arc::new(MemoryTransport::new()))
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let ann = unconfirmed(ctx).await;
    let ask = AddressAsk {
        account: ann,
        credential_epoch: ctx.users.credential_epoch(ann).await.expect("epoch"),
        address: NEW.to_owned(),
    };
    ctx.users
        .start_address_confirmation(&authorized(), ask, None)
        .await
        .expect("asked");
    let kept = async || {
        let found = ctx.users.awaited_addresses_about(&[ann], NEW).await;
        found.expect("reads").len()
    };
    governance::prune_sign_ups(ctx).await.expect("prunes");
    assert_eq!(kept().await, 1);
    let over = corlith_db::Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1));
    let statement = Query::update()
        .table("user_tokens")
        .value("expires_at", over)
        .to_owned();
    db.execute(&statement).await.expect("over");
    governance::prune_sign_ups(ctx).await.expect("prunes");
    assert_eq!(kept().await, 0);
}

/// A request whose mail waits for the mail server is run again at each attempt. The audit log
/// records it once (eighty-second review BW10).
#[corlith_db::test]
async fn a_request_that_waits_is_recorded_once(db: Db) {
    let transport = MemoryTransport::new();
    let app = AppBuilder::testing(db.clone())
        .mail_transport(Arc::new(transport.clone()))
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let ann = unconfirmed(ctx).await;
    let person = Actor::user(ann).from_origin(Origin::testing(Bearer::Session, true));
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    // The mail to the old address, about the change.
    runner.run_due().await.expect("runs");
    let before = transport.tried();
    assert_eq!(transport.sent().len(), 1);
    address::ask_to_confirm(ctx, &person).await.expect("asked");
    for _ in 0..3 {
        transport.fail_next(corlith_mail::SendError::transient("connection refused"));
    }
    for attempt in 1..=4 {
        // The next attempt is due now, not in a while.
        let statement = corlith_db::sea_query::Query::update()
            .table("jobs")
            .value(
                "run_at",
                corlith_db::Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1)),
            )
            .to_owned();
        db.execute(&statement).await.expect("due");
        runner.run_due().await.expect("runs");
        assert_eq!(transport.tried(), before + attempt);
    }
    assert_eq!(transport.sent().len(), 2);
    let query = governance::AuditQuery {
        action: Some("user.address_link".to_owned()),
        limit: 50,
        ..governance::AuditQuery::default()
    };
    let log = governance::audit_log(ctx, &query).await.expect("log");
    assert_eq!(log.entries.len(), 1);
}
