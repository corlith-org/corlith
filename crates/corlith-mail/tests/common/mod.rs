//! Shared fixtures for the mail integration tests.
#![allow(dead_code)] // each test binary uses a different subset

use std::sync::Arc;

use chrono::DateTime;
use corlith_db::Db;
use corlith_db::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
use corlith_jobs::testing::{InlineRunner, ManualClock};
use corlith_jobs::{Jobs, JobsConfig, Producer, ProducerMint};
use corlith_mail::testing::MemoryTransport;
use corlith_mail::{Email, Mailbox, Mailer, MailerConfig, Templates, Transport};

pub fn mailbox(text: &str) -> Mailbox {
    Mailbox::parse(text).expect("valid address")
}

pub fn config() -> MailerConfig {
    MailerConfig {
        from: mailbox("Example Site <site@example.com>"),
        reply_to: Some(mailbox("help@example.com")),
        per_recipient_per_hour: 3,
        global_per_minute: 100,
        reset_per_minute: 100,
        verification_per_minute: 100,
        admission: corlith_mail::AdmissionLimits::default(),
        max_attempts: 3,
    }
}

pub struct Fixture {
    pub db: Db,
    pub jobs: Jobs,
    pub mint: ProducerMint,
    /// `module:mail`.
    pub producer: Producer,
    pub clock: ManualClock,
    pub runner: InlineRunner,
    pub transport: MemoryTransport,
    pub mailer: Mailer,
}

pub async fn migrate(db: &Db) {
    db.migrate(corlith_jobs::SCHEMA).await.expect("jobs schema");
    db.migrate(corlith_mail::SCHEMA).await.expect("mail schema");
}

/// Migrated jobs and mail schemas, a manual clock, an inline runner and a recording
/// transport; backoff without jitter.
pub async fn fixture(db: Db) -> Fixture {
    fixture_with(db, config()).await
}

pub async fn fixture_with(db: Db, config: MailerConfig) -> Fixture {
    let transport = MemoryTransport::new();
    fixture_using(db, config, Arc::new(transport.clone()), transport).await
}

pub async fn fixture_using(
    db: Db,
    config: MailerConfig,
    transport: Arc<dyn Transport>,
    recorder: MemoryTransport,
) -> Fixture {
    migrate(&db).await;
    let clock =
        ManualClock::starting_at(DateTime::from_timestamp(1_800_000_000, 0).expect("valid"));
    let mut jobs_config = JobsConfig::default();
    jobs_config.backoff.jitter = false;
    let (jobs, mint) = Jobs::builder(db.clone())
        .config(jobs_config)
        .manual_time(clock.shared())
        .build();
    let producer = mint
        .module("mail", corlith_mail::grants())
        .expect("valid producer");
    let mailer = Mailer::new(
        jobs.clone(),
        producer.clone(),
        transport,
        Templates::with_defaults(),
        config,
    )
    .expect("mailer");
    Fixture {
        runner: InlineRunner::new(jobs.clone()),
        db,
        jobs,
        mint,
        producer,
        clock,
        transport: recorder,
        mailer,
    }
}

/// A plain message to `to`.
pub fn message(to: &str, subject: &str) -> Email {
    Email::builder(mailbox("Example Site <site@example.com>"))
        .to(mailbox(to))
        .subject(subject)
        .text(format!("Body of {subject}"))
        .build()
        .expect("valid message")
}

pub async fn count(db: &Db, table: &'static str) -> i64 {
    let (count,): (i64,) = db
        .fetch_one(
            &Query::select()
                .expr(Func::count(Expr::col(Asterisk)))
                .from(table)
                .to_owned(),
        )
        .await
        .expect("count");
    count
}

/// The stored payload of job `id`, as text (`None` once erased).
pub async fn payload(db: &Db, id: uuid::Uuid) -> Option<String> {
    let (payload,): (Option<corlith_db::sqlx::types::Json<serde_json::Value>>,) = db
        .fetch_one(
            &Query::select()
                .column("payload")
                .from("jobs")
                .and_where(Expr::col("id").eq(id))
                .to_owned(),
        )
        .await
        .expect("job row");
    payload.map(|json| json.0.to_string())
}
