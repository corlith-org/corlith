//! The language of account mail composed by background jobs, on every backend: the language of
//! the request that caused it (recorded in the job, checked against the site's enabled
//! languages when the job runs), unless the account chose its own; never a way to learn
//! whether an address has an account, nor to change anything of a message but its wording.

use std::sync::Arc;

use corlith_auth::{NewUser, RequestOutcome, SignUp, User};
use corlith_core::settings::Registration;
use corlith_db::Db;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::Actor;
use corlith_kernel::language::{self, Direction, Language, LanguageSettings};
use corlith_kernel::{App, AppBuilder, AppContext};
use corlith_mail::Email;
use corlith_mail::testing::MemoryTransport;

async fn site(db: Db, transport: &MemoryTransport) -> App {
    let app = AppBuilder::testing(db)
        .mail_transport(Arc::new(transport.clone()))
        .settings(|settings| settings.accounts.registration = Registration::Open)
        .build()
        .await
        .expect("builds");
    languages(app.context(), true).await;
    app
}

/// English (the site language), French (enabled or not) and Spanish (configured, disabled).
async fn languages(ctx: &AppContext, french: bool) {
    let mut settings = LanguageSettings::default();
    for (code, name, enabled) in [("fr", "Français", french), ("es", "Español", false)] {
        settings.languages.push(Language {
            code: code.into(),
            name: name.into(),
            direction: Direction::Ltr,
            enabled,
            prefix: None,
            domain: None,
        });
    }
    language::save_settings(ctx, &Actor::testing_operator(), settings)
        .await
        .expect("languages");
}

async fn account(ctx: &AppContext, username: &str) -> User {
    ctx.users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(
                username,
                format!("{username}@example.com"),
                "correct horse battery staple",
            ),
        )
        .await
        .expect("account")
}

async fn run_jobs(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
}

/// What a request in `code` (as the site resolved it) does: its messages are the task's.
async fn in_language<F: std::future::Future>(ctx: &AppContext, code: &str, work: F) -> F::Output {
    let messages = if code == "es" {
        // A language the site has but does not enable: no request resolves to it, so this
        // stands for a payload that names it (a forged job, or one queued before it was
        // disabled).
        corlith_i18n::messages(code, false, &corlith_i18n::Additions::default())
    } else {
        ctx.interface
            .built(code, false)
            .await
            .expect("builds")
            .messages
            .clone()
    };
    corlith_i18n::within(messages, work).await
}

async fn reset(ctx: &AppContext, code: &str, address: &str) -> RequestOutcome {
    in_language(ctx, code, async {
        ctx.mail
            .requests()
            .expect("offered")
            .request_password_reset(address, None)
            .await
            .expect("answered")
    })
    .await
}

fn to<'a>(mails: &'a [Email], address: &str) -> Vec<&'a Email> {
    mails
        .iter()
        .filter(|mail| mail.to.iter().any(|to| to.address() == address))
        .collect()
}

fn text(mail: &Email) -> &str {
    mail.text.as_deref().unwrap_or_default()
}

