//! What plugins keep about a person, exported and erased: records and queued messages of every
//! plugin, also of one that is turned off, through real guests.

use std::sync::Arc;

use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query as Sql};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::AppContext;
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::plugins::disable;
use corlith_kernel::plugin_personal::{Erased, erase, export};
use corlith_mail::testing::MemoryTransport;
use corlith_mail::{Email, Mailbox};
use serde_json::{Value, json};

mod common_clerk;
use common_clerk::*;

fn letter(to: &str, key: &str) -> Value {
    json!({"do": "mail", "mail": {"to": to, "subject": format!("For {to}"), "key": key,
        "bulk": true, "unsubscribe": format!("leave/x?to={}", to.replace('@', "%40")),
        "body": [{"type": "text", "text": "Hello"}]}})
}

/// A message of the site itself.
fn own(ctx: &AppContext, to: &str) -> Email {
    Email::builder(ctx.mail.mailer().config().from.clone())
        .to(Mailbox::parse(to).expect("address"))
        .subject("Your account")
        .text("x")
        .build()
        .expect("a message")
}

/// A request for a new password that a worker has begun is asked to stop and counted apart, like a
/// message; the next erasure deletes it (seventy-ninth review BT19).
#[corlith_db::test]
async fn a_job_of_the_site_that_runs_is_counted_apart_and_goes_later(db: Db) {
    let sent = MemoryTransport::new();
    let transport = Arc::new(sent.clone());
    let app = app_with(db, move |builder| builder.mail_transport(transport)).await;
    let ctx = app.context();
    let requests = ctx.mail.requests().expect("the site has the pages");
    requests
        .request_password_reset("Ann@example.com", None)
        .await
        .expect("queued");
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    let claimed = runner
        .abandon_one("elsewhere", corlith_mail::RESET_QUEUE)
        .await;
    claimed.expect("claims").expect("the request");
    for to in ["ann@example.com", "bob@example.com"] {
        ctx.mail.mailer().send(own(ctx, to)).await.expect("queued");
    }
    let operator = Actor::testing_operator();
    let erased = erase(ctx, &operator, "ann@example.com")
        .await
        .expect("erases");
    let running = Erased {
        messages: 1,
        running: 1,
        ..Erased::default()
    };
    assert_eq!(erased, running);
    assert!(!erased.is_complete());
    let past = corlith_db::Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1));
    ctx.db
        .execute(
            &Sql::update()
                .table("jobs")
                .value("lease_expires_at", past)
                .and_where(Expr::col("state").eq("running"))
                .to_owned(),
        )
        .await
        .expect("updated");
    runner.recover().await.expect("recovers");
    let erased = erase(ctx, &operator, "ann@example.com")
        .await
        .expect("erases");
    assert!(erased.is_complete(), "{erased:?}");
    let left = Sql::select().column("payload").from("jobs").to_owned();
    let left: Vec<(Option<corlith_db::sqlx::types::Json<Value>>,)> =
        ctx.db.fetch_all(&left).await.expect("reads");
    let left = format!("{left:?}").to_lowercase();
    assert!(
        left.contains("bob@example.com") && !left.contains("ann@"),
        "{left}"
    );
    runner.run_queue("mail").await.expect("runs");
    let to: Vec<_> = sent
        .sent()
        .iter()
        .map(|email| email.to[0].address().to_owned())
        .collect();
    assert_eq!(to, ["bob@example.com"]);
}

/// Where answers to the site's mail go to the person, everybody's messages say their address:
/// that makes none of them theirs, such as another one's link to sign in.
#[corlith_db::test]
async fn mail_that_is_only_answered_to_the_person_is_not_theirs(db: Db) {
    let sent = MemoryTransport::new();
    let transport = Arc::new(sent.clone());
    let app = app_with(db, move |builder| {
        builder.mail_transport(transport).settings(|settings| {
            settings.mail =
                serde_json::from_value(json!({ "reply_to": "ann@example.com" })).expect("settings");
        })
    })
    .await;
    let ctx = app.context();
    let answers = ctx.mail.mailer().config().reply_to.clone();
    let answers = answers.expect("set");
    for (to, text) in [
        ("ann@example.com", "x"),
        ("bob@example.com", "x"),
        ("eve@example.com", "Ann@example.com asked"),
    ] {
        let mut message = own(ctx, to);
        message.reply_to = vec![answers.clone()];
        message.text = Some(text.to_owned());
        ctx.mail.mailer().send(message).await.expect("queued");
    }
    let erased = erase(ctx, &Actor::testing_operator(), "ann@example.com")
        .await
        .expect("erases");
    assert_eq!((erased.messages, erased.is_complete()), (2, true));
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_queue("mail")
        .await
        .expect("runs");
    let to: Vec<_> = sent.sent();
    assert_eq!(to.len(), 1);
    assert_eq!(to[0].to[0].address(), "bob@example.com");
}

