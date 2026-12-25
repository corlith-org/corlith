//! Mail in the kernel: `[mail]` is validated with the environment before anything starts, the
//! mailer's producer is minted by the kernel with exactly the mail job types on the `mail`
//! queue, and the password-changed notice follows a password change made through the
//! authority gate.

use std::sync::Arc;

use corlith_auth::{NewUser, UserStatus};
use corlith_core::settings::{MailSection, Registration};
use corlith_core::{Environment, Error, Settings};
use corlith_db::Db;
use corlith_db::sqlx::types::Json;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{self, Actor};
use corlith_kernel::jobs::{JobFilter, JobState};
use corlith_kernel::{AppBuilder, mail};
use corlith_mail::testing::MemoryTransport;
use serde_json::{Value, json};

fn section(value: Value) -> MailSection {
    serde_json::from_value(value).expect("section")
}

fn production(mail: Value) -> Settings {
    let mut settings = Settings::default();
    settings.app.environment = Environment::Production;
    settings.mail = section(mail);
    settings
}

#[test]
fn production_refuses_plaintext_smtp_unless_allowed() {
    let plaintext = json!({ "transport": "smtp", "host": "mail.example.com", "tls": "none" });
    let error = mail::mail_settings(&production(plaintext.clone())).expect_err("refused");
    assert!(matches!(error, Error::Config(_)));
    assert!(error.to_string().contains("allow_plaintext"), "{error}");
    let mut allowed = plaintext.clone();
    allowed["allow_plaintext"] = json!(true);
    mail::mail_settings(&production(allowed)).expect("explicitly allowed");
    // Development may use a local catcher, and encrypted SMTP is fine anywhere.
    let mut development = production(plaintext);
    development.app.environment = Environment::Development;
    mail::mail_settings(&development).expect("development");
    mail::mail_settings(&production(
        json!({ "transport": "smtp", "host": "mail.example.com" }),
    ))
    .expect("start_tls");
    // Unknown keys and wrong types are configuration errors naming the section.
    let error = mail::mail_settings(&production(json!({ "port": "many" }))).expect_err("refused");
    assert!(
        error
            .to_string()
            .starts_with("invalid configuration: mail:"),
        "{error}"
    );
    let error =
        mail::mail_settings(&production(json!({ "tls_mode": "none" }))).expect_err("misspelt");
    assert!(error.to_string().contains("mail.tls_mode"), "{error}");
    assert!(
        mail::mail_settings(&Settings::default()).is_ok(),
        "the default is the log transport"
    );
}

#[test]
fn the_password_is_never_shown() {
    let settings = Settings {
        mail: section(
            json!({ "transport": "smtp", "host": "h", "username": "u", "password": "hunter2-secret" }),
        ),
        ..Settings::default()
    };
    assert!(!format!("{settings:?}").contains("hunter2-secret"));
    assert!(
        !serde_json::to_string(&settings)
            .expect("json")
            .contains("hunter2-secret")
    );
    // The mail crate still gets it.
    assert_eq!(
        mail::mail_settings(&settings)
            .expect("valid")
            .password
            .as_deref(),
        Some("hunter2-secret")
    );
}

#[corlith_db::test]
async fn a_bad_mail_section_stops_the_start(db: Db) {
    let error = AppBuilder::testing(db)
        .settings(|settings| settings.mail = section(json!({ "transport": "smtp" })))
        .build()
        .await
        .expect_err("no host");
    assert!(error.to_string().contains("mail.host"), "{error}");
}

#[corlith_db::test]
async fn open_registration_needs_a_transport_and_mail_makes_it_start(db: Db) {
    let error = AppBuilder::testing(db.clone())
        .settings(|settings| settings.accounts.registration = Registration::Open)
        .build()
        .await
        .expect_err("log transport");
    assert!(
        error.to_string().contains("accounts.registration"),
        "{error}"
    );
    // SMTP configured (nothing connects at startup), or a transport from the builder.
    let smtp = AppBuilder::testing(db.clone())
        .settings(|settings| {
            settings.accounts.registration = Registration::Open;
            settings.mail = section(
                json!({ "transport": "smtp", "host": "127.0.0.1", "port": 1, "tls": "none" }),
            );
        })
        .build()
        .await
        .expect("starts");
    assert_eq!(smtp.context().mail.transport_kind(), "smtp");
    assert!(smtp.context().mail.registration_open());
    let custom = AppBuilder::testing(db)
        .mail_transport(Arc::new(MemoryTransport::new()))
        .settings(|settings| settings.accounts.registration = Registration::Open)
        .build()
        .await
        .expect("starts");
    assert_eq!(custom.context().mail.transport_kind(), "custom");
}

