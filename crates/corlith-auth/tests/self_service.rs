//! Self-registration with email verification, and password reset.

mod common;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use chrono::{TimeDelta, Utc};
use common::{Harness, PASSWORD, SelfService, config};
use corlith_auth::testing::RecordingNotifier;
use corlith_auth::{
    AccountNotice, LoginOutcome, RequestOutcome, SelfServiceConfig, SignUp, ThrottleConfig,
    TokenPurpose, UserService, UserStatus, UserUpdate,
};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};

const IP: Option<IpAddr> = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7)));
const NEW_PASSWORD: &str = "a different long passphrase";

fn field_error<T: std::fmt::Debug>(result: Result<T, Error>, field: &str) -> Vec<String> {
    match result {
        Err(Error::Validation(errors)) => {
            errors.get(field).iter().map(ToString::to_string).collect()
        }
        other => panic!("expected a validation error on {field}, got {other:?}"),
    }
}

fn generous() -> SelfServiceConfig {
    SelfServiceConfig {
        max_requests_per_email: 100,
        max_requests_per_ip: 100,
        ..SelfServiceConfig::default()
    }
}

async fn token_rows(h: &Harness) -> i64 {
    h.count("user_tokens", None).await
}

async fn register(h: &Harness, username: &str) -> corlith_auth::SecretToken {
    let email = format!("{username}@example.com");
    assert_eq!(
        h.users
            .request_registration(SignUp::new(&email), IP)
            .await
            .expect("requests"),
        RequestOutcome::Accepted
    );
    h.notifier
        .token_for(&email, TokenPurpose::VerifyEmail)
        .expect("verification sent")
}

/// Whether update emails are wanted is said by who holds the link, when they use it, and by the
/// account itself later (eighty-third review BX3).
#[corlith_db::test]
async fn update_emails_are_chosen_with_the_link_and_later_by_the_account(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let gate = corlith_auth::testing::authorized();
    for (name, wanted) in [("quiet", false), ("news", true)] {
        let token = register(&h, name).await;
        let pending = h.users.find_by_email(&format!("{name}@example.com")).await;
        let pending = pending.expect("reads").expect("pending");
        assert!(!h.users.updates_opt_in(pending.id).await.expect("ok"));
        let prepared = h
            .users
            .prepare_verification(token.expose(), name, PASSWORD, IP)
            .await
            .expect("prepares");
        let verified = h
            .users
            .verify_email_prepared(&gate, token.expose(), name, PASSWORD, wanted, prepared)
            .await
            .expect("verifies");
        let (stored, since) = h.users.updates_choice(verified.id).await.expect("reads");
        assert_eq!((stored, since.is_some()), (wanted, wanted), "{name}");
        // Another request to sign up with the address does not touch it.
        let again = SignUp::new(format!("{name}@example.com"));
        let again = h.users.request_registration(again, IP).await;
        assert_eq!(again.expect("requests"), RequestOutcome::Accepted);
        let after = h.users.updates_choice(verified.id).await.expect("reads");
        assert_eq!(after, (stored, since));

        // Saying the same again keeps the time; saying something else is stored.
        let choose = |wanted| h.users.choose_updates(verified.id, wanted);
        choose(wanted).await.expect("stored");
        let after = h.users.updates_choice(verified.id).await.expect("reads");
        assert_eq!(after, (stored, since));
        choose(!wanted).await.expect("stored");
        let (stored, since) = h.users.updates_choice(verified.id).await.expect("reads");
        assert_eq!((stored, since.is_some()), (!wanted, !wanted), "{name}");
    }
}

/// An earlier version stored the choice with the unconfirmed sign-up. It does not count.
#[corlith_db::test]
async fn a_choice_made_before_the_address_was_confirmed_is_dropped(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let gate = corlith_auth::testing::authorized();
    for (name, wanted) in [("quiet", false), ("news", true)] {
        let token = register(&h, name).await;
        let ticked = Query::update()
            .table("users")
            .value("updates_opt_in", true)
            .and_where(Expr::col("email").eq(format!("{name}@example.com")))
            .to_owned();
        assert_eq!(h.db.execute(&ticked).await.expect("ticked"), 1);
        let prepared = h
            .users
            .prepare_verification(token.expose(), name, PASSWORD, IP)
            .await
            .expect("prepares");
        let verified = h
            .users
            .verify_email_prepared(&gate, token.expose(), name, PASSWORD, wanted, prepared)
            .await
            .expect("verifies");
        let (stored, since) = h.users.updates_choice(verified.id).await.expect("reads");
        assert_eq!((stored, since.is_some()), (wanted, wanted), "{name}");
    }
}

