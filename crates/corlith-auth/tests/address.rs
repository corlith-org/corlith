//! Confirming the address of an account that is there: what the link is bound to, who comes
//! first, and that nothing tells whether an address has an account.

mod common;

use std::net::{IpAddr, Ipv4Addr};

use common::{Harness, PASSWORD, SelfService, ago};
use corlith_auth::testing::authorized;
use corlith_auth::{
    AccountNotice, AddressAsk, AddressConfirmed, RequestEffect, RequestOutcome, SecretToken,
    SelfServiceConfig, SignUp, TokenPurpose, User, UserStatus, UserUpdate,
};
use corlith_core::{Error, Result};
use corlith_db::Db;

const IP: Option<IpAddr> = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 9)));
const NEW: &str = "new@example.com";

fn generous() -> SelfServiceConfig {
    SelfServiceConfig {
        max_requests_per_email: 100,
        max_requests_per_ip: 100,
        max_address_requests_per_account: 100,
        max_requests_for_address: 100,
        ..SelfServiceConfig::default()
    }
}

async fn asked(h: &Harness, user: &User, address: &str) -> AddressAsk {
    AddressAsk {
        account: user.id,
        credential_epoch: h.users.credential_epoch(user.id).await.expect("epoch"),
        address: address.to_owned(),
    }
}

/// Ask for `address`: the link, if one was sent there.
async fn link(h: &Harness, user: &User, address: &str) -> Option<SecretToken> {
    let ask = asked(h, user, address).await;
    h.notifier.take();
    let requested = h
        .users
        .start_address_confirmation(&authorized(), ask, None)
        .await
        .expect("asks");
    assert_eq!(requested.outcome, RequestOutcome::Accepted);
    h.notifier.notices().iter().find_map(|notice| match notice {
        AccountNotice::ConfirmAddress { email, token, .. } if email == address => {
            Some(token.clone())
        }
        _ => None,
    })
}

async fn use_link(h: &Harness, user: &User, token: &SecretToken) -> Result<AddressConfirmed> {
    h.users
        .confirm_address(&authorized(), user.id, token.expose())
        .await
}

fn unusable<T: std::fmt::Debug>(result: Result<T>) {
    match result {
        Err(Error::Validation(errors)) => {
            assert_eq!(errors.get("token"), ["is invalid or has expired"]);
        }
        other => panic!("expected an unusable link, got {other:?}"),
    }
}

#[corlith_db::test]
async fn a_new_address_takes_the_old_ones_place_only_when_its_link_is_used(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let ann = h.user("ann").await;
    let old = link(&h, &ann, "typo@example.com").await.expect("a link");
    let token = link(&h, &ann, NEW).await.expect("a link");
    // Nothing changed but what waits, and the earlier link is replaced.
    assert_eq!(h.users.get(ann.id).await.expect("ann").email, ann.email);
    let waiting = h.users.awaited_address(ann.id).await.expect("reads");
    assert_eq!(waiting.expect("waits").address, NEW);
    unusable(use_link(&h, &ann, &old).await);
    // Looking at it uses nothing up.
    h.users
        .admit_address_confirmation(ann.id, token.expose())
        .await
        .expect("can be used");

    let epoch = h.users.credential_epoch(ann.id).await.expect("epoch");
    let done = use_link(&h, &ann, &token).await.expect("confirms");
    assert!(done.changed);
    assert_eq!(
        (done.before.email.as_str(), done.user.email.as_str()),
        ("ann@example.com", NEW)
    );
    let confirmed = h.users.email_verified_at(ann.id).await.expect("reads");
    assert!(confirmed.is_some());
    assert!(h.users.credential_epoch(ann.id).await.expect("epoch") > epoch);
    assert!(h.users.authenticate(NEW, PASSWORD, IP).await.is_ok());
    assert!(
        h.users
            .authenticate("ann@example.com", PASSWORD, IP)
            .await
            .is_err()
    );
    assert_eq!(h.users.awaited_address(ann.id).await.expect("reads"), None);
    unusable(use_link(&h, &ann, &token).await);
}

