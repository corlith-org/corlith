//! Attacks of the eighty-third review on the auth flows: whose choice the one about update mail
//! is, and which spellings of an address count as one mailbox (eighty-second review BW9).

mod common;

use std::net::{IpAddr, Ipv4Addr};

use common::{Harness, PASSWORD, SelfService};
use corlith_auth::{
    RequestOutcome, SelfServiceConfig, SignUp, TokenPurpose, fold_identifier, validate_email,
};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};

const IP: Option<IpAddr> = Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)));

/// BX3: somebody signs an address up that is not theirs and ticks "email me updates". The
/// address's owner signs up later, leaves the box empty, and confirms. The choice that is stored
/// with the account is the owner's.
#[corlith_db::test]
async fn bx3_the_choice_about_update_mail_is_made_by_who_confirms_the_address(db: Db) {
    let h = Harness::with_self_service(db, SelfServiceConfig::default()).await;
    let stranger = SignUp::new("victim@example.com");
    let asked = h.users.request_registration(stranger, IP).await;
    assert_eq!(asked.expect("requests"), RequestOutcome::Accepted);
    // A sign-up has no such choice any more (this said `.updates_opt_in(true)`). What it left with
    // the version that had one:
    let ticked = Query::update()
        .table("users")
        .value("updates_opt_in", true)
        .and_where(Expr::col("email").eq("victim@example.com"))
        .to_owned();
    assert_eq!(h.db.execute(&ticked).await.expect("ticked"), 1);

    // Days or minutes later, from the owner's own browser: the box is not ticked.
    let owner = SignUp::new("Victim@example.com");
    let asked = h.users.request_registration(owner, None).await;
    assert_eq!(asked.expect("requests"), RequestOutcome::Accepted);
    let token = h
        .notifier
        .token_for("victim@example.com", TokenPurpose::VerifyEmail)
        .expect("a link");
    let witness = corlith_auth::testing::authorized();
    let account = h
        .users
        .verify_email(&witness, token.expose(), "victim", PASSWORD)
        .await
        .expect("confirms");
    let stored = h.users.updates_opt_in(account.id).await.expect("reads");
    assert!(
        !stored,
        "the account is recorded as having asked for update mail"
    );
}

/// BW9: spellings the site takes for an address, and one key for each mailbox. (Tags and letter
/// case are in `address.rs`; these are the others a mail server reads as the same mailbox.)
#[test]
fn spellings_of_one_mailbox_have_one_key() {
    let key = |address: &str| corlith_core::mailbox_key(&fold_identifier(address));
    let plain = key("victim@example.com");
    let mut apart = Vec::new();
    for spelling in [
        "Victim+a@Example.com",
        "victim+a+b@example.com",
        "victim@EXAMPLE.COM",
        "\u{ff56}ictim@example.com",
        "\"victim\"@example.com",
        "\"victim+a\"@example.com",
        "victim+a@example.com.",
        "victim@[192.0.2.1]",
    ] {
        if validate_email(spelling).is_empty() && key(spelling) != plain {
            apart.push(spelling);
        }
    }
    // An address literal is another mailbox as far as anybody can tell. The quoted spellings are
    // counted apart here, and the mailer sends to none of them
    // (`crates/corlith-mail/tests/review83.rs`): so they reach no inbox.
    assert_eq!(
        apart,
        [
            "\"victim\"@example.com",
            "\"victim+a\"@example.com",
            "victim@[192.0.2.1]"
        ]
    );
}
