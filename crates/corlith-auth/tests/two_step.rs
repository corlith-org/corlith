//! Two-step sign-in in the auth crate: setting up, codes, replay, recovery codes, throttling
//! per account, address and network, the role requirement and the credential epoch. Runs on
//! every backend (`cargo xtask test-db`).

mod common;

use std::net::IpAddr;

use common::{Harness, ago};
use corlith_auth::testing::authorized;
use corlith_auth::{
    AUTHENTICATED_ROLE, NewRole, RecoveryCodes, SecondStep, SecondStepProof, Secret,
    TWO_STEP_INVALID_CODE, TWO_STEP_NO_SETUP, ThrottleConfig, TwoStepKey, User, time_step,
};
use corlith_core::Error;
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use uuid::Uuid;

fn code(secret: &Secret, offset: i64) -> String {
    format!(
        "{:06}",
        secret.code_at(time_step(chrono::Utc::now()) + offset)
    )
}

fn ip(text: &str) -> Option<IpAddr> {
    Some(text.parse().expect("an address"))
}

/// Enrol `user` (confirmed with the previous step's code).
async fn enrol(h: &Harness, key: &TwoStepKey, user: &User) -> (Secret, RecoveryCodes) {
    for _ in 0..3 {
        let setup = h
            .users
            .start_two_step(&authorized(), user.id, key)
            .await
            .expect("started");
        if let Ok(codes) = h
            .users
            .confirm_two_step(
                &authorized(),
                user.id,
                &setup.binding,
                &code(&setup.secret, -1),
                key,
            )
            .await
        {
            return (setup.secret, codes);
        }
    }
    panic!("could not enrol");
}

#[corlith_db::test]
async fn setting_up_needs_a_current_code_and_moves_the_epoch(db: Db) {
    let h = Harness::new(db).await;
    let key = TwoStepKey::generate();
    let ada = h.user("ada").await;
    let epoch = h.users.credential_epoch(ada.id).await.expect("epoch");
    let status = h.users.two_step_status(ada.id).await.expect("status");
    assert!(!status.enrolled());

    let setup = h
        .users
        .start_two_step(&authorized(), ada.id, &key)
        .await
        .expect("started");
    // The secret is stored sealed, never in the clear.
    let (stored,): (Option<String>,) =
        h.db.fetch_one(
            &Query::select()
                .column("pending_secret")
                .from("two_step_methods")
                .and_where(Expr::col("user_id").eq(ada.id))
                .to_owned(),
        )
        .await
        .expect("row");
    let stored = stored.expect("pending");
    assert!(!stored.contains(&setup.secret.base32()));
    assert_eq!(key.open(ada.id, &stored).expect("opens"), setup.secret);

    // Nothing in force yet; a wrong code or another binding confirms nothing.
    assert!(
        !h.users
            .two_step_status(ada.id)
            .await
            .expect("status")
            .enrolled()
    );
    let wrong = h
        .users
        .confirm_two_step(&authorized(), ada.id, &setup.binding, "000000x", &key)
        .await;
    assert!(matches!(wrong, Err(Error::Validation(e)) if e.get("otp") == [TWO_STEP_INVALID_CODE]));
    let other = h
        .users
        .confirm_two_step(
            &authorized(),
            ada.id,
            "elsewhere",
            &code(&setup.secret, 0),
            &key,
        )
        .await;
    assert!(matches!(other, Err(Error::Validation(e)) if e.get("otp") == [TWO_STEP_NO_SETUP]));
    assert_eq!(
        h.users.credential_epoch(ada.id).await.expect("epoch"),
        epoch
    );

    let codes = h
        .users
        .confirm_two_step(
            &authorized(),
            ada.id,
            &setup.binding,
            &code(&setup.secret, 0),
            &key,
        )
        .await
        .expect("confirmed");
    assert_eq!(codes.shown().len(), 10);
    let status = h.users.two_step_status(ada.id).await.expect("status");
    assert!(status.enrolled());
    assert_eq!(status.recovery_codes_left, 10);
    assert!(h.users.credential_epoch(ada.id).await.expect("epoch") > epoch);
    // The setup is over: confirming again is refused.
    let again = h
        .users
        .confirm_two_step(
            &authorized(),
            ada.id,
            &setup.binding,
            &code(&setup.secret, 1),
            &key,
        )
        .await;
    assert!(again.is_err());
}

