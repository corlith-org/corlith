# Eighty-fourth review, part 1

Preview links, accounts and sessions, account mail, job keys, return pages. 2026-12-27, on `batch13` = `19083b74`.

**Summary.** No High finding. There is one Medium (BY3), five Low (BY1, BY2, BY4, BY5, BY6) and some Info.
- **BY3:** a preview link outlives the session or API token it was made with, so an intruder keeps reading drafts after the owner has set a new password.
- **BX1 to BX5** are closed. BX2 and BX3 each leave a remainder, described under BY4 and Info 1.
- **Changed test:** `attack_a_leaked_password_cannot_enrol_after_the_role_is_marked` was not weakened in what it protects.
- **Two account mails that take one key together:** one goes out, and neither waits for ever.

Nothing was fixed. The product code is as it was.

## Scope

1. Preview links: `crates/corlith-kernel/src/editorial/share.rs`, `crates/corlith-kernel/src/presented.rs`, `crates/corlith-admin/src/shared_preview.rs`, migration 0018, the tools.
2. `/account/security`, enrolment codes made by an administrator, own sessions.
3. The fixes of BX1 to BX5.
4. Commit 72099fbc: `take_unique_key`, `try_take`, `hand_over`.
5. The return page kept through sign-up and verification.

Listings, addresses/paths, renditions and display settings belong to part 2.

## How I ran things

Every suite ran by `cargo test -p <crate> --test <name>` on SQLite, PostgreSQL, MySQL and MariaDB. An earlier reviewer had begun this part. I used their tests after reading the code myself, and repeated every run; none of their results is counted here.

The batch's own suites, unmodified code, passed tests per database:

| Suite | Result on each of the four |
|---|---|
| corlith-jobs `left_behind` / `review83` | 4 / 4 |
| corlith-mail `review83` / `stopped` / `outages` | 15 / 13 / 18 |
| corlith-auth `review83` / `self_service` | 2 / 21 |
| corlith-http `sessions` | 20 |
| corlith-admin `share_links` | 11 |
| corlith-admin `own_security` | 6, but on PostgreSQL 5 passed and 1 failed (Info 7) |
| corlith-admin `fifteenth_review` / `review83` / `accounts` | 16 / 7 / 16 |
| corlith-admin `two_step` / `plugin_menu` / `address` | 17 / 2 / 13 |

The tests of this review, unmodified code:

| Suite | SQLite | PostgreSQL, MySQL, MariaDB |
|---|---|---|
| corlith-admin `review84a` (19 tests) | 7 passed, 12 failed | 6 passed, 13 failed |
| corlith-mail `review84a` (3) | 1 passed, 2 failed | 1 passed, 2 failed |
| corlith-http `review84a` (2) | 2 passed | 2 passed |
| corlith-jobs `review84a` (1) | 1 passed | 1 passed |

Each failure is a finding below. The difference on SQLite is BY5, whose test returns at once there.

## Findings

### BY3 — Medium — A link outlives the session or token it was made with

**Where:** `crates/corlith-kernel/src/editorial/share.rs:398-408` (`lapsed`).

**Cause:** `lapsed` asks only whether the account is there, whether it holds the permission, and whether the token has a `revoked_at`. It does not look at:
- the credential epoch, which a new password or "sign out everywhere" moves,
- the token's expiry,
- whether the agent is paused.

`token_caller` in `api/auth.rs` checks these on every API request.

**Exploit:** somebody gets into an account, makes a link in its session and another with an API token, and keeps both addresses. The owner sets a new password. The session and the token are over, but both links go on showing the item and every later save of it, up to the site's longest lifetime (90 days at most). The owner is not told, and sees links only on the page of each item.

**Ran, four databases, all fail:**
- After a new password: `(true, true)`, expected `(false, false)`.
- Token run out: the tool answers 401, the link still shows the item.
- Agent paused: its token is refused, its link still shows the item.

A revoked token and a deleted agent do end their links (held). "Sign out everywhere" was not run with a link; it moves the same epoch (reasoned).

**Fix:** store the maker's credential epoch with the link and compare it in `lapsed`. For `made_with`, use the rule of `token_caller`: a living token, the epoch, the agent not stopped. List a person's own links on `/account/security`, with a way to withdraw them all.

### BY1 — Low — A link comes back with its maker's permission

**Where:** `share.rs:398-408` and `551-555`; the hourly job at `725`.

**Cause:** a lapsed link is deleted only when somebody opens it or the hourly job comes by. `docs/ARCHITECTURE.md:2289` promises "for good, not until the permission returns".

**Exploit:** the permission or the role is taken away and given back within the hour, with nobody opening the link. The old link works again.

**Ran, four databases, both fail:** by `save_grants` (permission) and by `update_user` (role).

**Fix:** end the links in the same change that takes the role or permission away. An epoch stored with the link (BY3) covers the role only if a role change moves it, and does not cover a changed grant.

### BY2 — Low — The count of wrong addresses refuses good links

**Where:** `share.rs:516-532` (`open`; the files of the page go through it too).

**Cause:** each request is charged as a wrong one before the lookup and given back afterwards. The key is the client's address, 30 a minute.

**Ran, four databases, all three fail:**
- 40 good requests at once from one address: 10 answered 429, with no wrong one before.
- 40 requests at once for a private file of the page: 10 answered 429. The test asks for one file 40 times; a page with many private pictures would do the same (reasoned).
- One client asks for two wrong addresses a second. Of 24 tries by somebody else behind the same address, over four minutes, 0 opened a good link.

Held: another address of the same network is not held up.