#[corlith_db::test]
async fn the_mailers_producer_is_the_kernels_and_holds_only_mail(db: Db) {
    let transport = MemoryTransport::new();
    let app = AppBuilder::testing(db)
        .mail_transport(Arc::new(transport.clone()))
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let email = ctx
        .mail
        .mailer()
        .compose(
            "account.password_changed",
            corlith_mail::Mailbox::parse("a@example.com").expect("address"),
            &json!({ "site_name": "S", "reset_link": "http://x" }),
            false,
        )
        .expect("composes");
    ctx.mail.mailer().send(email).await.expect("queued");
    let jobs = ctx
        .jobs
        .jobs()
        .list(&JobFilter {
            queue: Some("mail".to_owned()),
            ..JobFilter::default()
        })
        .await
        .expect("lists");
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].producer, "module:mail");
    assert_eq!(jobs[0].job_type, "mail.send");
    assert_eq!(jobs[0].state, JobState::Pending);
    // The mail module's name is reserved: no application module can take its producer.
    assert!(corlith_kernel::is_reserved("mail"));
    // The worker serves the mail queue by default.
    assert!(ctx.jobs.settings().queues.contains_key("mail"));
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
    assert_eq!(transport.sent().len(), 1);
}

async fn alice(ctx: &corlith_kernel::AppContext) -> corlith_auth::User {
    ctx.users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("alice", "alice@example.com", "correct horse battery staple"),
        )
        .await
        .expect("creates")
}

#[corlith_db::test]
async fn a_password_change_through_the_gate_sends_the_notice_only_where_mail_is_sent(db: Db) {
    // Log transport: nothing leaves the site, so nothing is queued.
    let quiet = AppBuilder::testing(db.clone())
        .build()
        .await
        .expect("builds");
    let user = alice(quiet.context()).await;
    governance::set_password(
        quiet.context(),
        &Actor::testing_system(),
        user.id,
        "another good passphrase 1",
    )
    .await
    .expect("changed");
    let queued = quiet
        .context()
        .jobs
        .matching(&JobFilter {
            queue: Some("mail".to_owned()),
            ..JobFilter::default()
        })
        .await
        .expect("counts");
    assert_eq!(queued, 0);
    drop(quiet);

    let transport = MemoryTransport::new();
    let app = AppBuilder::testing(db)
        .mail_transport(Arc::new(transport.clone()))
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    governance::set_password(
        ctx,
        &Actor::testing_system(),
        user.id,
        "yet another good passphrase 2",
    )
    .await
    .expect("changed");
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
    let mails = transport.sent();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].to[0].address(), "alice@example.com");
    assert!(mails[0].subject.contains("password was changed"));

    // A blocked account is not written to.
    governance::set_user_status(ctx, &Actor::testing_system(), user.id, UserStatus::Blocked)
        .await
        .expect("blocked");
    governance::set_password(
        ctx,
        &Actor::testing_system(),
        user.id,
        "a third good passphrase 3",
    )
    .await
    .expect("changed");
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
    assert_eq!(transport.sent().len(), 1);
}

