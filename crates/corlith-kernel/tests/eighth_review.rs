//! Exploit tests for the eighth security review, kernel side, on every backend: self-service
//! audit growth (Y9), the X11 guards one at a time, and the X13 case the review asked for (a
//! revocation taken while a ledger adoption waits is in force, and authenticated, after it).

use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;

use corlith_auth::SignUp;
use corlith_cache::{Clock, ManualClock};
use corlith_core::settings::{MailSection, Registration, SecretText};
use corlith_core::{Error, Settings};
use corlith_db::Db;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::governance::{self, Actor, AuditQuery};
use corlith_kernel::{App, AppBuilder, AppContext, mail};
use corlith_mail::testing::MemoryTransport;
use corlith_plugin::testing::example_guest;
use corlith_plugin::{LedgerEntry, Package, PluginStateStore};
use ed25519_dalek::SigningKey;
use serde_json::json;

async fn open_site(db: Db, clock: Arc<ManualClock>) -> App {
    AppBuilder::testing(db)
        .clock(clock)
        .mail_transport(Arc::new(MemoryTransport::new()))
        .settings(|settings| settings.accounts.registration = Registration::Open)
        .build()
        .await
        .expect("builds")
}

async fn run_jobs(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
}

async fn audited(ctx: &AppContext, action: &str) -> Vec<serde_json::Value> {
    governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 500,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
    .into_iter()
    .map(|entry| serde_json::to_value(entry).expect("json"))
    .collect()
}

// ---------------------------------------------------------------------------------------
// Y9

/// Sign up a fresh address for each of `numbers`, each from its own network, so admission lets
/// every one through.
async fn sign_up(ctx: &AppContext, numbers: std::ops::Range<usize>) {
    let requests = ctx.mail.requests().expect("sign-up is open");
    for n in numbers {
        let ip = IpAddr::V6(Ipv6Addr::new(
            0x2001,
            0xdb8,
            u16::try_from(n).expect("small"),
            1,
            0,
            0,
            0,
            1,
        ));
        requests
            .request_registration(SignUp::new(format!("fresh{n}@flood.example")), Some(ip))
            .await
            .expect("answered");
        if n % 50 == 49 {
            run_jobs(ctx).await;
        }
    }
    run_jobs(ctx).await;
}

/// Y9: an attacker within the admission buckets signs up fresh addresses as fast as they are
/// admitted. Each wrote a hash-chained audit row before; now at most
/// `SELF_SERVICE_AUDIT_PER_HOUR` per action and hour are written one by one, the rest are
/// counted and recorded as one summary row, and the chain still verifies.
#[corlith_db::test]
async fn y9_a_sign_up_flood_does_not_write_an_audit_row_per_request(db: Db) {
    // One hour of the site's clock, however long the flood takes and whenever it begins.
    let app = open_site(db, ManualClock::new(chrono::Utc::now())).await;
    let ctx = app.context();
    let cap = usize::try_from(governance::SELF_SERVICE_AUDIT_PER_HOUR).expect("small");
    let flood = cap + 40;
    sign_up(ctx, 0..flood).await;
    let rows = audited(ctx, "user.sign_up").await.len();
    assert!(
        rows <= cap,
        "Y9: {rows} audit rows for {flood} self-service sign-ups (at most {cap} expected)"
    );
    assert_eq!(rows, cap, "the first ones are recorded one by one");
    // The hourly prune records what was only counted.
    governance::prune_sign_ups(ctx).await.expect("prunes");
    let summaries = audited(ctx, "user.self_service_summary").await;
    assert_eq!(summaries.len(), 1, "{summaries:?}");
    let text = summaries[0].to_string();
    assert!(
        text.contains("user.sign_up") && text.contains(&(flood - cap).to_string()),
        "the summary counts the requests not recorded one by one: {text}"
    );
    assert!(
        governance::verify_audit_chain(ctx)
            .await
            .expect("verifies")
            .intact
    );
}