#[corlith_db::test]
async fn confirming_the_address_one_has_ends_nothing(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let ann = h.user("ann").await;
    h.set_all(
        "users",
        "email_verified_at",
        Option::<corlith_db::Timestamp>::None,
    )
    .await;
    let epoch = h.users.credential_epoch(ann.id).await.expect("epoch");
    let token = link(&h, &ann, "ann@example.com").await.expect("a link");
    let done = use_link(&h, &ann, &token).await.expect("confirms");
    assert!(!done.changed && !done.was_confirmed);
    // Nothing ended with it, and still it works once.
    unusable(use_link(&h, &ann, &token).await);
    assert_eq!(
        h.users.credential_epoch(ann.id).await.expect("epoch"),
        epoch
    );
    let confirmed = h.users.email_verified_at(ann.id).await.expect("reads");
    assert!(confirmed.is_some());
}

#[corlith_db::test]
async fn a_link_ends_with_what_it_is_bound_to(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let ann = h.user("ann").await;
    let bob = h.user("bob").await;
    let gate = authorized();

    // Another account cannot use it, and that does not use it up.
    let token = link(&h, &ann, NEW).await.expect("a link");
    unusable(use_link(&h, &bob, &token).await);
    unusable(
        h.users
            .admit_address_confirmation(bob.id, token.expose())
            .await,
    );
    // Nor is it a link of another kind, nor another kind this one.
    unusable(
        h.users
            .verify_email(&gate, token.expose(), "eve", PASSWORD)
            .await,
    );
    h.users
        .set_password(&gate, ann.id, "another long passphrase")
        .await
        .expect("a new password");
    unusable(use_link(&h, &ann, &token).await);

    // Its address was changed by an administrator.
    let token = link(&h, &ann, NEW).await.expect("a link");
    let other = UserUpdate {
        email: Some("other@example.com".into()),
        ..UserUpdate::default()
    };
    h.users.update(&gate, ann.id, other).await.expect("updates");
    unusable(use_link(&h, &ann, &token).await);

    // Its sessions were ended.
    let token = link(&h, &ann, NEW).await.expect("a link");
    h.users.end_sessions(&gate, ann.id).await.expect("ends");
    // The address that waited goes with it, not only the link's use.
    assert_eq!(h.count("user_tokens", None).await, 0);
    unusable(use_link(&h, &ann, &token).await);

    // The epoch moved by a way that leaves the row: the binding holds by itself.
    let token = link(&h, &ann, NEW).await.expect("a link");
    let moved = h.users.credential_epoch(ann.id).await.expect("epoch") + 1;
    h.set_all("users", "credential_epoch", moved).await;
    assert_eq!(h.count("user_tokens", None).await, 1);
    assert_eq!(h.users.awaited_address(ann.id).await.expect("reads"), None);
    unusable(use_link(&h, &ann, &token).await);

    // The account is blocked by a way that leaves the row.
    let token = link(&h, &ann, NEW).await.expect("a link");
    h.set_all("users", "status", "blocked").await;
    unusable(use_link(&h, &ann, &token).await);
    h.set_all("users", "status", "active").await;

    // Its time is over, also for the row.
    let token = link(&h, &ann, NEW).await.expect("a link");
    h.set_all("user_tokens", "expires_at", ago(1)).await;
    assert_eq!(h.users.awaited_address(ann.id).await.expect("reads"), None);
    unusable(use_link(&h, &ann, &token).await);
    assert_eq!(h.users.prune_links(&gate).await.expect("prunes"), 1);
    assert_eq!(h.count("user_tokens", None).await, 0);

    // The account is blocked: neither an old link nor a new one, and unblocking revives nothing.
    let token = link(&h, &ann, NEW).await.expect("a link");
    let status = |status| UserUpdate {
        status: Some(status),
        ..UserUpdate::default()
    };
    h.users
        .update(&gate, ann.id, status(UserStatus::Blocked))
        .await
        .expect("blocks");
    unusable(use_link(&h, &ann, &token).await);
    assert!(link(&h, &ann, NEW).await.is_none());
    assert_eq!(h.count("user_tokens", None).await, 0);
    h.users
        .update(&gate, ann.id, status(UserStatus::Active))
        .await
        .expect("unblocks");
    unusable(use_link(&h, &ann, &token).await);

    // Deleted.
    let token = link(&h, &ann, NEW).await.expect("a link");
    let ask = asked(&h, &ann, NEW).await;
    h.users.delete(&gate, ann.id).await.expect("deletes");
    assert_eq!(h.count("user_tokens", None).await, 0);
    unusable(use_link(&h, &ann, &token).await);
    let requested = h
        .users
        .start_address_confirmation(&gate, ask, None)
        .await
        .expect("nothing to do");
    assert_eq!(requested.effect, RequestEffect::Nothing);
}