**Fix:** look up first and charge only failures, and never refuse a good token. The token has 256 random bits, so it does not need the throttle against guessing. This changes the present rule that a client over the limit gets the same refusal for a good token; `attack_guesses_are_throttled_and_a_good_link_answers_no_differently` states that rule, so the change needs the project owner's agreement.

### BY4 — Low — A stranger chooses the page the owner's mailed link goes on to, and words in the message

**Where:** `crates/corlith-mail/src/notifier.rs:167` (`safe_onward`), `194` (`with_onward`), `618` (`request_registration_keeping`), `897` and `905` (the links of the two messages); `crates/corlith-admin/src/account.rs` (`register`).

**Cause:** `to` of the sign-up form goes into the mail that the owner of the address gets. Requests for one address join, and the first `to` stays.

**Ran, four databases, all five fail:**
- A stranger signs up `victim@example.com` with `to=/oauth/authorize?client_id=…`. The owner follows the link, chooses a password, signs in, and lands on that page.
- The same for somebody with an account: the sign-in link of "you already have an account" leads there.
- `to=/Your-account-is-locked.Call-1-800-555-0199-now` stands readable in both messages, sent by the site itself.
- The owner signs up too, on the way to a page of their own. The message has the stranger's page, with a mail outage and without one.

Only pages of this site can be named. Nine forms of other addresses (`//`, `/\`, `\/`, a tab, a scheme, a leading space and others) were tried and none came through. What the authorisation page then asks of the owner was not examined.

**Fix:** keep `to` in the session of the browser that asked, not in the mail. If the mail must carry it, carry an opaque reference that counts only in that browser. Put none on "you already have an account".

### BY5 — Low — A link made while the item is published shows a later draft

**Where:** `share.rs:317-332`: `check` runs before the lock, and nothing is checked again under it.

**Exploit:** `make` finds the item unpublished and waits for the lock. The item is published, which ends the links there are. Then the new link is written. While the item is public the link shows nothing; the next draft, which nobody shared, is shown.

**Ran:** fails on PostgreSQL, MySQL and MariaDB ("the link shows a later draft"). The test holds the governance lock to stop at that moment. On SQLite it cannot be shown this way, because the lock holds up the publication too; there it is reasoned only.

**Fix:** check again under the lock, in the transaction that writes the link.

### BY6 — Low — No test guards the signed addresses of a private picture's smaller copies

**Where:** `crates/corlith-kernel/src/presented.rs`, `serve_files_below`: `view.insert("renditions", json!({}))`.

**Cause:** `MediaService::view` gives a private file's renditions signed addresses, which work without the link and would outlast it. This line takes them off the page. The code is right, but with the line taken out all 11 tests of `share_links` still pass.

**Ran:** `a_private_picture_has_no_address_that_outlives_the_link` passes on four databases with the unmodified code, and fails on SQLite with the line taken out.

**Fix:** add the test.

### Info

1. **Old choice of update mail (test ran, fails on four databases).** A pending account with `updates_opt_in = true` from before the BX3 fix keeps it when an administrator makes the account active. The test sets the old value by SQL. Clear it in a migration or in the status change.
2. **`hand_over` (`crates/corlith-jobs/src/job.rs:1030`, reasoned).** It clears the holder's key by id alone; a condition on the key would be safer. A passing database error outside `hand_over` still costs the job an attempt. Nothing is lost.
3. **`take_unique_key` is no lock.** Six jobs that took one key together all got it and all went on ("sent 6 of 6", on the servers). Say so in its documentation. In the account mail it does no harm (see "What held").
4. **`shareable` (reasoned and mutated).** Its `may_view_unpublished` check has no failing test. The check at opening covers what a holder sees, and that one is tested.
5. **`no-store` in `shared_preview.rs`.** No test fails without it, including one that asserts `no-store` on the document, a 404 and a 429. The general layer in `corlith-http/src/security.rs` sets it when nobody else does. It is a second guard only.
6. **What a link shows (reasoned).** A link is meant to show items that visitors may not see even when published. Say so to whoever makes one.
7. **A test that failed once.** `a_person_without_the_administration_has_the_whole_page` failed once on PostgreSQL (303 instead of 200 at the confirmation) and then passed 8 times on a build with the switches in and none on. It uses the authenticator code of the step before; a step passing between making and checking the code would explain it. That cause is not confirmed.

## Verdicts on the earlier fixes

| Finding | Verdict | By |
|---|---|---|
| BX1 | Closed | mail `review83`, `stopped`, `outages` |
| BX2 | Closed; joined requests keep the first `to` (BY4) | `bx2_…`; fails with its guard out |
| BX3 | Closed for new sign-ups; old rows remain (Info 1) | `bx3_…`, `address` |
| BX4 | Closed | `bx4_…`, `plugin_menu`; the latter fails with the twin check out |
| BX5 | Closed | `review83` suites; guards listed below |

**The changed test.** An attacker with only the password still cannot enrol and gets no session. What changed: the one mailed code now stays good on a second sign-in instead of being replaced. The owner uses it up, and it is then refused to the attacker. The audit has one record instead of two. The new `f18_…` tests cover the rest.

## What I tried that held

Ran on four databases:
- **Shared preview document:** the token is in it once. It has `no-store`, `no-referrer`, no cookie and no canonical address. A 404 and a 429 are `no-store` too.
- **Older server process:** a session row with an empty `user_id` is found and ended. A row with a stale owner shows and gives nobody another's session, but its real owner does not see it in the list until a newer process saves it. The older process was simulated by SQL. By reading, its sign-in always makes a new row, so a stale owner does not arise that way.
- **Two resets for one address:** run together by three workers, four rounds. One message each time, its link works, no job left.
- **Sign-in pages:** `/account/security`, `Auth/TwoStepSetup` and `Auth/TwoStepCodes` link no design's sheet (no database involved).
- **Links:** they end with a revoked token, a blocked or deleted account, publication and a deleted agent.

By reading only: backups leave the links out (`corlith-backup/src/tables.rs:458`).

**Two mails taking one key.** A new request joins the one that waits, defers one second while a running one is undecided, or takes the place of one that then ends as outdated. The loser gets `false` at its next attempt and is dropped. The deferral is bounded by the running job's time limit. The overflow jobs have keys of their own, so two messages are possible there, as documented.

## Mutations

One guard at a time was switched off, on SQLite unless said otherwise. With no switch on, every suite used was green. The code was restored afterwards.

| Guard taken out | Caught by |
|---|---|
| Links: public at opening, maker's view, revoked token, lapsed link forgotten, end on publication, account discarded, expiry, maker's permission (at opening, in `shareable`, in `make`), draft needed, most per item, maker's hidden fields, file belongs to the page, throttle, `no-referrer` | `share_links` |
| Links: smaller copies emptied | **nothing in the batch** (BY6) |
| Links: `may_view_unpublished` in `shareable`; `no-store` | **nothing** (Info 4, 5) |
| Sessions: owner check when ending, password asked, own session not ended by its key, own session off the list, notice to the owner | `own_security` |
| Sessions: owner written on save; empty rows searched | `sessions` (the first also `own_security`) |
| New form token at the pending step | `fifteenth_review` |
| Enrolment: mailed code stays; code taken back if the mail is refused | `fifteenth_review` |
| Enrolment: owner told; permission to make a code | `own_security` |
| Confirmed address for update mail | `address` |
| `local_path` on the pages | `accounts` |
| `//` in `safe_onward` | **nothing**; the pages' own check still stops it (`accounts`) |
| Mail: stands / undecided / already sent | `stopped` (the first also `outages`) |
| Mail: settle | `stopped`: four tests did not finish within 100 s |
| Mail: cut-off send stays counted | mail `review83` |
| Keys: job that gave way | `left_behind` on four databases, mail `review83` |
| Keys: collision tried again | `left_behind` on PostgreSQL only; **not** on SQLite, MySQL or MariaDB |

## What was not covered

- No browser tests, and no reading of the interface beyond the share-link and verify pages.
- No real older binary in a rolling upgrade; no several server processes.
- BY5 on SQLite. No timing measurements. No load.
- `corlith-kernel` unit tests, the command line suites and `cargo xtask ci` were not run.
- Links together with a plugin's own access rules were only read.

## Read before a release

1. BY3 and BY1 together: one rule for when a link ends, and `docs/ARCHITECTURE.md:2279-2295` and `docs/guide/site-builders.md:458-474` against it.
2. BY4: whether a sign-up needs to keep its page across browsers at all.
3. BY2: whether the throttle is worth keeping for a 256-bit token.
4. A rolling upgrade with a real older binary, for `user_id` of sessions.

## Status of the findings

| Finding | Severity | Status | Tests |
|---|---|---|---|
| BY1 | Low | open | `by1_…` (2) |
| BY2 | Low | open | `by2_…` (3) |
| BY3 | Medium | open | `by3_…` (3) |
| BY4 | Low | open | `by4_…` (3 in corlith-admin, 2 in corlith-mail) |
| BY5 | Low | open | `by5_…` |
| BY6 | Low | open (test missing) | `a_private_picture_has_no_address_that_outlives_the_link` |



## Exploit tests: `crates/corlith-admin/tests/review84a.rs`

```rust
//! Attacks of the eighty-fourth review, part 1: links that share a preview of an item, and the
//! page a sign-up goes on to.

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ConnectInfo;
use axum::http::{Method, StatusCode};
use common::*;
use corlith_auth::User;
use corlith_cache::ManualClock;
use corlith_core::settings::Registration;
use corlith_db::Db;
use corlith_entity::{Entity, FieldDefinition, Subtype};
use corlith_http::testing::{TestClient, TestResponse};
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::editorial::share::{FAILURES_PER_MINUTE, PUBLISHING_SHARE_PREVIEWS};
use corlith_kernel::governance::Actor;
use corlith_kernel::governance::api_tokens::{self, NewToken};
use corlith_kernel::media::NewUpload;
use corlith_kernel::{App, AppContext, EntityEdit};
use corlith_mail::testing::MemoryTransport;
use corlith_media::Visibility;
use serde_json::{Value, json};
use uuid::Uuid;

const EDITOR: [&str; 7] = [
    "admin.access",
    "content.story.create",
    "content.story.edit_any",
    "content.story.delete_any",
    "content.view_published",
    "content.view_unpublished",
    PUBLISHING_SHARE_PREVIEWS,
];

struct Site {
    app: App,
    /// As the tests have it: it writes where the site's own handle may not.
    db: Db,
    ctx: AppContext,
    clock: Arc<ManualClock>,
    ada: User,
    root: User,
}

impl Site {
    async fn new(db: Db) -> Self {
        let clock = ManualClock::new(chrono::Utc::now());
        let kept = clock.clone();
        let app = app_with(db.clone(), |builder| {
            builder
                .clock(kept)
                .settings(|settings| settings.api.enabled = true)
        })
        .await;
        let ctx = app.context().clone();
        let story = Subtype::new(name("content"), name("story"), "Story")
            .with_field(FieldDefinition::new(name("body"), "Body", name("text")))
            .with_field(FieldDefinition::new(name("paper"), "Paper", name("file")));
        ctx.entity_access
            .create_subtype(&Actor::testing_operator(), story)
            .await
            .expect("subtype");
        role(&ctx, "sharer", &EDITOR).await;
        let root = admin(&ctx).await;
        let ada = user(&ctx, "ada", &["sharer"]).await;
        Self {
            app,
            db,
            ctx,
            clock,
            ada,
            root,
        }
    }

    async fn item(&self, title: &str, published: bool, fields: Value) -> Entity {
        let root = self.ctx.access.principal_for(Some(self.root.id)).await;
        let Value::Object(fields) = fields else {
            panic!("fields are an object")
        };
        let edit = EntityEdit {
            title: title.to_owned(),
            published,
            fields,
        };
        self.ctx
            .entity_access
            .create(&root.expect("root"), name("content"), name("story"), edit)
            .await
            .expect("item")
    }

    /// A link to `item` that `client` makes on its page, for `days`.
    async fn link(&self, client: &mut TestClient, item: Uuid, days: i64) -> String {
        let url = format!("/admin/content/content/{item}/share-links");
        let response = client
            .inertia_json(Method::POST, &url, &json!({ "days": days }))
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
        let page = response.page();
        page.props["created"]["address"]
            .as_str()
            .unwrap_or_else(|| panic!("{:?}", page.props["created"]))
            .to_owned()
    }

    /// Whether `address` shows its item to somebody who is not signed in.
    async fn shows(&self, address: &str) -> bool {
        let mut visitor = TestClient::new(self.app.router());
        let response = visitor.inertia_get(local(address)).await;
        match response.status {
            StatusCode::OK => true,
            StatusCode::NOT_FOUND => false,
            other => panic!("{other}: {}", response.text()),
        }
    }
}

/// The path and query of `address`.
fn local(address: &str) -> &str {
    let start = address.find("/shared-preview/").expect("a preview address");
    &address[start..]
}

/// `address` asked for from `peer`.
async fn from(app: &App, address: String, peer: &'static str) -> StatusCode {
    let mut request = corlith_http::testing::inertia_get(&address, None)
        .body(axum::body::Body::empty())
        .expect("request");
    let peer: SocketAddr = peer.parse().expect("an address");
    request.extensions_mut().insert(ConnectInfo(peer));
    TestClient::new(app.router()).send(request).await.status
}

// BY1: a link comes back with its maker's permission

/// "It also ends with … their permission", and "the permission given back later does not bring
/// old links back": so it is only while somebody opens the link, or the hourly job comes by,
/// between the two.
#[corlith_db::test]
async fn by1_a_link_stays_ended_when_its_makers_permission_is_given_back(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    assert!(site.shows(&link).await);
    let grant = async |held: Vec<&str>| {
        let held: Vec<String> = held.into_iter().map(str::to_owned).collect();
        let grants = [("sharer".to_owned(), held)].into();
        let operator = Actor::testing_operator();
        corlith_kernel::governance::save_grants(&site.ctx, &operator, grants, true, &[])
            .await
            .expect("granted");
    };
    let mut without = EDITOR.to_vec();
    without.retain(|one| *one != PUBLISHING_SHARE_PREVIEWS);
    grant(without).await;
    // Nobody opens the link meanwhile, and the hourly job has not come by.
    grant(EDITOR.to_vec()).await;
    assert!(
        !site.shows(&link).await,
        "a link made before the permission was taken away shows the item again"
    );
}

/// The same for the role itself: taken from the account, and given to it again.
#[corlith_db::test]
async fn by1_a_link_stays_ended_when_its_maker_gets_the_role_again(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    // As the people page does it: the role is taken, and given back.
    for roles in [vec![], vec!["sharer".to_owned()]] {
        let change = corlith_kernel::governance::UserChange {
            username: "ada".into(),
            email: "ada@example.com".into(),
            password: None,
            status: corlith_auth::UserStatus::Active,
            roles: roles.into_iter().collect(),
        };
        let operator = Actor::testing_operator();
        corlith_kernel::governance::update_user(&site.ctx, &operator, site.ada.id, change, &[])
            .await
            .expect("changed");
    }
    assert!(
        !site.shows(&link).await,
        "a link made before the role was taken away shows the item again"
    );
}

// BY2: the count of wrong addresses refuses good ones

/// A page with many private files, or many people behind one address, ask at the same moment: each
/// request is counted as a wrong one until it is found to be good.
#[corlith_db::test]
async fn by2_a_good_link_is_not_refused_for_being_opened_often_at_once(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let good = local(&site.link(&mut ada, draft.id, 7).await).to_owned();
    let mut asked = tokio::task::JoinSet::new();
    for _ in 0..FAILURES_PER_MINUTE + 10 {
        let (app, good) = (site.app.router(), good.clone());
        asked.spawn(async move {
            let mut request = corlith_http::testing::inertia_get(&good, None)
                .body(axum::body::Body::empty())
                .expect("request");
            let peer: SocketAddr = "192.0.2.7:4000".parse().expect("an address");
            request.extensions_mut().insert(ConnectInfo(peer));
            TestClient::new(app).send(request).await.status
        });
    }
    let mut refused = 0;
    while let Some(status) = asked.join_next().await {
        match status.expect("ends") {
            StatusCode::OK => {}
            StatusCode::TOO_MANY_REQUESTS => refused += 1,
            other => panic!("{other}"),
        }
    }
    assert_eq!(refused, 0, "good requests answered 429, with no wrong one");
}

/// The private files of one page, as a browser asks for them over one connection.
#[corlith_db::test]
async fn by2_the_private_files_of_a_page_are_served_when_asked_for_at_once(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    let root = root.expect("root");
    let upload = NewUpload {
        filename: "secret.txt".into(),
        declared_type: None,
        visibility: Visibility::Private,
    };
    let actor = Actor::unattended(site.root.id);
    let stored = ctx
        .media
        .upload(ctx, &root, &actor, None, upload, "the plan".as_bytes())
        .await
        .expect("uploads");
    let fields = json!({ "paper": { "file_id": stored.id } });
    let draft = site.item("With a paper", false, fields).await;
    let mut admin = login(&site.app, "root").await;
    let address = site.link(&mut admin, draft.id, 7).await;
    let mut visitor = TestClient::new(site.app.router());
    let page = visitor.inertia_get(local(&address)).await.page();
    let own = page.props["media"][stored.id.to_string()]["url"]
        .as_str()
        .expect("an address")
        .to_owned();
    let mut asked = tokio::task::JoinSet::new();
    // As many as a gallery of the item would have.
    for _ in 0..FAILURES_PER_MINUTE + 10 {
        let (app, own) = (site.app.router(), own.clone());
        asked.spawn(async move {
            let mut request = corlith_http::testing::request(Method::GET, &own)
                .body(axum::body::Body::empty())
                .expect("request");
            let peer: SocketAddr = "192.0.2.7:4000".parse().expect("an address");
            request.extensions_mut().insert(ConnectInfo(peer));
            TestClient::new(app).send(request).await.status
        });
    }
    let mut refused = 0;
    while let Some(status) = asked.join_next().await {
        if status.expect("ends") == StatusCode::TOO_MANY_REQUESTS {
            refused += 1;
        }
    }
    assert_eq!(refused, 0, "files of the page answered 429");
}

/// Somebody behind the same address (an office, a carrier's gateway, a proxy the site does not
/// know) asks for wrong addresses, two a second: nobody there opens a good link while that goes on.
#[corlith_db::test]
async fn by2_a_good_link_opens_while_another_client_of_the_address_guesses(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let good = local(&site.link(&mut ada, draft.id, 7).await).to_owned();
    let (mut tries, mut opened) = (0, 0);
    for second in 0..300_u32 {
        for half in 0..2 {
            let guess = format!("/shared-preview/item?token={:064x}", second * 2 + half);
            from(&site.app, guess, "192.0.2.7:4000").await;
        }
        if second >= 60 && second % 10 == 0 {
            tries += 1;
            if from(&site.app, good.clone(), "192.0.2.7:5000").await == StatusCode::OK {
                opened += 1;
            }
        }
        site.clock.advance(Duration::from_secs(1));
    }
    assert_eq!(
        opened, tries,
        "of {tries} tries in four minutes {opened} opened the good link"
    );
}

// BY3: a link outlives what it was made with

/// Whoever got into an account makes a link in its session, and another with an API token of the
/// account. The owner sets a new password, which ends every session and API token of the account.
/// Both links are still good.
#[corlith_db::test]
async fn by3_a_link_ends_with_the_session_or_token_it_was_made_with(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let draft = site.item("Draft", false, json!({})).await;
    let mut intruder = login(&site.app, "ada").await;
    let by_session = site.link(&mut intruder, draft.id, 7).await;
    let (token, by_token) = token_link(&site, draft.id, None).await;
    let gate = corlith_auth::testing::authorized();
    let changed = ctx
        .users
        .set_password(&gate, site.ada.id, "a quite different phrase 7");
    changed.await.expect("changed");
    // Both are over.
    let after = intruder.inertia_get("/admin/account/security").await;
    assert_ne!(after.status, StatusCode::OK, "the session is over");
    let input = json!({ "type": "story", "id": draft.id });
    let later = call_tool(&site.app, &token, "content.preview_links", &input).await;
    assert_eq!(later.status, StatusCode::UNAUTHORIZED, "the token is over");
    let shown = (site.shows(&by_session).await, site.shows(&by_token).await);
    assert_eq!(
        shown,
        (false, false),
        "links made in a session and with a token that were ended still show the item"
    );
}

/// A link made with an API token that has run out (not revoked) is still good.
#[corlith_db::test]
async fn by3_a_link_ends_when_the_token_it_was_made_with_runs_out(db: Db) {
    use corlith_db::sea_query::Query;
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let (token, link) = token_link(&site, draft.id, Some(1)).await;
    assert!(site.shows(&link).await);
    let past = corlith_db::Timestamp::saturating(chrono::Utc::now() - chrono::TimeDelta::hours(1));
    let run_out = Query::update()
        .table("api_tokens")
        .value("expires_at", past)
        .to_owned();
    site.db.execute(&run_out).await.expect("run out");
    let input = json!({ "type": "story", "id": draft.id });
    let later = call_tool(&site.app, &token, "content.preview_links", &input).await;
    assert_eq!(later.status, StatusCode::UNAUTHORIZED, "the token ran out");
    assert!(
        !site.shows(&link).await,
        "a link made with a token that ran out still shows the item"
    );
}

/// An agent makes a link; somebody pauses the agent. Its token is refused from then on; is its link?
#[corlith_db::test]
async fn by3_a_link_made_by_an_agent_shows_nothing_while_the_agent_is_paused(db: Db) {
    use corlith_kernel::governance::agents;
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let operator = Actor::testing_operator();
    let draft = site.item("Draft", false, json!({})).await;
    let new = agents::NewAgent {
        name: "helper".into(),
        owner: site.ada.id,
        budgets: agents::Budgets::default(),
    };
    let agent = agents::create(ctx, &operator, new).await.expect("agent");
    let new = agents::NewAgentToken {
        name: "own".into(),
        scopes: EDITOR.map(str::to_owned).to_vec(),
        expires_in_days: None,
    };
    let token = agents::create_token(ctx, &operator, agent.id, new).await;
    let token = token.expect("token").token.expose().to_owned();
    let input = json!({ "type": "story", "id": draft.id });
    let made = call_tool(&site.app, &token, "content.share_preview", &input).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    let link = found(&made.json(), "address").expect("an address");
    assert!(site.shows(&link).await);
    agents::pause(ctx, &operator, agent.id).await.expect("paused");
    let later = call_tool(&site.app, &token, "content.preview_links", &input).await;
    assert_ne!(later.status, StatusCode::OK, "the agent is paused");
    assert!(!site.shows(&link).await, "a paused agent's link still shows the item");
}

/// An API token of ada's, good for `days`, and a link to `item` made with it.
async fn token_link(site: &Site, item: Uuid, days: Option<i64>) -> (String, String) {
    let new = NewToken {
        owner: site.ada.id,
        name: "own".into(),
        scopes: Some(EDITOR.map(str::to_owned).to_vec()),
        expires_in_days: days,
    };
    let token = api_tokens::create(&site.ctx, &Actor::testing_operator(), new)
        .await
        .expect("token");
    let token = token.token.expose().to_owned();
    let input = json!({ "type": "story", "id": item, "days": 7 });
    let made = call_tool(&site.app, &token, "content.share_preview", &input).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    let link = found(&made.json(), "address").expect("an address");
    (token, link)
}

/// The text under `key` anywhere in `value`.
fn found(value: &Value, key: &str) -> Option<String> {
    match value {
        Value::Object(map) => map
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| map.values().find_map(|inner| found(inner, key))),
        Value::Array(all) => all.iter().find_map(|inner| found(inner, key)),
        _ => None,
    }
}

async fn call_tool(app: &App, token: &str, tool: &str, input: &Value) -> TestResponse {
    let request = corlith_http::testing::request(Method::POST, &format!("/api/v1/tools/{tool}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(axum::body::Body::from(input.to_string()))
        .expect("request");
    TestClient::new(app.router()).send(request).await
}

// BY4: the page a sign-up goes on to

const BASE: &str = "http://localhost:8080";
const NEW_PASSWORD: &str = "a brand new passphrase 42";

async fn app_with_mail(db: Db) -> (App, MemoryTransport) {
    let transport = MemoryTransport::new();
    let sent = transport.clone();
    let app = app_with(db, |builder| {
        builder
            .mail_transport(Arc::new(transport))
            .settings(|settings| settings.accounts.registration = Registration::Open)
    })
    .await;
    (app, sent)
}

async fn deliver(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
}

async fn post(client: &mut TestClient, path: &str, body: Value) -> TestResponse {
    client.inertia_json(Method::POST, path, &body).await
}

/// Somebody types another person's address into the sign-up form, with a page of their choice to
/// go on to. The owner of the address gets the site's own message; its link leads, after the
/// owner has chosen a password and signed in, to that page.
#[corlith_db::test]
async fn by4_a_stranger_does_not_choose_where_the_owners_link_goes_on_to(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let chosen = "/oauth/authorize?client_id=somebody-elses&scope=openid+email";
    let mut stranger = visitor(&app).await;
    let body = json!({ "email": "victim@example.com", "to": chosen });
    post(&mut stranger, "/register", body).await;
    deliver(ctx).await;
    let mails = sent.sent();
    assert_eq!(mails.len(), 1);
    let text = mails[0].text.as_deref().expect("text body").to_owned();

    // The owner follows the link of the message, in a browser of their own.
    let link = text
        .split_whitespace()
        .find(|word| word.starts_with(&format!("{BASE}/verify?token=")))
        .expect("a link");
    let mut owner = visitor(&app).await;
    let page = owner.inertia_get(&link[BASE.len()..]).await.page();
    let token = page.props["token"].as_str().expect("a token").to_owned();
    let done = post(
        &mut owner,
        "/verify",
        json!({
            "token": token, "username": "victim",
            "password": NEW_PASSWORD, "password_confirmation": NEW_PASSWORD,
            "to": page.props["to"],
        }),
    )
    .await;
    let login = done.location().expect("to the sign-in page").to_owned();
    let form = owner.inertia_get(&login).await.page();
    let signed_in = post(
        &mut owner,
        "/login",
        json!({ "identifier": "victim", "password": NEW_PASSWORD, "to": form.props["to"] }),
    )
    .await;
    let went = signed_in
        .header("x-inertia-location")
        .or(signed_in.location())
        .map(str::to_owned);
    assert_ne!(
        went.as_deref(),
        Some(chosen),
        "the owner of the address was sent on to the page a stranger chose"
    );
}

/// The same for somebody who has an account already: the message "you already have an account"
/// carries a sign-in link that goes on to the stranger's page.
#[corlith_db::test]
async fn by4_a_stranger_does_not_choose_where_an_account_holders_sign_in_link_goes_on_to(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    user(ctx, "alice", &[]).await;
    let chosen = "/oauth/authorize?client_id=somebody-elses&scope=openid+email";
    let mut stranger = visitor(&app).await;
    let body = json!({ "email": "alice@example.com", "to": chosen });
    post(&mut stranger, "/register", body).await;
    deliver(ctx).await;
    let mails = sent.sent();
    assert_eq!(mails.len(), 1);
    let text = mails[0].text.as_deref().expect("text body").to_owned();
    let link = text
        .split_whitespace()
        .find(|word| word.starts_with(&format!("{BASE}/login")))
        .expect("a sign-in link")
        .to_owned();
    let mut alice = visitor(&app).await;
    let form = alice.inertia_get(&link[BASE.len()..]).await.page();
    let signed_in = post(
        &mut alice,
        "/login",
        json!({ "identifier": "alice", "password": PASSWORD, "to": form.props["to"] }),
    )
    .await;
    let went = signed_in
        .header("x-inertia-location")
        .or(signed_in.location())
        .map(str::to_owned);
    assert_ne!(
        went.as_deref(),
        Some(chosen),
        "an account holder was sent on to the page a stranger chose: {link}"
    );
}

/// The address a stranger names is text of the stranger's in the site's own message.
#[corlith_db::test]
async fn by4_a_stranger_writes_no_words_into_the_message(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    user(ctx, "alice", &[]).await;
    let words = "/Your-account-is-locked.Call-1-800-555-0199-now";
    let mut stranger = visitor(&app).await;
    for email in ["victim@example.com", "alice@example.com"] {
        post(&mut stranger, "/register", json!({ "email": email, "to": words })).await;
    }
    deliver(ctx).await;
    let mails = sent.sent();
    assert_eq!(mails.len(), 2);
    let with: Vec<&str> = mails
        .iter()
        .filter_map(|mail| mail.text.as_deref())
        .filter(|text| text.contains("Your-account-is-locked.Call-1-800-555-0199-now"))
        .collect();
    assert!(with.is_empty(), "{}", with.join("\n----\n"));
}

// BY5: a link made while the item is published

/// A link is made while the item is being published: the check says "not public", the item is
/// published (which ends the links there are), then the link is written. It is a link to a later
/// draft nobody shared.
#[corlith_db::test]
async fn by5_a_link_made_while_the_item_is_published_shows_no_later_draft(db: Db) {
    use corlith_kernel::editorial::share;
    if db.backend() == corlith_db::Backend::Sqlite {
        // One writer at a time: the lock this test holds would hold up the publication too. The
        // same moment is there between the check and the lock, but not for a test to stop at.
        return;
    }
    let site = Site::new(db).await;
    let ctx = site.ctx.clone();
    let draft = site.item("Draft", false, json!({})).await;
    let ada = ctx.access.principal_for(Some(site.ada.id)).await;
    let ada = ada.expect("ada");
    // Whoever else is recording something holds the lock `make` waits for after its check.
    let held = ctx.governance.lock().await.expect("lock");
    let making = {
        let (ctx, id) = (ctx.clone(), draft.id);
        let actor = Actor::unattended(site.ada.id);
        tokio::spawn(async move {
            share::make(&ctx, &ada, &actor, &name("content"), id, None).await
        })
    };
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(!making.is_finished(), "it waits");
    let publish = async |title: &str, published: bool| {
        let root = ctx.access.principal_for(Some(site.root.id)).await;
        let stored = ctx.entities.get_raw(draft.id).await.expect("stored");
        let edit = EntityEdit {
            title: title.into(),
            published,
            fields: serde_json::Map::new(),
        };
        ctx.entity_access
            .update(&root.expect("root"), draft.id, stored.revision_id, edit)
            .await
            .expect("saved");
    };
    tokio::time::timeout(Duration::from_secs(5), publish("Out", true))
        .await
        .expect("saving does not wait for the lock");
    held.release().await.expect("released");
    let link = making.await.expect("ends").expect("made").address().to_owned();
    assert!(!site.shows(&link).await, "public: nothing to share");
    publish("A later draft", false).await;
    assert!(!site.shows(&link).await, "the link shows a later draft");
}

// BY6: the smaller copies of a private picture

/// A private picture is served below the link and nowhere else: no signed address of it, or of a
/// smaller copy, is on the page, for that one would work when the link has ended.
#[corlith_db::test]
async fn a_private_picture_has_no_address_that_outlives_the_link(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let photo = Subtype::new(name("content"), name("photo"), "Photo")
        .with_field(FieldDefinition::new(name("cover"), "Cover", name("image")));
    ctx.entity_access
        .create_subtype(&Actor::testing_operator(), photo)
        .await
        .expect("subtype");
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    let root = root.expect("root");
    let upload = NewUpload {
        filename: "secret.png".into(),
        declared_type: None,
        visibility: Visibility::Private,
    };
    let actor = Actor::unattended(site.root.id);
    let stored = ctx.media.upload(ctx, &root, &actor, None, upload, png().as_slice()).await;
    let stored = stored.expect("uploads");
    let fields = json!({ "cover": { "file_id": stored.id, "alt": "A plan" } });
    let Value::Object(fields) = fields else { panic!() };
    let edit = EntityEdit { title: "Photo".into(), published: false, fields };
    let draft = ctx
        .entity_access
        .create(&root, name("content"), name("photo"), edit)
        .await
        .expect("item");
    let mut admin = login(&site.app, "root").await;
    let address = site.link(&mut admin, draft.id, 7).await;
    let mut visitor = TestClient::new(site.app.router());
    let page = visitor.inertia_get(local(&address)).await.page();
    let view = &page.props["media"][stored.id.to_string()];
    assert!(view["url"].as_str().expect("url").starts_with("/shared-preview/item/files/"));
    assert_eq!(view["renditions"], json!({}), "{view}");
    let all = json!(page.props).to_string();
    assert!(!all.contains("signature=") && !all.contains("expires="), "{all}");
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
    let mut typed = kind.to_vec();
    typed.extend_from_slice(data);
    out.extend_from_slice(&typed);
    out.extend_from_slice(&crc32(&typed).to_be_bytes());
}

/// A grey RGB PNG of 900 × 700.
fn png() -> Vec<u8> {
    use std::io::Write;
    let mut raw = Vec::new();
    for _ in 0..700 {
        raw.push(0);
        raw.extend(std::iter::repeat_n(0x80_u8, 2700));
    }
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zlib.write_all(&raw).expect("compressed");
    let idat = zlib.finish().expect("compressed");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&900_u32.to_be_bytes());
    ihdr.extend_from_slice(&700_u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}
```

## Exploit tests: `crates/corlith-mail/tests/review84a.rs`

Cut down to the two tests of BY4 and what they need. This cut form was not compiled on its own; the full file named above was.

```rust
//! Eighty-fourth review, part 1: the page a sign-up goes on to when requests join.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use argon2::Params;
use async_trait::async_trait;
use chrono::DateTime;
use corlith_auth::{
    AuthConfig, PasswordHashing, RequestOutcome, SelfServiceConfig, SignUp, ThrottleConfig,
    UserService,
};
use corlith_db::Db;
use corlith_jobs::testing::{InlineRunner, ManualClock};
use corlith_jobs::{Jobs, JobsConfig};
use corlith_mail::testing::MemoryTransport;
use corlith_mail::{
    AccountLinks, AccountRequests, Email, MailNotifier, Mailer, SendError, Templates, Transport,
};

/// A mail server that refuses every message while it is told to.
#[derive(Debug, Clone, Default)]
struct Server {
    taken: MemoryTransport,
    away: Arc<AtomicBool>,
}

#[async_trait]
impl Transport for Server {
    async fn send(&self, email: &Email) -> Result<(), SendError> {
        if self.away.load(Ordering::SeqCst) {
            return Err(SendError::transient("451 try again later"));
        }
        self.taken.send(email).await
    }
}

const MINUTE: Duration = Duration::from_secs(60);

struct Site {
    clock: ManualClock,
    runner: InlineRunner,
    server: Server,
    requests: AccountRequests,
}

async fn site(db: Db) -> Site {
    common::migrate(&db).await;
    db.migrate(corlith_auth::SCHEMA).await.expect("auth schema");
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
    let server = Server::default();
    let mailer = Mailer::new(
        jobs.clone(),
        producer,
        Arc::new(server.clone()),
        Templates::with_defaults(),
        common::config(),
    )
    .expect("mailer");
    let auth = AuthConfig {
        hashing: PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("cheap params"),
        throttle: ThrottleConfig::default(),
    };
    let users = UserService::new(db.clone(), auth)
        .with_self_service(SelfServiceConfig::default(), Arc::new(MailNotifier::new()));
    let requests = AccountRequests::new(
        mailer,
        mint.module("accounts", corlith_mail::grants())
            .expect("valid"),
        corlith_mail::testing::ungated_flows(users),
        "Example",
        AccountLinks::new("https://site.example"),
    )
    .expect("registers");
    Site {
        runner: InlineRunner::new(jobs),
        clock,
        server,
        requests,
    }
}

impl Site {
    async fn signs_up(&self, email: &str, to: &str) {
        let asked = self
            .requests
            .request_registration_keeping(SignUp::new(email), None, Some(to.to_owned()))
            .await;
        assert_eq!(asked.expect("answered"), RequestOutcome::Accepted);
    }

    async fn pass(&self, time: Duration) {
        let mut left = time;
        while !left.is_zero() {
            self.runner.run_due().await.expect("runs");
            let step = left.min(MINUTE);
            self.clock.advance(step);
            left -= step;
        }
        self.runner.run_due().await.expect("runs");
    }

    fn sent(&self) -> Vec<Email> {
        self.server.taken.sent()
    }
}

/// Somebody types another person's address, with a page to go on to; the mail server is away. The
/// owner of the address signs up too, on the way to a page of their own. The two requests are one
/// job, and the message has the first page: the stranger's.
#[corlith_db::test]
async fn by4_the_owners_own_sign_up_does_not_go_on_to_a_strangers_page(db: Db) {
    let site = site(db).await;
    site.server.away.store(true, Ordering::SeqCst);
    site.signs_up("victim@example.com", "/a-page-the-stranger-chose").await;
    site.pass(MINUTE * 10).await;
    site.signs_up("victim@example.com", "/where-the-owner-was-going").await;
    site.pass(MINUTE * 10).await;
    site.server.away.store(false, Ordering::SeqCst);
    site.pass(MINUTE * 60).await;
    let sent = site.sent();
    assert_eq!(sent.len(), 1);
    let text = sent[0].text.as_deref().expect("text");
    assert!(
        !text.contains("stranger"),
        "the owner's link goes on to the stranger's page: {text}"
    );
}

/// The same with no outage: the stranger's request has not run yet when the owner's comes.
#[corlith_db::test]
async fn by4_a_sign_up_that_joins_another_keeps_its_own_page(db: Db) {
    let site = site(db).await;
    site.signs_up("victim@example.com", "/a-page-the-stranger-chose").await;
    site.signs_up("victim@example.com", "/where-the-owner-was-going").await;
    site.pass(MINUTE).await;
    let sent = site.sent();
    assert_eq!(sent.len(), 1);
    let text = sent[0].text.as_deref().expect("text");
    assert!(
        !text.contains("stranger"),
        "the owner's link goes on to the stranger's page: {text}"
    );
}
```