/// Y9, across the end of an hour: the next hour has a cap of its own, and what the hour before
/// only counted is recorded with its first request.
#[corlith_db::test]
async fn y9_the_cap_is_that_of_an_hour_of_the_sites_clock(db: Db) {
    let hour = chrono::DateTime::from_timestamp(chrono::Utc::now().timestamp() / 3600 * 3600, 0)
        .expect("a time");
    let clock = ManualClock::new(hour + chrono::TimeDelta::seconds(3599));
    let app = open_site(db, clock.clone()).await;
    let ctx = app.context();
    let cap = usize::try_from(governance::SELF_SERVICE_AUDIT_PER_HOUR).expect("small");
    sign_up(ctx, 0..cap + 7).await;
    assert_eq!(audited(ctx, "user.sign_up").await.len(), cap);
    assert!(audited(ctx, "user.self_service_summary").await.is_empty());
    clock.advance(std::time::Duration::from_secs(1));
    assert_eq!(clock.now(), hour + chrono::TimeDelta::hours(1));
    sign_up(ctx, cap + 7..cap + 9).await;
    assert_eq!(audited(ctx, "user.sign_up").await.len(), cap + 2);
    let summaries = audited(ctx, "user.self_service_summary").await;
    assert_eq!(summaries.len(), 1, "{summaries:?}");
    assert_eq!(summaries[0]["summary"]["counted"]["user.sign_up"], 7);
    assert_eq!(summaries[0]["summary"]["since"], hour.to_rfc3339());
}

// ---------------------------------------------------------------------------------------
// X11, one guard at a time

fn with_mail(mail: serde_json::Value) -> Settings {
    Settings {
        mail: serde_json::from_value::<MailSection>(mail).expect("section"),
        ..Settings::default()
    }
}

/// X11, the password guard alone: a password of the wrong type gets the fixed message that
/// names the setting and says its value is not shown, whatever serde would have said (with
/// only the redaction, the message would be serde's, about "a string", without the setting).
#[test]
fn x11_the_password_guard_alone_answers_with_a_fixed_message() {
    for password in [
        json!(917_364_528_u64),
        json!(1.5),
        json!(true),
        json!({"k": 1}),
    ] {
        let error = mail::mail_settings(&with_mail(
            json!({ "transport": "smtp", "host": "h", "password": password }),
        ))
        .expect_err("refused");
        let message = error.to_string();
        assert!(
            message.contains("mail.password") && message.contains("not shown"),
            "X11: a mistyped password did not get the fixed message: {message}"
        );
    }
}

/// X11, the redaction alone: a value of another setting that serde quotes (no password is
/// involved, so the password guard cannot help) never reaches the message.
#[test]
fn x11_the_redaction_alone_blanks_other_quoted_values() {
    for mail in [
        json!({ "transport": "smtp", "host": "h", "port": "s3cr3t-in-the-port" }),
        json!({ "transport": "smtp", "host": "h", "port": 917_364_528_u64 }),
        json!({ "transport": "s3cr3t-transport", "host": "h" }),
    ] {
        let error = mail::mail_settings(&with_mail(mail)).expect_err("refused");
        let message = error.to_string();
        for secret in ["s3cr3t", "917364528"] {
            assert!(
                !message.contains(secret),
                "X11: the start-up error echoes a value: {message}"
            );
        }
        assert!(message.contains("mail"), "{message}");
    }
}

// ---------------------------------------------------------------------------------------
// X13 through the kernel: a revocation while the adoption waits

const LEDGER_KEY_HEX: &str = "0707070707070707070707070707070707070707070707070707070707070707";

fn package(key: &SigningKey, id: &str, version: &str) -> Vec<u8> {
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi_version = \"0.3\"\n\
         capabilities = [\"kv\"]\n\n[[hooks]]\nname = \"page.props\"\n"
    );
    let component = example_guest("hostile").unwrap_or_else(|error| panic!("{error}"));
    let mut package = Package::new(manifest.into_bytes(), component).expect("package");
    package.sign(key);
    package.to_archive().expect("archive")
}

async fn start(db: &Db, dir: &std::path::Path, trusted: &[String], keyed: bool) -> App {
    let trusted = trusted.to_vec();
    AppBuilder::testing(db.clone())
        .plugins_dir(dir)
        .settings(move |settings| {
            settings.plugins.trusted_keys = trusted;
            settings.plugins.ledger_key = keyed.then(|| SecretText::new(LEDGER_KEY_HEX));
        })
        .build()
        .await
        .expect("starts")
}