#[corlith_db::test]
async fn sign_up_creates_a_pending_account_that_verification_activates(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let token = register(&h, "newbie").await;
    let notices = h.notifier.notices();
    let [
        AccountNotice::VerifyEmail {
            user_id,
            email,
            expires_at,
            ..
        },
    ] = notices.as_slice()
    else {
        panic!("expected one verification notice, got {notices:?}");
    };
    assert_eq!(email, "newbie@example.com");
    let ttl = *expires_at - Utc::now();
    assert!(
        ttl > TimeDelta::hours(23) && ttl <= TimeDelta::hours(24),
        "{ttl}"
    );

    // Pending: exists, unverified, cannot log in, and its token is stored only as a digest.
    // Its username is a placeholder until the link's holder chooses one.
    let pending = h.users.get(*user_id).await.expect("exists");
    assert_eq!(pending.username, corlith_auth::pending_username(pending.id));
    assert_eq!(
        h.users.email_verified_at(pending.id).await.expect("ok"),
        None
    );
    assert!(
        !h.users.updates_opt_in(pending.id).await.expect("ok"),
        "nobody has asked for update emails yet"
    );
    assert!(
        h.users
            .authenticate("newbie@example.com", PASSWORD, IP)
            .await
            .is_err()
    );
    let (stored,): (String,) =
        h.db.fetch_one(
            &Query::select()
                .column("token_hash")
                .from("user_tokens")
                .to_owned(),
        )
        .await
        .expect("one token");
    let (_, secret) = token.expose().split_once('.').expect("id.secret");
    assert!(!stored.contains(secret) && !token.expose().contains(&stored));

    // A password failing the policy is reported and does not use the token up.
    assert_eq!(
        field_error(
            h.users
                .verify_email(
                    &corlith_auth::testing::authorized(),
                    token.expose(),
                    "newbie",
                    "short"
                )
                .await,
            "password"
        ),
        ["must be at least 12 characters"]
    );
    // So does a malformed username.
    assert!(
        !field_error(
            h.users
                .verify_email(
                    &corlith_auth::testing::authorized(),
                    token.expose(),
                    "x",
                    PASSWORD
                )
                .await,
            "username"
        )
        .is_empty()
    );
    let verified = h
        .users
        .verify_email(
            &corlith_auth::testing::authorized(),
            token.expose(),
            "newbie",
            PASSWORD,
        )
        .await
        .expect("verifies");
    assert_eq!(verified.id, pending.id);
    assert_eq!(verified.username, "newbie", "the chosen username");
    assert!(
        h.users
            .email_verified_at(pending.id)
            .await
            .expect("ok")
            .is_some()
    );
    h.users
        .authenticate("newbie@example.com", PASSWORD, IP)
        .await
        .expect("logs in after verification");
    assert!(
        !h.users.updates_opt_in(verified.id).await.expect("ok"),
        "update emails stay off unless the link's holder asks for them"
    );

    // Single use.
    assert_eq!(
        field_error(
            h.users
                .verify_email(
                    &corlith_auth::testing::authorized(),
                    token.expose(),
                    "newbie",
                    PASSWORD
                )
                .await,
            "token"
        ),
        ["is invalid or has expired"]
    );
    assert_eq!(token_rows(&h).await, 0);
}

#[corlith_db::test]
async fn sign_up_answers_alike_for_known_and_unknown_addresses(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let alice = h.user("alice").await;
    let before = h.hashing_stats();

    for email in ["alice@example.com", "brandnew@example.com"] {
        assert_eq!(
            h.users
                .request_registration(SignUp::new(email), IP)
                .await
                .expect("ok"),
            RequestOutcome::Accepted
        );
    }
    // No request hashed anything (no password is taken at this stage).
    assert_eq!(h.hashing_stats(), before);

    let notices = h.notifier.take();
    assert_eq!(notices.len(), 2);
    assert_eq!(
        notices[0],
        AccountNotice::AlreadyRegistered {
            user_id: alice.id,
            email: "alice@example.com".into()
        }
    );
    assert!(matches!(notices[1], AccountNotice::VerifyEmail { .. }));
    assert_eq!(notices[1].email(), "brandnew@example.com");
    assert!(notices[0].token().is_none());

    // Shape errors are reported (they depend only on the input), and so are addresses in a
    // compatibility form (seventh review X4).
    for bad in ["not-an-email", "\u{FF2B}evin@example.com"] {
        let invalid = h.users.request_registration(SignUp::new(bad), IP).await;
        assert!(!field_error(invalid, "email").is_empty(), "{bad}");
    }
}