#[corlith_db::test]
async fn an_old_setup_cannot_be_confirmed(db: Db) {
    let h = Harness::new(db).await;
    let key = TwoStepKey::generate();
    let ada = h.user("ada").await;
    let setup = h
        .users
        .start_two_step(&authorized(), ada.id, &key)
        .await
        .expect("started");
    h.set_all("two_step_methods", "pending_at", ago(11 * 60))
        .await;
    assert!(
        h.users
            .two_step_setup(ada.id, &setup.binding, &key)
            .await
            .expect("read")
            .is_none()
    );
    let late = h
        .users
        .confirm_two_step(
            &authorized(),
            ada.id,
            &setup.binding,
            &code(&setup.secret, 0),
            &key,
        )
        .await;
    assert!(matches!(late, Err(Error::Validation(e)) if e.get("otp") == [TWO_STEP_NO_SETUP]));
}

#[corlith_db::test]
async fn a_replacement_keeps_the_old_authenticator_until_confirmed(db: Db) {
    let h = Harness::new(db).await;
    let key = TwoStepKey::generate();
    let ada = h.user("ada").await;
    let (old, _) = enrol(&h, &key, &ada).await;
    let new = h
        .users
        .start_two_step(&authorized(), ada.id, &key)
        .await
        .expect("started");
    // Meanwhile the old one still signs in.
    assert_eq!(
        h.users
            .check_second_step(ada.id, &code(&old, 0), &key, None)
            .await
            .expect("checked"),
        SecondStep::Verified(SecondStepProof::Authenticator)
    );
    h.users
        .cancel_two_step_setup(&authorized(), ada.id)
        .await
        .expect("cancelled");
    assert!(
        h.users
            .two_step_status(ada.id)
            .await
            .expect("status")
            .enrolled()
    );
    assert!(
        h.users
            .two_step_setup(ada.id, &new.binding, &key)
            .await
            .expect("read")
            .is_none()
    );
    // Cancelling a setup without an authenticator in force leaves no row behind.
    let bob = h.user("bob").await;
    h.users
        .start_two_step(&authorized(), bob.id, &key)
        .await
        .expect("started");
    h.users
        .cancel_two_step_setup(&authorized(), bob.id)
        .await
        .expect("cancelled");
    let rows: Vec<(Uuid,)> =
        h.db.fetch_all(
            &Query::select()
                .column("user_id")
                .from("two_step_methods")
                .and_where(Expr::col("user_id").eq(bob.id))
                .to_owned(),
        )
        .await
        .expect("rows");
    assert!(rows.is_empty());
}

#[corlith_db::test]
async fn codes_are_used_once_even_concurrently(db: Db) {
    // Budgets wide enough for the concurrent attempts: concurrent attempts are counted
    // together and over-refuse by design (the throttle's rule), which is not what this tests.
    let h = Harness::with_throttle(
        db,
        ThrottleConfig {
            max_failures_per_identifier: 100,
            max_failures_per_ip: 100,
            max_failures_per_network: 100,
            ..ThrottleConfig::default()
        },
    )
    .await;
    let key = TwoStepKey::generate();
    let ada = h.user("ada").await;
    let (secret, codes) = enrol(&h, &key, &ada).await;

    // Ten concurrent uses of one authenticator code: exactly one succeeds.
    let current = code(&secret, 0);
    let attempts = (0..10).map(|_| h.users.check_second_step(ada.id, &current, &key, None));
    let results = join_all(attempts.collect()).await;
    let verified = results
        .iter()
        .filter(|result| matches!(result, Ok(SecondStep::Verified(_))))
        .count();
    assert_eq!(verified, 1, "{results:?}");

    // The same for one recovery code.
    let recovery = codes.shown()[3].clone();
    let attempts = (0..10).map(|_| h.users.check_second_step(ada.id, &recovery, &key, None));
    let results = join_all(attempts.collect()).await;
    let verified: Vec<_> = results
        .iter()
        .filter_map(|result| match result {
            Ok(SecondStep::Verified(proof)) => Some(*proof),
            _ => None,
        })
        .collect();
    assert_eq!(verified, [SecondStepProof::RecoveryCode { left: 9 }]);
}

