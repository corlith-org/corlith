//! What plugins keep about a person, exported and erased: records and queued messages of every
//! plugin, also of one that is turned off, through real guests.

use std::sync::Arc;

use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query as Sql};
use corlith_jobs::testing::InlineRunner;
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
    // The site's own mail is not a plugin's to be erased here.
    let own = Email::builder(ctx.mail.mailer().config().from.clone())
        .to(Mailbox::parse("ann@example.com").expect("address"))
        .subject("Your account")
        .text("x")
        .build()
        .expect("a message");
    ctx.mail.mailer().send(own).await.expect("queued");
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
        messages: 2,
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
            "ann@example.com Your account",
            "bob@example.com For bob@example.com",
            "bob@example.com For bob@example.com"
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
    let erased = erase(ctx, &operator, "ann@example.com").await;
    assert_eq!(erased.expect("erases").jobs, 1);
    let left = export(ctx, &operator, "ann@example.com").await;
    assert!(left.expect("exports").jobs.is_empty());
    let others = export(ctx, &operator, "bob@example.com").await;
    assert_eq!(others.expect("exports").jobs.len(), 1);
}