/// Seventh review X1: a username is chosen at confirmation, by the link's holder; a taken one
/// is reported to them only and leaves the link usable.
#[corlith_db::test]
async fn the_username_is_chosen_when_the_address_is_confirmed(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    h.user("taken").await;
    let link = register(&h, "newbie").await;
    for taken in ["taken", "TAKEN"] {
        assert_eq!(
            field_error(
                h.users
                    .verify_email(
                        &corlith_auth::testing::authorized(),
                        link.expose(),
                        taken,
                        PASSWORD
                    )
                    .await,
                "username"
            ),
            ["is already taken"]
        );
    }
    // The early check (before the lock and the hashing) says the same.
    assert_eq!(
        field_error(
            h.users
                .prepare_verification(link.expose(), "taken", PASSWORD, IP)
                .await,
            "username"
        ),
        ["is already taken"]
    );
    // A bogus token is refused before the username is looked at.
    assert_eq!(
        field_error(
            h.users
                .prepare_verification("garbage", "taken", PASSWORD, IP)
                .await,
            "token"
        ),
        ["is invalid or has expired"]
    );
    let user = h
        .users
        .verify_email(
            &corlith_auth::testing::authorized(),
            link.expose(),
            "newbie",
            PASSWORD,
        )
        .await
        .expect("a free username");
    assert_eq!(user.username, "newbie");
    assert_eq!(user.status, UserStatus::Active);
}

#[corlith_db::test]
async fn signing_up_again_replaces_the_pending_link(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let first = register(&h, "newbie").await;
    let pending = h
        .users
        .find_by_email("newbie@example.com")
        .await
        .expect("ok")
        .expect("pending");
    // The same address again: a new link, sent to the stored address, replaces the first;
    // nothing else about the pending sign-up changes.
    h.users
        .request_registration(SignUp::new("newbie@example.com"), IP)
        .await
        .expect("requests");
    let second = h
        .notifier
        .token_for("newbie@example.com", TokenPurpose::VerifyEmail)
        .expect("sent");
    assert_ne!(first, second);
    assert_eq!(token_rows(&h).await, 1, "one live token per purpose");
    assert_eq!(h.users.get(pending.id).await.expect("exists"), pending);
    assert!(
        h.users
            .verify_email(
                &corlith_auth::testing::authorized(),
                first.expose(),
                "newbie",
                PASSWORD
            )
            .await
            .is_err()
    );
    h.users
        .verify_email(
            &corlith_auth::testing::authorized(),
            second.expose(),
            "newbie",
            PASSWORD,
        )
        .await
        .expect("the latest link works");
}

/// Third review T19 / second review L11, seventh review X4: a case variant of a pending
/// sign-up's address cannot rename it or receive a link; it is treated like the exact address
/// (a fresh link, to the stored address), so a stranger who signed up a variant first cannot
/// block the owner either.
#[corlith_db::test]
async fn t19_a_variant_address_cannot_rename_or_receive_a_pending_sign_up(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    register(&h, "kevin").await;
    let pending = h
        .users
        .find_by_email("kevin@example.com")
        .await
        .expect("ok")
        .expect("pending account");
    assert_eq!(pending.status, UserStatus::Pending, "stored as pending");
    h.notifier.take();
    h.users
        .request_registration(SignUp::new("KEVIN@example.com"), IP)
        .await
        .expect("answered like any request");
    let notices = h.notifier.take();
    assert_eq!(notices.len(), 1);
    assert_eq!(
        notices[0].email(),
        "kevin@example.com",
        "the stored address"
    );
    assert_eq!(h.users.get(pending.id).await.expect("exists"), pending);
    let link = match &notices[0] {
        AccountNotice::VerifyEmail { token, .. } => token.clone(),
        other => panic!("expected a link, got {other:?}"),
    };
    let verified = h
        .users
        .verify_email(
            &corlith_auth::testing::authorized(),
            link.expose(),
            "kevin",
            PASSWORD,
        )
        .await
        .expect("the owner confirms");
    assert_eq!(verified.status, UserStatus::Active);
    assert_eq!(verified.email, "kevin@example.com");

    // Variants are the same address everywhere else too: no second account.
    let error = h
        .users
        .create(
            &corlith_auth::testing::authorized(),
            corlith_auth::NewUser::new("kevin2", "\u{212A}EVIN@example.com", PASSWORD),
        )
        .await;
    assert_eq!(field_error(error, "email"), ["is already in use"]);
}