/// `futures` polled together on one task: interleaved at every database await.
async fn join_all<F: std::future::Future>(futures: Vec<F>) -> Vec<F::Output> {
    let mut pinned: Vec<_> = futures.into_iter().map(Box::pin).collect();
    let mut results: Vec<Option<F::Output>> = (0..pinned.len()).map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (index, future) in pinned.iter_mut().enumerate() {
            if results[index].is_none() {
                match future.as_mut().poll(cx) {
                    std::task::Poll::Ready(value) => results[index] = Some(value),
                    std::task::Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
    results.into_iter().flatten().collect()
}

#[corlith_db::test]
async fn second_steps_are_throttled_per_account_address_and_network(db: Db) {
    let throttle = ThrottleConfig {
        max_failures_per_identifier: 3,
        max_failures_per_ip: 4,
        max_failures_per_network: 6,
        ..ThrottleConfig::default()
    };
    let h = Harness::with_throttle(db, throttle).await;
    let key = TwoStepKey::generate();
    let mut accounts = Vec::new();
    for name in ["ada", "bob", "cyd", "dee"] {
        let user = h.user(name).await;
        let (secret, _) = enrol(&h, &key, &user).await;
        accounts.push((user, secret));
    }
    let wrong = |secret: &Secret| {
        if code(secret, 0) == "000000" {
            "111111"
        } else {
            "000000"
        }
        .to_owned()
    };
    let (ada, ada_secret) = &accounts[0];
    for _ in 0..3 {
        assert_eq!(
            h.users
                .check_second_step(ada.id, &wrong(ada_secret), &key, ip("192.0.2.1"))
                .await
                .expect("checked"),
            SecondStep::Failed
        );
    }
    // The account's budget is spent, from any address: the right code is not checked.
    let throttled = h
        .users
        .check_second_step(ada.id, &code(ada_secret, 0), &key, ip("198.51.100.7"))
        .await
        .expect("checked");
    assert!(
        matches!(throttled, SecondStep::Throttled { .. }),
        "{throttled:?}"
    );
    // A password success (or reset) does not clear it: logins and second steps have
    // separate budgets.
    h.users
        .authenticate("ada", common::PASSWORD, None)
        .await
        .expect("password ok");
    assert!(matches!(
        h.users
            .check_second_step(ada.id, &code(ada_secret, 0), &key, None)
            .await
            .expect("checked"),
        SecondStep::Throttled { .. }
    ));

    // One address: its fourth failure is its last, whichever account.
    let (bob, bob_secret) = &accounts[1];
    let (cyd, cyd_secret) = &accounts[2];
    h.users
        .check_second_step(bob.id, &wrong(bob_secret), &key, ip("192.0.2.1"))
        .await
        .expect("checked");
    assert!(matches!(
        h.users
            .check_second_step(cyd.id, &code(cyd_secret, 0), &key, ip("192.0.2.1"))
            .await
            .expect("checked"),
        SecondStep::Throttled { .. }
    ));
    // Its neighbours in the /24 share the network budget (6): two more failures there.
    let (dee, dee_secret) = &accounts[3];
    for neighbour in ["192.0.2.2", "192.0.2.3"] {
        assert_eq!(
            h.users
                .check_second_step(dee.id, &wrong(dee_secret), &key, ip(neighbour))
                .await
                .expect("checked"),
            SecondStep::Failed
        );
    }
    assert!(matches!(
        h.users
            .check_second_step(cyd.id, &code(cyd_secret, 0), &key, ip("192.0.2.9"))
            .await
            .expect("checked"),
        SecondStep::Throttled { .. }
    ));
    // Another network is unaffected.
    assert_eq!(
        h.users
            .check_second_step(cyd.id, &code(cyd_secret, 0), &key, ip("203.0.113.5"))
            .await
            .expect("checked"),
        SecondStep::Verified(SecondStepProof::Authenticator)
    );
    // Old failures stop counting after the window.
    h.age_attempts(16 * 60).await;
    assert_eq!(
        h.users
            .check_second_step(ada.id, &code(ada_secret, 1), &key, None)
            .await
            .expect("checked"),
        SecondStep::Verified(SecondStepProof::Authenticator)
    );
}

#[corlith_db::test]
async fn accounts_without_an_authenticator_never_pass_a_second_step(db: Db) {
    let h = Harness::new(db).await;
    let key = TwoStepKey::generate();
    let ada = h.user("ada").await;
    for input in ["123456", "ABCD-EFGH-JKLM-NPQR", "", "nonsense"] {
        assert_eq!(
            h.users
                .check_second_step(ada.id, input, &key, None)
                .await
                .expect("checked"),
            SecondStep::Failed,
            "{input}"
        );
    }
    // A sealed secret moved to another account's row does not open.
    let (secret, _) = enrol(&h, &key, &ada).await;
    let bob = h.user("bob").await;
    enrol(&h, &key, &bob).await;
    let (sealed,): (String,) =
        h.db.fetch_one(
            &Query::select()
                .column("secret")
                .from("two_step_methods")
                .and_where(Expr::col("user_id").eq(ada.id))
                .to_owned(),
        )
        .await
        .expect("sealed");
    h.db.execute(
        &Query::update()
            .table("two_step_methods")
            .value("secret", sealed)
            .and_where(Expr::col("user_id").eq(bob.id))
            .to_owned(),
    )
    .await
    .expect("moved");
    assert!(
        h.users
            .check_second_step(bob.id, &code(&secret, 0), &key, None)
            .await
            .is_err()
    );
}

#[corlith_db::test]
async fn removal_and_new_codes_end_sessions_and_old_codes(db: Db) {
    let h = Harness::new(db).await;
    let key = TwoStepKey::generate();
    let ada = h.user("ada").await;
    let (_, old) = enrol(&h, &key, &ada).await;
    let epoch = h.users.credential_epoch(ada.id).await.expect("epoch");
    let new = h
        .users
        .replace_recovery_codes(&authorized(), ada.id, &key)
        .await
        .expect("replaced");
    assert!(h.users.credential_epoch(ada.id).await.expect("epoch") > epoch);
    assert_eq!(
        h.users
            .check_second_step(ada.id, &old.shown()[0], &key, None)
            .await
            .expect("checked"),
        SecondStep::Failed,
        "the old codes are void"
    );
    assert!(matches!(
        h.users
            .check_second_step(ada.id, &new.shown()[0], &key, None)
            .await
            .expect("checked"),
        SecondStep::Verified(SecondStepProof::RecoveryCode { left: 9 })
    ));

    let epoch = h.users.credential_epoch(ada.id).await.expect("epoch");
    assert!(
        h.users
            .remove_two_step(&authorized(), ada.id)
            .await
            .expect("removed")
    );
    assert!(h.users.credential_epoch(ada.id).await.expect("epoch") > epoch);
    assert_eq!(h.count("two_step_recovery_codes", None).await, 0);
    assert!(
        !h.users
            .two_step_status(ada.id)
            .await
            .expect("status")
            .enrolled()
    );
    assert!(
        !h.users
            .remove_two_step(&authorized(), ada.id)
            .await
            .expect("removed")
    );
    // Codes are made only for an account with an authenticator.
    assert!(matches!(
        h.users
            .replace_recovery_codes(&authorized(), ada.id, &key)
            .await,
        Err(Error::Conflict(_))
    ));
}

async fn epochs(h: &Harness, users: [Uuid; 3]) -> Vec<i64> {
    let mut out = Vec::new();
    for id in users {
        out.push(h.users.credential_epoch(id).await.expect("epoch"));
    }
    out
}

#[corlith_db::test]
async fn roles_require_two_step_sign_in_of_their_members(db: Db) {
    let h = Harness::new(db).await;
    let key = TwoStepKey::generate();
    h.roles
        .create(
            &authorized(),
            NewRole {
                name: "editor".into(),
                label: "Editor".into(),
                ..NewRole::default()
            },
        )
        .await
        .expect("role");
    let ed = h.user("edna").await;
    let bob = h.user("bob").await;
    let cy = h.user("cyd").await;
    h.users
        .assign_roles(&authorized(), ed.id, ["editor"])
        .await
        .expect("assigned");
    h.users
        .assign_roles(&authorized(), cy.id, ["editor"])
        .await
        .expect("assigned");
    enrol(&h, &key, &cy).await;
    assert!(!h.users.two_step_required(ed.id).await.expect("required"));

    h.roles
        .set_two_step_required(&authorized(), "editor", true)
        .await
        .expect("marked");
    assert!(h.users.two_step_required(ed.id).await.expect("required"));
    assert!(!h.users.two_step_required(bob.id).await.expect("required"));
    assert_eq!(
        h.roles.two_step_roles().await.expect("roles"),
        ["editor".to_owned()].into_iter().collect()
    );
    // Marking ends the sessions of members without an authenticator only.
    let before = epochs(&h, [ed.id, bob.id, cy.id]).await;
    assert_eq!(
        h.users
            .end_sessions_without_two_step(&authorized(), "editor")
            .await
            .expect("ended"),
        1
    );
    let after = epochs(&h, [ed.id, bob.id, cy.id]).await;
    assert_eq!(after[0], before[0] + 1);
    assert_eq!(after[1..], before[1..]);

    // `authenticated`: everyone.
    h.roles
        .set_two_step_required(&authorized(), AUTHENTICATED_ROLE, true)
        .await
        .expect("marked");
    assert!(h.users.two_step_required(bob.id).await.expect("required"));
    h.roles
        .set_two_step_required(&authorized(), AUTHENTICATED_ROLE, false)
        .await
        .expect("unmarked");
    assert!(!h.users.two_step_required(bob.id).await.expect("required"));
    // Not `anonymous`, nor an unknown role.
    assert!(matches!(
        h.roles.set_two_step_required(&authorized(), "anonymous", true).await,
        Err(Error::Validation(e)) if !e.get("two_step_required").is_empty()
    ));
    assert!(matches!(
        h.roles
            .set_two_step_required(&authorized(), "ghost", true)
            .await,
        Err(Error::NotFound(_))
    ));
    // A deleted role takes its mark with it.
    h.roles
        .delete(&authorized(), "editor")
        .await
        .expect("deleted");
    assert!(h.roles.two_step_roles().await.expect("roles").is_empty());
}

#[corlith_db::test]
async fn blocked_accounts_set_nothing_up(db: Db) {
    let h = Harness::new(db).await;
    let key = TwoStepKey::generate();
    let ada = h.user("ada").await;
    h.users
        .update(
            &authorized(),
            ada.id,
            corlith_auth::UserUpdate {
                status: Some(corlith_auth::UserStatus::Blocked),
                ..corlith_auth::UserUpdate::default()
            },
        )
        .await
        .expect("blocked");
    assert!(matches!(
        h.users.start_two_step(&authorized(), ada.id, &key).await,
        Err(Error::Conflict(_))
    ));
}