/// A request that waited in the queue while the password changed sends nothing.
#[corlith_db::test]
async fn a_request_of_an_earlier_epoch_does_nothing(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let ann = h.user("ann").await;
    let ask = asked(&h, &ann, NEW).await;
    h.users
        .set_password(&authorized(), ann.id, "another long passphrase")
        .await
        .expect("a new password");
    h.notifier.take();
    let requested = h
        .users
        .start_address_confirmation(&authorized(), ask, None)
        .await
        .expect("asks");
    assert_eq!(requested.outcome, RequestOutcome::Accepted);
    assert_eq!(requested.effect, RequestEffect::Nothing);
    assert!(h.notifier.notices().is_empty());
    assert_eq!(h.count("user_tokens", None).await, 0);
}

#[corlith_db::test]
async fn a_taken_address_looks_the_same_and_its_owner_is_told(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let ann = h.user("ann").await;
    let bob = h.user("bob").await;
    let ask = asked(&h, &ann, "BOB@example.com").await;
    h.notifier.take();
    let requested = h
        .users
        .start_address_confirmation(&authorized(), ask, None)
        .await
        .expect("asks");
    let free = asked(&h, &ann, NEW).await;
    assert_eq!(
        h.notifier.take(),
        [AccountNotice::AddressInUse {
            user_id: bob.id,
            email: "bob@example.com".into()
        }]
    );
    // What the account's own page shows is what it shows for a free one.
    let waiting = h.users.awaited_address(ann.id).await.expect("reads");
    assert_eq!(waiting.expect("waits").address, "BOB@example.com");
    let other = h
        .users
        .start_address_confirmation(&authorized(), free, None)
        .await
        .expect("asks");
    assert_eq!(requested, other);
}

#[corlith_db::test]
async fn of_two_accounts_the_first_to_use_its_link_has_the_address(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let ann = h.user("ann").await;
    let bob = h.user("bob").await;
    let hers = link(&h, &ann, NEW).await.expect("a link");
    let his = link(&h, &bob, "New@Example.com").await.expect("a link");
    let (first, second) = tokio::join!(use_link(&h, &ann, &hers), use_link(&h, &bob, &his));
    let (won, lost) = match (first, second) {
        (Ok(won), lost @ Err(_)) | (lost @ Err(_), Ok(won)) => (won, lost),
        both => panic!("one has it, not both or none: {both:?}"),
    };
    unusable(lost);
    let holder = h.users.find_by_email(NEW).await.expect("reads");
    assert_eq!(holder.map(|user| user.id), Some(won.user.id));
    // The other account is as it was.
    let other = if won.user.id == ann.id { &bob } else { &ann };
    let left = h.users.get(other.id).await.expect("there");
    assert_eq!(left.email, other.email);
}