#[corlith_db::test]
async fn expired_sign_ups_are_pruned_and_their_tokens_refused(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let token = register(&h, "slowpoke").await;
    let past = common::ago(2 * 24 * 60 * 60);
    h.set_all("user_tokens", "expires_at", past).await;
    assert_eq!(
        field_error(
            h.users
                .verify_email(
                    &corlith_auth::testing::authorized(),
                    token.expose(),
                    "slowpoke",
                    PASSWORD
                )
                .await,
            "token"
        ),
        ["is invalid or has expired"]
    );
    // Recent pending accounts survive pruning even without a live token...
    register(&h, "other").await;
    let slowpoke = || async {
        h.users
            .find_by_email("slowpoke@example.com")
            .await
            .expect("ok")
    };
    assert!(slowpoke().await.is_some());
    // ...old ones do not, which frees their address.
    h.db.execute(
        &Query::update()
            .table("users")
            .value("created_at", past)
            .and_where(Expr::col("email").eq("slowpoke@example.com"))
            .to_owned(),
    )
    .await
    .expect("ages");
    let fresh = register(&h, "slowpoke").await;
    h.users
        .verify_email(
            &corlith_auth::testing::authorized(),
            fresh.expose(),
            "slowpoke",
            PASSWORD,
        )
        .await
        .expect("a new sign-up for the freed address works");
}

/// Seventh review X4/X10: a pending sign-up lives at most `pending_lifetime`, however many
/// fresh links keep it going, and the scheduled prune removes it whether or not sign-up is
/// open.
#[corlith_db::test]
async fn x4_a_pending_sign_up_has_a_bounded_lifetime(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    register(&h, "lingering").await;
    // A fresh link was just issued, but the sign-up itself is older than its lifetime.
    let lifetime = SelfServiceConfig::default().pending_lifetime;
    let old = common::ago(i64::try_from(lifetime.as_secs()).expect("fits") + 60);
    h.db.execute(
        &Query::update()
            .table("users")
            .value("created_at", old)
            .and_where(Expr::col("email").eq("lingering@example.com"))
            .to_owned(),
    )
    .await
    .expect("ages");
    assert_eq!(token_rows(&h).await, 1, "a live link");
    let pruned = h
        .users
        .prune_sign_ups(&corlith_auth::testing::authorized())
        .await
        .expect("prunes");
    assert_eq!(pruned, 1, "X4: a pending sign-up outlived its lifetime");
    assert_eq!(token_rows(&h).await, 0, "its link goes with it");
    assert!(
        h.users
            .find_by_email("lingering@example.com")
            .await
            .expect("ok")
            .is_none()
    );
}

#[corlith_db::test]
async fn tokens_are_refused_whatever_is_wrong_with_them(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let verify = register(&h, "newbie").await;
    h.user("bob").await;
    h.users
        .request_password_reset("bob@example.com", IP)
        .await
        .expect("requests");
    let reset = h
        .notifier
        .token_for("bob@example.com", TokenPurpose::PasswordReset)
        .expect("sent");

    let (id, secret) = reset.expose().split_once('.').expect("id.secret");
    let mut flipped = secret.to_owned();
    flipped.replace_range(0..1, if secret.starts_with('0') { "1" } else { "0" });
    let unknown_id = format!("{}.{secret}", uuid::Uuid::now_v7().simple());
    for bad in [
        String::new(),
        "garbage".to_owned(),
        format!("{id}.{flipped}"),
        unknown_id,
        // Right token, wrong purpose.
        verify.expose().to_owned(),
    ] {
        assert_eq!(
            field_error(
                h.users
                    .reset_password(&corlith_auth::testing::authorized(), &bad, NEW_PASSWORD)
                    .await,
                "token"
            ),
            ["is invalid or has expired"],
            "{bad}"
        );
    }
    assert!(
        h.users
            .verify_email(
                &corlith_auth::testing::authorized(),
                reset.expose(),
                "newbie",
                NEW_PASSWORD
            )
            .await
            .is_err()
    );
    // None of that used anything up.
    h.users
        .reset_password(
            &corlith_auth::testing::authorized(),
            reset.expose(),
            NEW_PASSWORD,
        )
        .await
        .expect("still valid");
}