/// Sixteenth review G10: whoever changes an address can have a password reset sent there, so the
/// address that was confirmed hears of it, and the new one is not told whose account it was.
#[corlith_db::test]
async fn g10_a_changed_address_is_told_to_the_one_it_was(db: Db) {
    let transport = MemoryTransport::new();
    let app = AppBuilder::testing(db)
        .mail_transport(Arc::new(transport.clone()))
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let user = alice(ctx).await;
    let change = |username: &str, email: &str| governance::UserChange {
        username: username.to_owned(),
        email: email.to_owned(),
        status: UserStatus::Active,
        roles: Vec::new(),
        password: None,
    };
    let sent = async || {
        InlineRunner::new(ctx.jobs.jobs().clone())
            .run_due()
            .await
            .expect("runs");
        transport.sent()
    };
    let update = async |to: governance::UserChange| {
        governance::update_user(ctx, &Actor::testing_system(), user.id, to, &[])
            .await
            .expect("changed");
    };
    // Another name is no other address.
    update(change("alicia", "alice@example.com")).await;
    assert!(sent().await.is_empty());

    update(change("alicia", "mallory@example.com")).await;
    let mails = sent().await;
    assert_eq!(mails.len(), 1, "one notice, to the old address alone");
    assert_eq!(mails[0].to[0].address(), "alice@example.com");
    assert!(
        mails[0].subject.contains("email address"),
        "{}",
        mails[0].subject
    );
    let text = mails[0].text.as_deref().unwrap_or_default();
    assert!(!text.contains("mallory"), "{text}");

    // Nobody confirmed the new one: its next change is told to nobody.
    update(change("alicia", "third@example.com")).await;
    assert_eq!(sent().await.len(), 1);
}

/// Exploit (seventy-seventh review BR5): the address is written with another letter case first, which
/// is told to nobody, and then changed for good; or the account is blocked before. The address its
/// owner confirmed hears of the change either way.
#[corlith_db::test]
async fn br5_no_detour_silences_the_notice_of_a_changed_address(db: Db) {
    let transport = MemoryTransport::new();
    let app = AppBuilder::testing(db)
        .mail_transport(Arc::new(transport.clone()))
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    let user = alice(ctx).await;
    let gate = corlith_auth::testing::authorized();
    let bob = NewUser::new("bob", "bob@example.com", "correct horse battery staple");
    let bob = ctx.users.create(&gate, bob).await.expect("creates");
    let sent = async || {
        InlineRunner::new(ctx.jobs.jobs().clone())
            .run_due()
            .await
            .expect("runs");
        transport.sent()
    };
    let update = async |user: &corlith_auth::User, email: &str, status: UserStatus| {
        let to = governance::UserChange {
            username: user.username.clone(),
            email: email.to_owned(),
            status,
            roles: Vec::new(),
            password: None,
        };
        governance::update_user(ctx, &Actor::testing_system(), user.id, to, &[])
            .await
            .expect("changed")
    };
    let confirmed = async || {
        let at = ctx.users.email_verified_at(user.id).await.expect("read");
        at.is_some()
    };
    let written = update(&user, "Alice@Example.com", UserStatus::Active).await;
    assert_eq!(written.email, "Alice@Example.com");
    assert!(sent().await.is_empty(), "the same address");
    assert!(confirmed().await, "and as confirmed as before");

    update(&user, "mallory@example.com", UserStatus::Active).await;
    let mails = sent().await;
    assert_eq!(mails.len(), 1, "told");
    assert_eq!(mails[0].to[0].address(), "Alice@Example.com");
    assert!(!confirmed().await);

    update(&bob, "BOB@example.com", UserStatus::Blocked).await;
    assert_eq!(sent().await.len(), 1, "the same address");
    update(&bob, "third@example.com", UserStatus::Blocked).await;
    let mails = sent().await;
    assert_eq!(mails.len(), 2, "a blocked account's address is told too");
    assert_eq!(mails[1].to[0].address(), "BOB@example.com");
}