#[corlith_db::test]
async fn an_unconfirmed_sign_up_holds_no_address_against_who_proved_it(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let ann = h.user("ann").await;
    h.users
        .request_registration(SignUp::new(NEW), IP)
        .await
        .expect("signs up");
    let sign_up = h
        .notifier
        .token_for(NEW, TokenPurpose::VerifyEmail)
        .expect("a sign-up link");
    let pending = h
        .users
        .find_by_email(NEW)
        .await
        .expect("reads")
        .expect("pending");
    let token = link(&h, &ann, NEW).await.expect("a link all the same");
    let done = use_link(&h, &ann, &token).await.expect("confirms");
    assert_eq!(done.ended_sign_up, Some(pending.id));
    assert_eq!(done.user.email, NEW);
    unusable(
        h.users
            .verify_email(&authorized(), sign_up.expose(), "eve", PASSWORD)
            .await,
    );
}

/// The other account that has the address keeps it, and its account.
#[corlith_db::test]
async fn a_link_to_an_address_taken_since_takes_nothing_from_who_has_it(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let ann = h.user("ann").await;
    let token = link(&h, &ann, NEW).await.expect("a link");
    let holder = h.user("new").await;
    unusable(use_link(&h, &ann, &token).await);
    let found = h.users.find_by_email(NEW).await.expect("reads");
    assert_eq!(found.map(|user| user.id), Some(holder.id));
    assert_eq!(h.users.get(ann.id).await.expect("ann").email, ann.email);
}

/// Ask for `address`: whether the request was let through.
async fn admitted(h: &Harness, user: &User, address: &str) -> bool {
    let ask = asked(h, user, address).await;
    let requested = h
        .users
        .start_address_confirmation(&authorized(), ask, None)
        .await;
    requested.expect("asks").outcome == RequestOutcome::Accepted
}

/// Eighty-second review BW1: nobody but the account uses up what it needs to confirm the address
/// it has, however many ask and in whatever way.
#[corlith_db::test]
async fn attack_nobody_keeps_an_account_from_confirming_its_own_address(db: Db) {
    let h = Harness::with_self_service(db, SelfServiceConfig::default()).await;
    let ann = h.user("ann").await;
    h.set_all(
        "users",
        "email_verified_at",
        Option::<corlith_db::Timestamp>::None,
    )
    .await;
    for name in ["bob", "carol", "dave"] {
        let other = h.user(name).await;
        for _ in 0..4 {
            admitted(&h, &other, "Ann@example.com").await;
        }
    }
    for _ in 0..4 {
        let sign_up = SignUp::new("ann@example.com");
        h.users
            .request_registration(sign_up, IP)
            .await
            .expect("asks");
        h.users
            .request_password_reset("ann@example.com", IP)
            .await
            .expect("asks");
    }
    let told = h.notifier.take();
    let in_use = |notice: &&AccountNotice| matches!(notice, AccountNotice::AddressInUse { .. });
    assert_eq!(told.iter().filter(in_use).count(), 6, "and no more");

    let token = link(&h, &ann, "ann@example.com").await.expect("a link");
    // Nor by trying links from where she is.
    let bob = h.users.find_by_email("bob@example.com").await;
    let bob = bob.expect("reads").expect("bob");
    for _ in 0..40 {
        let guess = format!("{}.{}", uuid::Uuid::now_v7().simple(), "0".repeat(64));
        let _refused = h.users.admit_address_confirmation(bob.id, &guess).await;
        let _refused = h
            .users
            .prepare_reset(&guess, "another long passphrase", IP)
            .await;
    }
    h.users
        .admit_address_confirmation(ann.id, token.expose())
        .await
        .expect("can be used");
    use_link(&h, &ann, &token).await.expect("confirms");
}