#[corlith_db::test]
async fn password_reset_replaces_the_password_and_ends_sessions(db: Db) {
    let throttle = ThrottleConfig {
        max_failures_per_identifier: 2,
        ..ThrottleConfig::default()
    };
    let h = Harness::with_config(db, throttle, generous()).await;
    let bob = h.user("bob").await;
    let LoginOutcome::Success {
        credential_epoch, ..
    } = h
        .users
        .authenticate_detailed("bob", PASSWORD, IP)
        .await
        .expect("ok")
    else {
        panic!("logs in");
    };
    let session = Some(bob.id);
    assert!(
        h.access
            .principal_for_session(session, credential_epoch)
            .await
            .expect("resolves")
            .is_authenticated()
    );

    // Someone locks bob out.
    for _ in 0..2 {
        assert!(
            h.users
                .authenticate("bob", "wrong password!", IP)
                .await
                .is_err()
        );
    }
    assert!(matches!(
        h.users
            .authenticate_detailed("bob", PASSWORD, IP)
            .await
            .expect("ok"),
        LoginOutcome::Throttled { .. }
    ));

    // Two requests: only the latest link works, and only once.
    for _ in 0..2 {
        assert_eq!(
            h.users
                .request_password_reset(" BOB@example.com ", IP)
                .await
                .expect("ok"),
            RequestOutcome::Accepted
        );
    }
    let notices = h.notifier.notices();
    let [first, second] = notices.as_slice() else {
        panic!("two notices: {notices:?}");
    };
    let AccountNotice::PasswordReset {
        user_id,
        email,
        expires_at,
        token,
    } = second
    else {
        panic!("reset notice");
    };
    assert_eq!((*user_id, email.as_str()), (bob.id, "bob@example.com"));
    assert!(*expires_at - Utc::now() <= TimeDelta::hours(1));
    let (_, first_token) = first.token().expect("token");
    assert!(
        h.users
            .reset_password(
                &corlith_auth::testing::authorized(),
                first_token.expose(),
                NEW_PASSWORD
            )
            .await
            .is_err()
    );

    let user = h
        .users
        .reset_password(
            &corlith_auth::testing::authorized(),
            token.expose(),
            NEW_PASSWORD,
        )
        .await
        .expect("resets");
    assert_eq!(user.id, bob.id);
    assert!(
        h.users
            .reset_password(
                &corlith_auth::testing::authorized(),
                token.expose(),
                "yet another passphrase"
            )
            .await
            .is_err()
    );
    assert_eq!(token_rows(&h).await, 0);

    // The old session is over; the plain resolution (no epoch) is unaffected.
    let new_epoch = h.users.credential_epoch(bob.id).await.expect("epoch");
    assert_eq!(new_epoch, credential_epoch + 1);
    assert!(
        !h.access
            .principal_for_session(session, credential_epoch)
            .await
            .expect("resolves")
            .is_authenticated()
    );
    assert!(
        h.access
            .principal_for(session)
            .await
            .expect("ok")
            .is_authenticated()
    );

    // The reset also lifted the lockout: the new password works at once, the old does not.
    assert!(h.users.authenticate("bob", PASSWORD, IP).await.is_err());
    let LoginOutcome::Success {
        credential_epoch, ..
    } = h
        .users
        .authenticate_detailed("bob", NEW_PASSWORD, IP)
        .await
        .expect("ok")
    else {
        panic!("logs in with the new password");
    };
    assert_eq!(credential_epoch, new_epoch);
    assert!(
        h.access
            .principal_for_session(session, credential_epoch)
            .await
            .expect("resolves")
            .is_authenticated()
    );
}

#[corlith_db::test]
async fn reset_requests_answer_alike_for_every_address(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    h.user("bob").await;
    let blocked = h.user("mallory").await;
    h.users
        .update(
            &corlith_auth::testing::authorized(),
            blocked.id,
            UserUpdate {
                status: Some(UserStatus::Blocked),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("blocks");
    register(&h, "pending").await;
    h.notifier.take();
    let before = h.hashing_stats();

    for email in [
        "bob@example.com",
        "nobody@example.com",
        "mallory@example.com",
        "pending@example.com",
    ] {
        assert_eq!(
            h.users.request_password_reset(email, IP).await.expect("ok"),
            RequestOutcome::Accepted,
            "{email}"
        );
    }
    assert_eq!(h.hashing_stats(), before);
    // Only the active, confirmed account gets a link.
    let notices = h.notifier.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].email(), "bob@example.com");
    assert_eq!(
        field_error(h.users.request_password_reset("nope", IP).await, "email"),
        ["must be a valid email address"]
    );
}

