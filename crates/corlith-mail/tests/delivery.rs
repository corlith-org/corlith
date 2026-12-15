//! Delivery through background jobs on every backend: queueing, transactions, retries,
//! deduplication of sends, suppression, rate limits and erasure of sensitive bodies.

mod common;

use std::time::Duration;

use common::{count, fixture, fixture_with, mailbox, message, payload};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_jobs::{JobFilter, JobState};
use corlith_mail::{MailerConfig, QUEUE, SendError, SuppressionReason, template};
use serde_json::json;

#[corlith_db::test]
async fn messages_are_queued_then_delivered(db: Db) {
    let f = fixture(db).await;
    let email = message("alice@example.com", "Welcome");
    let id = f.mailer.send(email.clone()).await.expect("queues").id;
    assert!(
        f.transport.sent().is_empty(),
        "nothing is sent while the caller waits"
    );
    let info = f.jobs.get(id).await.expect("reads").expect("job");
    assert_eq!(info.queue, QUEUE);
    assert_eq!(
        info.summary,
        json!({ "message_id": email.message_id, "recipients": 1 })
    );
    // Queueing the same message again is a no-op.
    assert!(
        f.mailer
            .send(email.clone())
            .await
            .expect("queues")
            .deduplicated
    );
    assert_eq!(f.runner.run_queue(QUEUE).await.expect("runs").succeeded, 1);
    assert_eq!(f.transport.sent(), std::slice::from_ref(&email));
    assert_eq!(count(&f.db, "mail_deliveries").await, 1);
    assert_eq!(f.mailer.config().max_attempts, 3);
    assert!(format!("{:?}", f.mailer).contains("Mailer"));
}

#[corlith_db::test]
async fn send_in_follows_the_callers_transaction(db: Db) {
    let f = fixture(db).await;
    let mut tx = f.db.begin_write().await.expect("begin");
    f.mailer
        .send_in(&mut tx, message("alice@example.com", "Rolled back"))
        .await
        .expect("queues");
    tx.rollback().await.expect("rollback");
    let mut tx = f.db.begin_write().await.expect("begin");
    f.mailer
        .send_in(&mut tx, message("alice@example.com", "Committed"))
        .await
        .expect("queues");
    tx.commit().await.expect("commit");
    f.runner.run_due().await.expect("runs");
    let subjects: Vec<_> = f.transport.sent().into_iter().map(|m| m.subject).collect();
    assert_eq!(subjects, ["Committed"]);
}

#[corlith_db::test]
async fn transient_failures_retry_and_permanent_ones_die(db: Db) {
    let f = fixture(db).await;
    f.transport
        .fail_next(SendError::transient("421 try again later"));
    let retried = f
        .mailer
        .send(message("alice@example.com", "Flaky"))
        .await
        .expect("queues")
        .id;
    assert_eq!(f.runner.run_due().await.expect("runs").retried, 1);
    assert!(f.transport.sent().is_empty());
    f.clock.advance(Duration::from_secs(10));
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 1);
    assert_eq!(f.transport.sent().len(), 1);
    let info = f.jobs.get(retried).await.expect("reads").expect("job");
    assert_eq!((info.state, info.attempts), (JobState::Succeeded, 2));

    f.transport
        .fail_next(SendError::permanent("550 bob@example.com: no such user"));
    let dead = f
        .mailer
        .send(message("bob@example.com", "Bounced"))
        .await
        .expect("queues")
        .id;
    assert_eq!(f.runner.run_due().await.expect("runs").dead, 1);
    let info = f.jobs.get(dead).await.expect("reads").expect("job");
    assert_eq!((info.state, info.attempts), (JobState::Dead, 1));
    let error = info.last_error.expect("error kept");
    assert!(
        error.contains("550") && !error.contains("bob@example.com"),
        "{error}"
    );
}

#[corlith_db::test]
async fn a_message_recorded_as_sent_is_not_sent_again(db: Db) {
    let f = fixture(db).await;
    let id = f
        .mailer
        .send(message("alice@example.com", "Once"))
        .await
        .expect("queues")
        .id;
    f.runner.run_due().await.expect("runs");
    // The worker crashed after sending but before the job was marked done: the job runs
    // again (at least once delivery)...
    f.db.execute(
        &Query::update()
            .table("jobs")
            .value("state", "pending")
            .and_where(Expr::col("id").eq(id))
            .to_owned(),
    )
    .await
    .expect("resets the job");
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 1);
    // ...but the message is not sent twice.
    assert_eq!(f.transport.sent().len(), 1);
}

#[corlith_db::test]
async fn suppressed_addresses_receive_nothing(db: Db) {
    let f = fixture(db).await;
    f.mailer
        .suppress("Bob@Example.com", SuppressionReason::Bounce)
        .await
        .expect("suppresses");
    f.mailer
        .suppress("bob@example.com", SuppressionReason::Complaint)
        .await
        .expect("replaces");
    assert!(
        f.mailer
            .is_suppressed("BOB@example.com")
            .await
            .expect("reads")
    );
    assert!(
        !f.mailer
            .is_suppressed("alice@example.com")
            .await
            .expect("reads")
    );
    let listed = f.mailer.suppressions(10, 0).await.expect("lists");
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].address.as_str(), listed[0].reason),
        ("bob@example.com", SuppressionReason::Complaint)
    );
    let both = corlith_mail::Email::builder(mailbox("site@example.com"))
        .to(mailbox("alice@example.com"))
        .cc(mailbox("bob@example.com"))
        .subject("Team news")
        .text("hello")
        .build()
        .expect("valid");
    f.mailer.send(both).await.expect("queues");
    f.mailer
        .send(message("bob@example.com", "Only Bob"))
        .await
        .expect("queues");
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 2);
    let sent = f.transport.sent();
    assert_eq!(sent.len(), 1, "the message for Bob alone was dropped");
    assert_eq!(sent[0].recipient_count(), 1);
    assert_eq!(sent[0].to[0].address(), "alice@example.com");
    assert!(
        f.mailer
            .unsuppress("bob@example.com")
            .await
            .expect("removes")
    );
    assert!(!f.mailer.unsuppress("bob@example.com").await.expect("gone"));
    assert!(matches!(
        f.mailer
            .suppress("not an address", SuppressionReason::Manual)
            .await,
        Err(Error::Validation(_))
    ));
}