async fn ledger(db: &Db) -> Vec<LedgerEntry> {
    corlith_kernel::plugins::PluginStateTable::new(db.clone())
        .ledger()
        .await
        .expect("reads")
        .expect("a separate ledger")
}

/// A site set up without a key waits for its ledger key to be adopted (an entry was appended
/// beyond the head last exported). Meanwhile an incident revokes a trusted publisher's key,
/// and the site restarts before the operator decides. After the adoption the revocation is in
/// force (that publisher's release is refused) and is an authenticated ledger entry, also after
/// another restart.
#[corlith_db::test]
async fn x13_a_revocation_while_an_adoption_waits_is_in_force_after_it(db: Db) {
    let dir = tempfile::tempdir().expect("dir");
    let (key, public) = corlith_plugin::generate_keypair();
    let (other, other_public) = corlith_plugin::generate_keypair();
    let trusted = vec![public.clone(), other_public.clone()];
    let unkeyed = start(&db, dir.path(), &trusted, false).await;
    governance::plugins::install(
        unkeyed.context(),
        &Actor::testing_operator(),
        &package(&key, "t", "1.0.0"),
    )
    .await
    .expect("installs");
    drop(unkeyed);
    let entries = ledger(&db).await;
    let tip = entries
        .last()
        .map(corlith_plugin::entry_hash)
        .expect("entries");
    let forged: LedgerEntry = serde_json::from_value(json!({
        "kind": "pin", "id": "t", "key": other_public, "version": "1.0.0",
        "reason": serde_json::to_value(corlith_plugin::PinReason::Approved).expect("reason"),
        "prev": tip, "seq": entries.len(),
    }))
    .expect("an entry");
    let forged_hash = corlith_plugin::entry_hash(&forged);
    corlith_kernel::plugins::PluginStateTable::new(db.clone())
        .append_ledger(&[forged])
        .await
        .expect("appended");

    let app = start(&db, dir.path(), &trusted, true).await;
    assert!(app.context().plugins.manager().ledger_adoption_pending());
    let revoked = other_public.to_ascii_lowercase();
    governance::plugins::revoke_publisher_key(
        app.context(),
        &Actor::testing_operator(),
        None,
        &revoked,
        "incident",
    )
    .await
    .expect("revokes while it waits");
    drop(app);
    let app = start(&db, dir.path(), &trusted, true).await;
    let ctx = app.context().clone();
    assert!(ctx.plugins.manager().ledger_adoption_pending());
    governance::plugins::adopt_ledger(
        &ctx,
        &Actor::testing_operator(),
        &corlith_plugin::AdoptionDecision {
            accept: vec![],
            reject: vec![forged_hash],
        },
    )
    .await
    .expect("adopts");
    drop((ctx, app));

    let key_check = corlith_plugin::LedgerKey::from_hex(LEDGER_KEY_HEX).expect("key");
    for round in 0..2 {
        let app = start(&db, dir.path(), &trusted, true).await;
        let ctx = app.context();
        assert!(!ctx.plugins.manager().ledger_adoption_pending());
        assert!(
            ctx.plugins
                .revoked_keys()
                .await
                .expect("keys")
                .contains_key(&revoked),
            "round {round}: X13: the revocation was lost"
        );
        let entries = ledger(&db).await;
        assert!(
            entries.iter().any(
                |entry| matches!(entry, LedgerEntry::Revocation { key, .. } if *key == revoked)
                    && entry.authentic(&key_check)
            ),
            "round {round}: X13: the revocation is not an authenticated ledger entry"
        );
        let refused = governance::plugins::install(
            ctx,
            &Actor::testing_operator(),
            &package(&other, "n", "1.0.0"),
        )
        .await;
        assert!(
            matches!(refused, Err(Error::AccessDenied(_))),
            "round {round}: X13: a release signed by the key revoked while the adoption waited \
             was not refused: {refused:?}"
        );
        assert_eq!(ctx.plugins.ledger_appends_outside_gate(), 0);
    }
}