#[corlith_db::test]
async fn a_reset_cannot_revive_a_blocked_account(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let bob = h.user("bob").await;
    h.users
        .request_password_reset("bob@example.com", IP)
        .await
        .expect("ok");
    let token = h
        .notifier
        .token_for("bob@example.com", TokenPurpose::PasswordReset)
        .expect("sent");
    h.users
        .update(
            &corlith_auth::testing::authorized(),
            bob.id,
            UserUpdate {
                status: Some(UserStatus::Blocked),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("blocks");
    assert_eq!(
        field_error(
            h.users
                .reset_password(
                    &corlith_auth::testing::authorized(),
                    token.expose(),
                    NEW_PASSWORD
                )
                .await,
            "token"
        ),
        ["is invalid or has expired"]
    );
}

#[corlith_db::test]
async fn administrative_password_changes_void_reset_links(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let bob = h.user("bob").await;
    h.users
        .request_password_reset("bob@example.com", IP)
        .await
        .expect("ok");
    let token = h
        .notifier
        .token_for("bob@example.com", TokenPurpose::PasswordReset)
        .expect("sent");
    let epoch = h.users.credential_epoch(bob.id).await.expect("epoch");
    h.users
        .set_password(&corlith_auth::testing::authorized(), bob.id, NEW_PASSWORD)
        .await
        .expect("sets");
    assert_eq!(
        h.users.credential_epoch(bob.id).await.expect("epoch"),
        epoch + 1
    );
    assert!(
        h.users
            .reset_password(
                &corlith_auth::testing::authorized(),
                token.expose(),
                PASSWORD
            )
            .await
            .is_err()
    );
}

#[corlith_db::test]
async fn a_token_is_redeemed_at_most_once_under_concurrency(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    h.user("bob").await;
    h.users
        .request_password_reset("bob@example.com", IP)
        .await
        .expect("ok");
    let token = h
        .notifier
        .token_for("bob@example.com", TokenPurpose::PasswordReset)
        .expect("sent");
    let mut redemptions = tokio::task::JoinSet::new();
    for i in 0..12 {
        let users = h.users.clone();
        let token = token.expose().to_owned();
        redemptions.spawn(async move {
            users
                .reset_password(
                    &corlith_auth::testing::authorized(),
                    &token,
                    &format!("concurrent passphrase {i}"),
                )
                .await
        });
    }
    let mut succeeded = 0;
    while let Some(result) = redemptions.join_next().await {
        match result.expect("task completes") {
            Ok(_) => succeeded += 1,
            Err(error) => assert_eq!(
                field_error::<()>(Err(error), "token"),
                ["is invalid or has expired"]
            ),
        }
    }
    assert_eq!(succeeded, 1);
    assert_eq!(
        h.users
            .credential_epoch(
                h.users
                    .find_by_username("bob")
                    .await
                    .expect("ok")
                    .expect("bob")
                    .id
            )
            .await
            .expect("epoch"),
        1
    );
}

#[corlith_db::test]
async fn concurrent_requests_keep_one_live_token(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    h.user("bob").await;
    let mut requests = tokio::task::JoinSet::new();
    for _ in 0..10 {
        let users = h.users.clone();
        requests.spawn(async move { users.request_password_reset("bob@example.com", IP).await });
    }
    while let Some(result) = requests.join_next().await {
        assert_eq!(
            result.expect("completes").expect("ok"),
            RequestOutcome::Accepted
        );
    }
    assert_eq!(token_rows(&h).await, 1);
    // Concurrent sign-ups for one new address create one account.
    let mut sign_ups = tokio::task::JoinSet::new();
    for _ in 0..6 {
        let users = h.users.clone();
        sign_ups.spawn(async move {
            users
                .request_registration(SignUp::new("race@example.com"), IP)
                .await
        });
    }
    while let Some(result) = sign_ups.join_next().await {
        assert_eq!(
            result.expect("completes").expect("ok"),
            RequestOutcome::Accepted
        );
    }
    let accounts = h.count("users", Some(("email", "race@example.com"))).await;
    assert_eq!(accounts, 1);
}

#[corlith_db::test]
async fn requests_are_limited_per_address_and_per_ip(db: Db) {
    let limits = SelfServiceConfig {
        max_requests_per_email: 2,
        max_requests_per_ip: 3,
        request_window: Duration::from_secs(600),
        ..SelfServiceConfig::default()
    };
    let h = Harness::with_self_service(db, limits).await;
    h.user("bob").await;
    let other_ip = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 8)));
    // Per address, counted alike whether or not it has an account.
    for email in ["bob@example.com", "nobody@example.com"] {
        for _ in 0..2 {
            assert_eq!(
                h.users
                    .request_password_reset(email, None)
                    .await
                    .expect("ok"),
                RequestOutcome::Accepted
            );
        }
        let RequestOutcome::Throttled { retry_after } = h
            .users
            .request_password_reset(&email.to_uppercase(), None)
            .await
            .expect("ok")
        else {
            panic!("{email} throttled");
        };
        assert!(retry_after > Duration::from_secs(590), "{retry_after:?}");
    }
    assert_eq!(
        h.notifier.take().len(),
        2,
        "throttled requests send nothing"
    );

    // Per IP, across addresses; sign-up and reset are counted separately.
    for i in 0..3 {
        assert_eq!(
            h.users
                .request_registration(SignUp::new(format!("u{i}@example.com")), IP)
                .await
                .expect("ok"),
            RequestOutcome::Accepted
        );
    }
    assert!(matches!(
        h.users
            .request_registration(SignUp::new("u9@example.com"), IP)
            .await
            .expect("ok"),
        RequestOutcome::Throttled { .. }
    ));
    assert!(
        h.users
            .find_by_email("u9@example.com")
            .await
            .expect("ok")
            .is_none()
    );
    assert_eq!(
        h.users
            .request_password_reset("bob2@example.com", IP)
            .await
            .expect("ok"),
        RequestOutcome::Accepted
    );
    // The window slides.
    h.age_attempts(601).await;
    assert_eq!(
        h.users
            .request_password_reset("bob@example.com", other_ip)
            .await
            .expect("ok"),
        RequestOutcome::Accepted
    );
}