#[corlith_db::test]
async fn erasing_reaches_every_plugin_whether_it_runs_or_not(db: Db) {
    let sent = MemoryTransport::new();
    let transport = Arc::new(sent.clone());
    let app = app_with(db.clone(), move |builder| builder.mail_transport(transport)).await;
    let ctx = app.context();
    let operator = Actor::testing_operator();
    for name in ["clerk", "rival"] {
        hire(ctx, name).await;
        for to in ["Ann@example.com", "bob@example.com"] {
            let put = json!({"do": "put", "in": "orders", "id": to, "value": {"email": to}});
            done(ctx, name, put).await;
            done(ctx, name, letter(to, &format!("welcome {to}"))).await;
        }
    }
    // The site's own mail: no plugin's to export, and gone with the rest (seventy-ninth review
    // BT19). That to somebody else stays.
    for to in ["ann@example.com", "bob@example.com"] {
        ctx.mail.mailer().send(own(ctx, to)).await.expect("queued");
    }
    disable(ctx, &operator, None, &id("rival"), None)
        .await
        .expect("disables");

    let found = export(ctx, &operator, "ann@example.com")
        .await
        .expect("exports");
    let mut plugins: Vec<_> = found
        .records
        .iter()
        .map(|record| record.plugin.as_str())
        .chain(found.messages.iter().map(|message| message.plugin.as_str()))
        .collect();
    plugins.sort_unstable();
    assert_eq!(plugins, ["clerk", "clerk", "rival", "rival"]);
    assert_eq!(found.messages[0].subject, "For Ann@example.com");
    assert!(export(ctx, &operator, "no address").await.is_err());

    let erased = erase(ctx, &operator, "ann@example.com")
        .await
        .expect("erases");
    let all = Erased {
        records: 2,
        messages: 3,
        ..Erased::default()
    };
    assert_eq!(erased, all);
    // Nowhere in what the services keep, their remembered keys and routes included.
    for (table, column) in [
        ("plugin_records", "value"),
        ("plugin_record_index", "sort_key"),
        ("plugin_messages", "message_key"),
        ("plugin_messages", "route"),
    ] {
        let rows: Vec<(String,)> = db
            .fetch_all(
                &Sql::select()
                    .column(column)
                    .from(table)
                    .and_where(Expr::col(column).is_not_null())
                    .to_owned(),
            )
            .await
            .expect("reads");
        assert!(rows.iter().any(|(text,)| text.contains("bob")), "{table}");
        assert!(
            !rows
                .iter()
                .any(|(text,)| text.to_lowercase().contains("ann")),
            "{table}.{column}: {rows:?}"
        );
    }
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_queue("mail")
        .await
        .expect("runs");
    let mut to: Vec<_> = sent
        .sent()
        .iter()
        .map(|email| format!("{} {}", email.to[0].address(), email.subject))
        .collect();
    to.sort_unstable();
    assert_eq!(
        to,
        [
            "bob@example.com For bob@example.com",
            "bob@example.com For bob@example.com",
            "bob@example.com Your account"
        ]
    );
}

#[corlith_db::test]
async fn a_message_being_sent_is_counted_apart_and_not_sent_again(db: Db) {
    let sent = MemoryTransport::new();
    let transport = Arc::new(sent.clone());
    let app = app_with(db, move |builder| builder.mail_transport(transport)).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    done(ctx, "clerk", letter("ann@example.com", "k")).await;
    let runner = InlineRunner::new(ctx.jobs.jobs().clone());
    runner
        .abandon_one("elsewhere", "mail")
        .await
        .expect("claims")
        .expect("a message");
    let operator = Actor::testing_operator();
    let erased = erase(ctx, &operator, "ann@example.com")
        .await
        .expect("erases");
    let running = Erased {
        running: 1,
        ..Erased::default()
    };
    assert_eq!(erased, running);
    // The server that had it died: it is not tried again, and the next erasure deletes it.
    let past = corlith_db::Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1));
    ctx.db
        .execute(
            &Sql::update()
                .table("jobs")
                .value("lease_expires_at", past)
                .and_where(Expr::col("state").eq("running"))
                .to_owned(),
        )
        .await
        .expect("updated");
    runner.recover().await.expect("recovers");
    runner.run_queue("mail").await.expect("runs");
    assert!(sent.sent().is_empty());
    let erased = erase(ctx, &operator, "ann@example.com")
        .await
        .expect("erases");
    assert_eq!((erased.messages, erased.running), (1, 0));
}

/// What a plugin is still to be told of a person is exported and erased with the rest.
#[corlith_db::test]
async fn a_kept_notification_is_exported_and_erased(db: Db) {
    let app = app_with(db, |builder| builder).await;
    let ctx = app.context();
    hire(ctx, "clerk").await;
    for who in ["ann@example.com", "bob@example.com"] {
        let payload = json!({"id": "x", "title": format!("Letter to {who}")});
        corlith_kernel::plugin_kept::keep(ctx, &id("clerk"), "entity.content.inserted", &payload)
            .await
            .expect("kept");
    }
    let operator = Actor::testing_operator();
    let found = export(ctx, &operator, "ann@example.com").await;
    let jobs = found.expect("exports").jobs;
    assert_eq!(jobs.len(), 1, "{jobs:?}");
    assert_eq!(jobs[0].name, "entity.content.inserted");
    assert_eq!(jobs[0].payload["title"], "Letter to ann@example.com");
    let erased = erase(ctx, &operator, "ann@example.com")
        .await
        .expect("erases");
    // A job of a plugin, deleted once. Taken for one of the site's too, it would be asked for
    // twice, and the second time be said to be still at work.
    assert_eq!((erased.jobs, erased.running), (1, 0), "{erased:?}");
    assert!(erased.is_complete(), "{erased:?}");
    let left = export(ctx, &operator, "ann@example.com").await;
    assert!(left.expect("exports").jobs.is_empty());
    let others = export(ctx, &operator, "bob@example.com").await;
    assert_eq!(others.expect("exports").jobs.len(), 1);
}