#[corlith_db::test]
async fn account_mail_follows_the_language_of_the_request_that_caused_it(db: Db) {
    let transport = MemoryTransport::new();
    let app = AppBuilder::testing(db)
        .mail_transport(Arc::new(transport.clone()))
        .build()
        .await
        .expect("builds");
    let ctx = app.context();
    // The mail's language is one of the site's: French is one here.
    let mut languages = corlith_kernel::language::LanguageSettings::default();
    languages
        .languages
        .push(corlith_kernel::language::Language {
            code: "fr".into(),
            name: "Français".into(),
            direction: corlith_kernel::language::Direction::Ltr,
            enabled: true,
            prefix: None,
            domain: None,
        });
    corlith_kernel::language::save_settings(ctx, &Actor::testing_operator(), languages)
        .await
        .expect("languages");
    let user = alice(ctx).await;
    let french = ctx.interface.built("fr", false).await.expect("builds");
    corlith_i18n::within(french.messages.clone(), async {
        governance::set_password(
            ctx,
            &Actor::testing_system(),
            user.id,
            "yet another good passphrase 2",
        )
        .await
        .expect("changed");
        ctx.mail
            .two_step_changed(
                &user,
                corlith_core::msg!("kernel-two-step-change-new-codes"),
                None,
            )
            .await;
    })
    .await;
    // A request in no language (English) is mailed in English.
    ctx.mail
        .two_step_changed(
            &user,
            corlith_core::msg!("kernel-two-step-change-new-codes"),
            None,
        )
        .await;
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
    let mails = transport.sent();
    assert_eq!(mails.len(), 3);
    let by_subject = |part: &str| mails.iter().find(|mail| mail.subject.contains(part));
    let changed = by_subject("a été modifié").expect("the password notice is in French");
    assert!(
        changed
            .text
            .as_deref()
            .unwrap_or_default()
            .contains("Bonjour")
    );
    let two_step = by_subject("Connexion en deux étapes").expect("the two-step notice is French");
    assert!(
        two_step
            .text
            .as_deref()
            .unwrap_or_default()
            .contains("De nouveaux codes de récupération ont été créés"),
        "{:?}",
        two_step.text
    );
    let english = by_subject("Two-step sign-in on").expect("the English one");
    assert!(
        english
            .text
            .as_deref()
            .unwrap_or_default()
            .contains("New recovery codes were made for your account")
    );
}

/// Runs the one mail job that waits, of a notice to alice: its address is in a sensitive job,
/// and gone from it once the job is final.
async fn sent_and_erased(db: &Db, ctx: &corlith_kernel::AppContext, transport: &MemoryTransport) {
    let stored = async || -> Vec<(bool, Option<Json<Value>>)> {
        db.fetch_all(
            &corlith_db::sea_query::Query::select()
                .columns(["sensitive", "payload"])
                .from("jobs")
                .to_owned(),
        )
        .await
        .expect("read")
    };
    let text = |payload: &Option<Json<Value>>| {
        payload
            .as_ref()
            .map_or_else(String::new, |json| json.0.to_string())
    };
    let waiting = stored().await;
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].0, "the job is sensitive");
    let payload = text(&waiting[0].1);
    assert!(payload.contains("alice@example.com"), "{payload}");
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
    assert_eq!(transport.sent().len(), 1);
    let done = stored().await;
    let payload = text(&done[0].1);
    assert!(!payload.contains("alice@example.com"), "{payload}");
}

/// A site that sends mail, and alice, whose address counts as confirmed.
async fn with_alice(db: &Db) -> (corlith_kernel::App, MemoryTransport, corlith_auth::User) {
    let transport = MemoryTransport::new();
    let app = AppBuilder::testing(db.clone())
        .mail_transport(Arc::new(transport.clone()))
        .build()
        .await
        .expect("builds");
    let user = alice(app.context()).await;
    (app, transport, user)
}

#[corlith_db::test]
async fn the_password_changed_notice_leaves_no_address_in_the_queue(db: Db) {
    let (app, transport, user) = with_alice(&db).await;
    let ctx = app.context();
    governance::set_password(
        ctx,
        &Actor::testing_system(),
        user.id,
        "another good passphrase 1",
    )
    .await
    .expect("changed");
    sent_and_erased(&db, ctx, &transport).await;
}

#[corlith_db::test]
async fn the_changed_address_notice_leaves_no_address_in_the_queue(db: Db) {
    let (app, transport, user) = with_alice(&db).await;
    let ctx = app.context();
    ctx.mail.address_changed(&user).await;
    sent_and_erased(&db, ctx, &transport).await;
}

#[corlith_db::test]
async fn the_two_step_notice_leaves_no_address_in_the_queue(db: Db) {
    let (app, transport, user) = with_alice(&db).await;
    let ctx = app.context();
    let change = corlith_core::msg!("kernel-two-step-change-new-codes");
    ctx.mail.two_step_changed(&user, change, None).await;
    sent_and_erased(&db, ctx, &transport).await;
}