#[corlith_db::test]
async fn flows_need_a_notifier_and_survive_delivery_failures(db: Db) {
    let h = Harness::with_self_service(db.clone(), generous()).await;
    let bare = UserService::new(db.clone(), config(ThrottleConfig::default()));
    assert!(matches!(
        bare.request_password_reset("bob@example.com", IP).await,
        Err(Error::Config(_))
    ));
    assert!(matches!(
        bare.request_registration(SignUp::new("bob@example.com"), IP)
            .await,
        Err(Error::Config(_))
    ));
    assert_eq!(bare.self_service_config().max_requests_per_email, 3);

    // A failing notifier is logged, not reported: the answer stays uniform.
    let notifier = RecordingNotifier::new();
    notifier.set_failing(true);
    let failing = UserService::new(db, config(ThrottleConfig::default()))
        .with_self_service(generous(), Arc::new(notifier.clone()));
    h.user("bob").await;
    assert_eq!(
        failing
            .request_password_reset("bob@example.com", IP)
            .await
            .expect("ok"),
        RequestOutcome::Accepted
    );
    assert_eq!(notifier.notices().len(), 1);
    assert!(
        notifier
            .token_for("bob@example.com", TokenPurpose::VerifyEmail)
            .is_none()
    );
    notifier.set_failing(false);
}