#[corlith_db::test]
async fn rate_limits_defer_without_spending_attempts(db: Db) {
    let f = fixture_with(
        db,
        MailerConfig {
            per_recipient_per_hour: 2,
            global_per_minute: 4,
            ..common::config()
        },
    )
    .await;
    for n in 0..3 {
        f.mailer
            .send(message("alice@example.com", &format!("Alice {n}")))
            .await
            .expect("queues");
    }
    let report = f.runner.run_due().await.expect("runs");
    assert_eq!((report.succeeded, report.deferred), (2, 1));
    let deferred = f
        .jobs
        .list(&JobFilter {
            state: Some(JobState::Pending),
            ..JobFilter::default()
        })
        .await
        .expect("lists");
    assert_eq!(deferred.len(), 1);
    assert_eq!(deferred[0].attempts, 0, "a deferral is not an attempt");
    // The per-recipient window is an hour.
    f.clock.advance(Duration::from_secs(3600));
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 1);
    assert_eq!(f.transport.sent().len(), 3);

    // The global window: four messages a minute, whoever they are for (one was already
    // sent in this minute: Alice's third message).
    for n in 0..5 {
        f.mailer
            .send(message(&format!("user{n}@example.com"), "Newsletter"))
            .await
            .expect("queues");
    }
    let report = f.runner.run_due().await.expect("runs");
    assert_eq!((report.succeeded, report.deferred), (3, 2));
    f.clock.advance(Duration::from_secs(60));
    assert_eq!(f.runner.run_due().await.expect("runs").succeeded, 2);
}

#[corlith_db::test]
async fn sensitive_bodies_are_erased_after_sending(db: Db) {
    let f = fixture(db).await;
    let email = f
        .mailer
        .compose(
            template::PASSWORD_RESET,
            mailbox("alice@example.com"),
            &json!({
                "site_name": "<b>Example</b>",
                "link": "https://example.com/account/reset?token=abc.def",
                "expires_at": "soon",
            }),
            true,
        )
        .expect("composes");
    assert!(email.sensitive);
    assert_eq!(email.reply_to, [mailbox("help@example.com")]);
    let html = email.html.clone().expect("html part");
    assert!(html.contains("&lt;b&gt;Example&lt;"), "escaped: {html}");
    assert!(!html.contains("<b>Example"), "{html}");
    let id = f.mailer.send(email).await.expect("queues").id;
    assert!(
        payload(&f.db, id)
            .await
            .is_some_and(|p| p.contains("token=abc.def"))
    );
    f.runner.run_due().await.expect("runs");
    assert_eq!(payload(&f.db, id).await, None, "erased once sent");
    let listed = f.jobs.list(&JobFilter::default()).await.expect("lists");
    assert!(!format!("{listed:?}").contains("token"));
    assert!(f.transport.last_to("ALICE@example.com").is_some());
    assert!(f.transport.last_to("nobody@example.com").is_none());
    assert_eq!(f.transport.take().len(), 1);
    assert!(f.transport.sent().is_empty());
    // Composing with a missing template or variable fails up front.
    assert!(matches!(
        f.mailer.compose(
            "missing.template",
            mailbox("a@example.com"),
            &json!({}),
            false
        ),
        Err(Error::NotFound(_))
    ));
    assert!(
        f.mailer
            .compose(
                template::PASSWORD_RESET,
                mailbox("a@example.com"),
                &json!({}),
                false
            )
            .is_err()
    );
}

#[corlith_db::test]
async fn invalid_messages_and_limits_are_refused(db: Db) {
    let f = fixture(db.clone()).await;
    let mut bad = message("alice@example.com", "x");
    bad.subject = "x\r\nBcc: attacker@evil.test".into();
    assert!(matches!(
        f.mailer.send(bad).await,
        Err(Error::Validation(_))
    ));
    assert_eq!(count(&f.db, "jobs").await, 0);
    // A second mailer on the same jobs system would register the handler twice.
    assert!(
        corlith_mail::Mailer::new(
            f.jobs.clone(),
            f.producer.clone(),
            std::sync::Arc::new(corlith_mail::LogTransport),
            corlith_mail::Templates::new(),
            common::config(),
        )
        .is_err()
    );
    let (other, mint) = corlith_jobs::Jobs::new(db);
    assert!(
        corlith_mail::Mailer::new(
            other,
            mint.module("mail", corlith_mail::grants()).expect("valid"),
            std::sync::Arc::new(corlith_mail::LogTransport),
            corlith_mail::Templates::new(),
            MailerConfig {
                global_per_minute: 0,
                ..common::config()
            },
        )
        .is_err()
    );
}