/// What an account asks for itself is limited too, by itself.
#[corlith_db::test]
async fn requests_are_limited_by_account_and_by_address(db: Db) {
    let h = Harness::with_self_service(db, SelfServiceConfig::default()).await;
    let mut users = Vec::new();
    for name in ["ann", "bob", "carol", "dave"] {
        users.push(h.user(name).await);
    }
    let [ann, bob, carol, dave] = &users[..] else {
        panic!("four")
    };
    let times = async |user: &User, address: &str| {
        let mut let_through = 0;
        for _ in 0..8 {
            let_through += i32::from(admitted(&h, user, address).await);
        }
        let_through
    };
    assert_eq!(times(ann, "ann@example.com").await, 3, "her own");
    // One account does not use an address up; several do, for whoever comes after them.
    assert_eq!(times(ann, NEW).await, 3);
    assert_eq!(times(bob, "NEW@example.com").await, 3);
    assert_eq!(times(carol, NEW).await, 0);
    // What was refused there cost carol nothing: she has all of her requests for other addresses.
    let mut let_through = 0;
    for n in 0..8 {
        let address = format!("other{n}@example.com");
        let_through += i32::from(admitted(&h, carol, &address).await);
    }
    assert_eq!(let_through, 6);
    // And they come back with time.
    h.age_attempts(2 * 60 * 60).await;
    assert!(admitted(&h, carol, NEW).await);

    // Tags of one mailbox are no way round (eighty-second review BW9).
    h.age_attempts(2 * 60 * 60).await;
    let mut let_through = 0;
    for (at, user) in [ann, bob, carol].into_iter().enumerate() {
        for n in 0..3 {
            let address = format!("Victim+{at}{n}@example.com");
            let_through += i32::from(admitted(&h, user, &address).await);
        }
    }
    assert_eq!(let_through, 6);

    // An address somebody has is used up in the same steps as a free one.
    h.age_attempts(2 * 60 * 60).await;
    let mut steps = Vec::new();
    for address in ["dave@example.com", "nobody@example.com"] {
        h.notifier.take();
        let mut one = Vec::new();
        for user in [ann, ann, ann, ann, bob, bob, bob, bob, carol] {
            one.push(admitted(&h, user, address).await);
        }
        steps.push((one, h.notifier.take().len()));
        h.age_attempts(2 * 60 * 60).await;
    }
    assert_eq!(steps[0], steps[1]);
    assert_eq!(steps[0].1, 6);
    assert_eq!(
        h.users.awaited_address(dave.id).await.expect("reads"),
        None,
        "dave asked for nothing"
    );
}

/// Guessing at a link is stopped like at the others.
#[corlith_db::test]
async fn attempts_at_a_link_are_limited(db: Db) {
    let h = Harness::with_self_service(db, SelfServiceConfig::default()).await;
    let ann = h.user("ann").await;
    let mut refusals = Vec::new();
    for _ in 0..31 {
        let guess = format!("{}.{}", uuid::Uuid::now_v7().simple(), "0".repeat(64));
        match h.users.admit_address_confirmation(ann.id, &guess).await {
            Err(Error::Validation(errors)) => refusals.push(errors.get("token")[0].to_string()),
            other => panic!("a guess: {other:?}"),
        }
    }
    let last = refusals.pop();
    assert_eq!(
        last.as_deref(),
        Some("has been tried too many times; wait a while and try again")
    );
    assert!(
        refusals
            .iter()
            .all(|why| why == "is invalid or has expired")
    );
}

#[corlith_db::test]
async fn what_waits_is_found_and_forgotten_by_account_and_by_address(db: Db) {
    let h = Harness::with_self_service(db, generous()).await;
    let ann = h.user("ann").await;
    let bob = h.user("bob").await;
    link(&h, &ann, NEW).await.expect("a link");
    link(&h, &bob, "Third@Example.com").await.expect("a link");
    let about = async |accounts: &[uuid::Uuid], address: &str| {
        let found = h.users.awaited_addresses_about(accounts, address).await;
        let found = found.expect("reads").into_iter();
        found.map(|waiting| waiting.address).collect::<Vec<_>>()
    };
    assert_eq!(about(&[ann.id], "ann@example.com").await, [NEW]);
    assert_eq!(about(&[], "third@example.com").await, ["Third@Example.com"]);
    assert!(about(&[], "ann@example.com").await.is_empty());
    let gone = h
        .users
        .forget_awaited_addresses(&authorized(), &[ann.id], "ann@example.com")
        .await
        .expect("forgets");
    assert_eq!(gone, 1);
    assert!(about(&[ann.id], NEW).await.is_empty());
    assert_eq!(about(&[bob.id], "x@example.com").await.len(), 1);
}