/// Second review N6: an account change ends what the old credentials stood for, in the
/// same transaction: blocking then unblocking never revives a session, a new address
/// voids the links sent to the old one and needs confirming again, and new roles end the
/// sessions issued under the old ones.
#[corlith_db::test]
async fn n6_account_changes_end_sessions_and_links(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let bob = h.user("bob").await;
    let resolves = |epoch: i64| {
        let access = h.access.clone();
        async move {
            access
                .principal_for_session(Some(bob.id), epoch)
                .await
                .expect("resolves")
                .is_authenticated()
        }
    };
    let set_status = |status: UserStatus| UserUpdate {
        status: Some(status),
        ..UserUpdate::default()
    };
    assert!(resolves(0).await);
    h.users
        .update(
            &corlith_auth::testing::authorized(),
            bob.id,
            set_status(UserStatus::Blocked),
        )
        .await
        .expect("blocks");
    h.users
        .update(
            &corlith_auth::testing::authorized(),
            bob.id,
            set_status(UserStatus::Active),
        )
        .await
        .expect("unblocks");
    assert!(
        !resolves(0).await,
        "a session from before the block is over"
    );
    let epoch = h.users.credential_epoch(bob.id).await.expect("epoch");
    assert!(resolves(epoch).await);

    // A reset link sent to the old address dies with the address change.
    h.users
        .request_password_reset("bob@example.com", IP)
        .await
        .expect("ok");
    let link = h
        .notifier
        .token_for("bob@example.com", TokenPurpose::PasswordReset)
        .expect("sent");
    h.users
        .update(
            &corlith_auth::testing::authorized(),
            bob.id,
            UserUpdate {
                email: Some("robert@example.com".into()),
                ..UserUpdate::default()
            },
        )
        .await
        .expect("changes the address");
    assert_eq!(token_rows(&h).await, 0);
    assert!(
        h.users
            .reset_password(
                &corlith_auth::testing::authorized(),
                link.expose(),
                NEW_PASSWORD
            )
            .await
            .is_err()
    );
    assert!(
        !resolves(epoch).await,
        "the address change ended the session"
    );
    assert_eq!(
        h.users.email_verified_at(bob.id).await.expect("ok"),
        None,
        "the new address is not confirmed"
    );
    // ...so no reset link is sent to it, while the account can still sign in.
    h.notifier.take();
    h.users
        .request_password_reset("robert@example.com", IP)
        .await
        .expect("ok");
    assert_eq!(h.notifier.take(), []);
    h.users
        .authenticate("robert@example.com", PASSWORD, IP)
        .await
        .expect("still signs in");

    // Role changes end sessions too; an unchanged assignment does not.
    let epoch = h.users.credential_epoch(bob.id).await.expect("epoch");
    h.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            bob.id,
            ["administrator"],
        )
        .await
        .expect("assigns");
    assert!(!resolves(epoch).await);
    let epoch = h.users.credential_epoch(bob.id).await.expect("epoch");
    h.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            bob.id,
            ["administrator"],
        )
        .await
        .expect("same roles");
    assert!(resolves(epoch).await);
}

#[corlith_db::test]
async fn sessions_can_be_ended_explicitly(db: Db) {
    let h = Harness::new(db).await;
    let bob = h.user("bob").await;
    assert_eq!(h.users.credential_epoch(bob.id).await.expect("epoch"), 0);
    assert!(
        h.access
            .principal_for_session(Some(bob.id), 0)
            .await
            .expect("ok")
            .is_authenticated()
    );
    assert_eq!(
        h.users
            .end_sessions(&corlith_auth::testing::authorized(), bob.id)
            .await
            .expect("ends"),
        1
    );
    assert!(
        !h.access
            .principal_for_session(Some(bob.id), 0)
            .await
            .expect("ok")
            .is_authenticated()
    );
    assert!(
        h.access
            .principal_for_session(Some(bob.id), 1)
            .await
            .expect("ok")
            .is_authenticated()
    );
    assert!(
        !h.access
            .principal_for_session(None, 1)
            .await
            .expect("ok")
            .is_authenticated()
    );

    let ghost = uuid::Uuid::now_v7();
    assert!(matches!(
        h.users
            .end_sessions(&corlith_auth::testing::authorized(), ghost)
            .await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        h.users.credential_epoch(ghost).await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        h.users.email_verified_at(ghost).await,
        Err(Error::NotFound(_))
    ));
}

#[corlith_db::test]
async fn request_limits_bucket_ipv6_clients_by_their_64(db: Db) {
    let limits = SelfServiceConfig {
        max_requests_per_email: 100,
        max_requests_per_ip: 2,
        ..SelfServiceConfig::default()
    };
    let h = Harness::with_self_service(db, limits).await;
    let in_64 = |host: u16| {
        Some(IpAddr::V6(Ipv6Addr::new(
            0x2001, 0xdb8, 7, 7, host, 1, 2, 3,
        )))
    };
    for host in 1..=2 {
        assert_eq!(
            h.users
                .request_password_reset(&format!("a{host}@example.com"), in_64(host))
                .await
                .expect("ok"),
            RequestOutcome::Accepted
        );
    }
    assert!(matches!(
        h.users
            .request_password_reset("a3@example.com", in_64(3))
            .await
            .expect("ok"),
        RequestOutcome::Throttled { .. }
    ));
    for host in 1..=2 {
        h.users
            .request_registration(SignUp::new(format!("six{host}@example.com")), in_64(host))
            .await
            .expect("ok");
    }
    assert!(matches!(
        h.users
            .request_registration(SignUp::new("six3@example.com"), in_64(40))
            .await
            .expect("ok"),
        RequestOutcome::Throttled { .. }
    ));
}