/// Exploit attempt: someone asks for another person's reset link and picks the language. It
/// may choose the wording of the mail (the requester's language is the mail's) — nothing else:
/// the answer and the request path are the same for an address with an account and one
/// without, the account's own language choice wins, the message is the same message (one link
/// to the reset page, one line of subject), and nobody without an account gets anything.
#[corlith_db::test]
async fn attack_the_requester_chooses_only_the_wording_of_someone_elses_reset(db: Db) {
    let transport = MemoryTransport::new();
    let app = site(db, &transport).await;
    let ctx = app.context();
    let alice = account(ctx, "alice").await;
    let carol = account(ctx, "carol").await;
    language::resolve::set_preference(ctx, carol.id, Some("en"))
        .await
        .expect("carol chose English");
    let answers = [
        reset(ctx, "fr", "alice@example.com").await,
        reset(ctx, "fr", "carol@example.com").await,
        reset(ctx, "fr", "nobody@example.com").await,
    ];
    assert!(
        answers
            .iter()
            .all(|answer| matches!(answer, RequestOutcome::Accepted)),
        "{answers:?}"
    );
    run_jobs(ctx).await;
    let mails = transport.sent();
    assert_eq!(mails.len(), 2, "nobody@ gets nothing");
    let french = to(&mails, "alice@example.com");
    let english = to(&mails, "carol@example.com");
    assert_eq!((french.len(), english.len()), (1, 1));
    let (french, english) = (french[0], english[0]);
    assert!(
        french.subject.contains("Réinitialisez"),
        "{}",
        french.subject
    );
    assert!(
        english.subject.contains("Reset your"),
        "{}",
        english.subject
    );
    for mail in [french, english] {
        assert!(!mail.subject.contains('\n') && !mail.subject.contains('\r'));
        let links: Vec<&str> = text(mail)
            .split_whitespace()
            .filter(|word| word.contains("/reset-password?token="))
            .collect();
        assert_eq!(links.len(), 1, "{}", text(mail));
    }
    let _ = alice;
}

/// A language the site does not enable never chooses the mail's: a request recorded in one
/// (forged, or queued before the language was disabled) is mailed in the site language.
#[corlith_db::test]
async fn attack_a_language_the_site_does_not_enable_never_chooses(db: Db) {
    let transport = MemoryTransport::new();
    let app = site(db, &transport).await;
    let ctx = app.context();
    account(ctx, "alice").await;
    account(ctx, "bob").await;
    reset(ctx, "es", "alice@example.com").await;
    reset(ctx, "fr", "bob@example.com").await;
    // French is disabled before the jobs run.
    languages(ctx, false).await;
    run_jobs(ctx).await;
    let mails = transport.sent();
    assert_eq!(mails.len(), 2);
    for mail in &mails {
        assert!(mail.subject.contains("Reset your"), "{}", mail.subject);
    }
}

/// Sign-up mail follows the requester's language; mail about an existing account follows the
/// account's own choice when it made one.
#[corlith_db::test]
async fn sign_up_mail_is_written_in_the_requesters_language(db: Db) {
    let transport = MemoryTransport::new();
    let app = site(db, &transport).await;
    let ctx = app.context();
    let carol = account(ctx, "carol").await;
    language::resolve::set_preference(ctx, carol.id, Some("en"))
        .await
        .expect("carol chose English");
    for address in ["newbie@example.com", "carol@example.com"] {
        in_language(ctx, "fr", async {
            ctx.mail
                .requests()
                .expect("open")
                .request_registration(SignUp::new(address), None)
                .await
                .expect("answered")
        })
        .await;
    }
    run_jobs(ctx).await;
    let mails = transport.sent();
    let newbie = to(&mails, "newbie@example.com");
    assert_eq!(newbie.len(), 1);
    assert!(
        newbie[0].subject.contains("Confirmez"),
        "{}",
        newbie[0].subject
    );
    let carol = to(&mails, "carol@example.com");
    assert_eq!(carol.len(), 1);
    assert!(
        carol[0].subject.contains("Sign-up attempt"),
        "{}",
        carol[0].subject
    );
}

/// Mail composed on the request path (a password changed) follows the account's own choice
/// over the language of the request that caused it.
#[corlith_db::test]
async fn notices_follow_the_accounts_own_language(db: Db) {
    let transport = MemoryTransport::new();
    let app = site(db, &transport).await;
    let ctx = app.context();
    let alice = account(ctx, "alice").await;
    language::resolve::set_preference(ctx, alice.id, Some("fr"))
        .await
        .expect("alice chose French");
    corlith_kernel::governance::set_password(
        ctx,
        &Actor::testing_system(),
        alice.id,
        "another good passphrase 1",
    )
    .await
    .expect("changed");
    run_jobs(ctx).await;
    let mails = transport.sent();
    assert_eq!(mails.len(), 1);
    assert!(
        mails[0].subject.contains("a été modifié"),
        "{}",
        mails[0].subject
    );
}
