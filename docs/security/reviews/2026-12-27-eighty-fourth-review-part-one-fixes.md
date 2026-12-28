# Eighty-fourth review, part 1: the fixes read

2026-12-27, on `batch13` = `8c846e35`. The fixes read: `0a1fd733`, `483767b6`, `75e40043`. The reviewer wrote neither the code nor the fixes. Nothing was fixed, and the tree is restored.

**Summary.** No High or Medium finding is left.
- BY1, BY4 and BY6 are closed.
- BY3, BY5 and Info 1 are closed with a remainder.
- BY2 is closed for a client's own requests. Its third case (a neighbour's wrong addresses) still stands and waits for the project owner's decision, as the ROADMAP says.
- There are five new Low findings, CA1 to CA5.

## Verdicts

| Finding | Verdict | Why |
|---|---|---|
| BY1 | **Closed** | The invariant is fixed, not only the reported case. See "Ways there and back". One contrived way is left (Info 1). |
| BY2 | **Closed with a remainder** | Good links and their files are no longer charged. After 30 wrong addresses from one client, a good link asked for from the same address still gets 429 (ran, four databases). This is the open question in the ROADMAP. |
| BY3 | **Closed with a remainder** | A new password, signing out everywhere, a token run out or revoked, and an agent paused or deleted all end the link. Ending the *one* session it was made in does not (CA1). |
| BY4 | **Closed** | No mail carries a page. The page is used once, and the longer session does not survive signing in. |
| BY5 | **Closed with a remainder** | The check under the lock holds on PostgreSQL, MySQL and MariaDB. Its two row locks are taken in the opposite order to a deletion's (CA5). On SQLite the race is reasoned only: there is one writer, and the check is now in the writing transaction. |
| BY6 | **Closed** | The test is there and passes on four databases. I did not repeat its mutation. |
| Info 1, update mail | **Closed for a change of status, not for a change of address** | CA4. |
| Info 2, 3 (`hand_over`, "no lock") | **Closed** | The condition on the key is there and has a test; the documentation says it is no lock. The new unit test in `queue_tests.rs` was read, not run. |
| Info 4 (`may_view_unpublished` in `shareable`) | **Test added** | It passes. I did not take the guard out. |
| Info 6 (what a link shows) | **Closed** | The text is on the page. |

## New findings

### CA1 — Low — A link outlives the one session it was made in

**Where:** `crates/corlith-kernel/src/governance/own_sessions.rs`, `end`, the branch `Some(key)`; `governance/credentials.rs`, `Credential`. `governance::accounts::end_sessions` with one session named should behave the same (reasoned).

**Cause:** a link stores the account's credential epoch, not the session. Ending one session does not move the epoch. `share.rs` and `docs/ARCHITECTURE.md` say that a link ends with "the session or API token of its maker".

**Exploit:** the owner sees an unknown session on `/account/security` and ends that one. The intruder is out but goes on reading the draft and its later saves through the link, up to 90 days.

**What limits it:** the link is listed on the same page and can be withdrawn there. The page also says links end with a new password or with signing out everywhere else. Nothing on it says that ending one session leaves them.

**Ran:** fails on all four databases.

**Fix:** either store the session's stored key with the link and delete those links in the transaction that ends the session, or say so when one session is ended and offer to withdraw the links. An ordinary sign-out should keep them.

### CA2 — Low — If the links' table is in trouble, no authority can be taken away

**Where:** `editorial/share.rs`, `follow_makers` and `end_of_nobody`; run from `GovernanceLock::commit_now`.

**Cause:** an error in the hook fails the change. The contract of `Changed` in `governance/mod.rs` says a callback only *records* what is to follow, "with writes that cannot wait on or be refused by anything else (no quota, no shared row, no unique key)". This hook reads the links, accounts, roles, tokens, agents and the key/value store, and deletes shared rows.

**Exploit:** the table cannot be read (the test renames it). Blocking an account, setting a password and taking a role all fail, and the account stays active. The command line goes through the same functions, so the operator is shut out of these changes too (reasoned).

**Ran:** fails on all four databases. No way for an attacker to bring this state about was found, hence Low.

**Fix:** keep the deletion in the transaction, but behind a savepoint. If it fails, log it, let the change through and leave a record that ends the links later. Opening a link asks the same rule anyway, so a failed deletion only risks a link that comes back.

### CA3 — Low — Each change of authority looks at every credential links were made with, under the gate

**Where:** `editorial/share.rs`, `MAKER_CHANGES` and `end_of_nobody`.

**Cause:** about 21 statements run one after another for each token that has a link, whoever the change is about. Links past their time count too, until the hourly job. The prefix `user.` also covers records that take no right away: a sign-up, a mailed link, a wrong second step (reasoned from the prefix). The hook is registered last, so `CHANGE_HOOKS_DEADLINE`, which is looked at only *before* each hook, never bounds it.

**Ran:** blocking an account that has no links:

| Tokens with links | Statements | SQLite | PostgreSQL | MySQL | MariaDB |
|---|---|---|---|---|---|
| 0 | 71 to 73 | 4 ms | 42 ms | 40 ms | 37 ms |
| 50 | 1121 to 1123 | 43 ms | 463 ms | 506 ms | 456 ms |
| 100 | 2171 to 2173 | 94 ms | 787 ms | 870 ms | 1098 ms |

An account holds at most 50 living tokens, so it takes several accounts to make this long. With a database a millisecond away, 100 tokens would add at least two seconds during which no other authority change runs (reasoned). No load was simulated.

**Fix:** look only at the accounts, tokens and agents the change names, and at all of them only for roles, grants and imports. Leave out links past their time. Read the credentials in a few set queries. List the actions that take something away instead of the prefix `user.`.

### CA4 — Low — The choice of update mail moves to an address nobody confirmed

**Where:** `crates/corlith-auth/src/user.rs`, `UserService::update`. `email_changed` clears `email_verified_at` and leaves `updates_opt_in`.

**Cause:** the invariant is "no update mail to an address that is not confirmed". The fix covers a change of status and, once, the migration.

**Exploit:** a confirmed account wants update mail. An administrator gives it another address, for example with a slip in it. The new address is unconfirmed and is down for update mail. Migration 0009 ran before and does not come by again.

**Ran:** fails on all four databases. I saw nothing in the product that sends such mail yet.

**Fix:** clear the choice together with `email_verified_at`, and have whoever sends update mail ask for a confirmed address as well.

### CA5 — Low — Making a link to a translation can lose a deadlock and fail

**Where:** `editorial/share.rs`, `is_public_in`: it locks the translation, then its original. A deletion locks by id (`corlith-entity/src/storage.rs`, `lock_for_delete_statement`), which is usually the original first.

**Exploit:** somebody makes a link to a translation while the original is being deleted.

**Ran:**
- **With the product's own functions**, 25 rounds a run and two runs a database: one failure on PostgreSQL, "the transaction lost a lock conflict: … deadlock detected", from `make`. None on SQLite, MySQL or MariaDB.
- **With the deletion's locks held by the test:** a deadlock on each of the three servers. PostgreSQL gave up the link; MySQL and MariaDB gave up the deletion. Deletions in the product try again; `make` does not.
- Afterwards the gate is free and no link is left. The harm is one storage error for whoever makes the link.

**Fix:** read `translation_of` first, then lock both rows in one statement in the order of their ids, or run `make` again after a lost lock conflict.

### Info

1. **A loan that runs out by the clock ends no link.** `loans::settle` records nothing for it, so the hook does not run. The link comes back only if a plugin lent the role, the role then got the sharing permission within the minute before `settle` looks, the loan ran out, nobody opened the link within the hour, and the permission came back by a grant to every signed-in person. Ran on four databases: the link shows again. Giving the role back to the account does not revive it, because that moves the epoch (ran). The comment in `share.rs` that no plugin lends the permission is not quite true.
2. **`by1_a_link_stays_ended_when_its_maker_gets_the_role_again` does not guard the hook.** It passes with the hook off, since a change of roles moves the epoch. `by1_a_link_stays_ended_when_its_makers_permission_is_given_back` and `by1_what_comes_back_brings_no_link_back` do guard it.
3. **The wording of the list of links goes to every page.** `auth-previews-` is in neither `ADMIN_PAGE_PREFIXES` nor `PUBLIC_PAGE_PREFIXES`. Nothing is missing; the sign-in page carries about 17 messages it never shows. Put the prefix in both lists, and in `i18n.test.ts`.
4. **Somebody else in the same browser.** Whoever signs in first within 28 hours of a sign-up goes on to that sign-up's page (reasoned). It is a page of this site only.
5. **A link to a sign-up form with `?to=`** still lets its author choose the page, for whoever follows it and signs up, just as `/login?to=` does (reasoned).

## What was looked at hardest

**Ways there and back** (nobody opens the link between):

| Way | Result |
|---|---|
| Role deleted and made anew | held, ran |
| Administrator flag taken and given back | held, ran |
| Two-step rule of a role set and lifted | held, ran |
| Role taken from the account | held, ran |
| Grant taken, account blocked, agent paused, all agents paused | held, ran (the fix's own tests) |
| Making a link while the right goes, 10 rounds a run, both orders seen | no link left, ran |
| Undo, configuration import, command line | held, reasoned: the same functions and recorded actions |
| Permission's provider switched off | does not apply, reasoned: the core declares it |
| Expiry of an approval, maintenance mode | give and take no such right, reasoned |
| Restoring a backup | held, reasoned: the links are left out |
| Loan run out by the clock | Info 1 |

**BY2.**
- The charge is one step under a mutex, and at most 30 of many wrong addresses asked for at once are told "not found" (the fix's test).
- A client over the limit gets the same refusal for a good and a wrong token.
- Below the limit the two differ, as they must: one shows the item. With 256 random bits that helps nobody guess.
- Timing was not measured.

**BY4.** Ran on four databases:
- No longer session without a page, with another site's page, with a refused address, or for somebody signed in.
- After signing in, the cookie has the usual time.
- After signing out, the next person goes to `/`.
- *Reasoned:* a page cannot be planted from another site, since the form needs the token. A row that lasts 28 hours needs a sign-up request that the mail limits let through.

**Migration 0009.** It touches only accounts without a confirmed address. An account an administrator made, whose holder chose update mail before the BX3 fix without confirming, loses the choice; that is in line with the present rule. Confirmed accounts keep theirs (the fix's test).

**One's own links.** Only links with `made_by` of the account, only in a session of one's own, never an address. The title is withheld where the account may not view the item unpublished. The tests fail when either guard is taken out.

**The merge with `e9fbe4de`.** `/account/security` and `/admin/account/security` are sent every message of the list. The sign-in catalogue, which the two-step pages share, has every message that the two-step pages, `EnrolmentPanel` and `RecoveryCodes` name (ran, four databases). The two-step pages themselves were not opened for this check.

**Migration 0018 was changed in place** (`maker_epoch`). It is not on `origin/main` as this copy knows it, so only databases of this batch are affected.

## What ran, and where

SQLite, PostgreSQL, MySQL and MariaDB, all green on each:

| Suite | Tests |
|---|---|
| corlith-admin `review84` / `share_links` | 26 / 11 |
| corlith-admin `own_security` / `two_step` | 6 / 17 |
| corlith-admin `interface`, filter `only_the` | 2 |
| corlith-http `review84` / `sessions` | 2 / 20 |
| corlith-auth, corlith-mail, corlith-jobs `review84` | 2, 2, 1 |

The tests of this review, `review84b` (13):

| Database | Passed | Failed |
|---|---|---|
| SQLite | 8 | 5: BY2's remainder, CA1 to CA4 |
| PostgreSQL | 7 | 6: the same and CA5 |
| MySQL, MariaDB | 8 | 5: as on SQLite |

`info_…` tests print what they see and pass. One of them returns at once on SQLite.

**Mutations** (SQLite; the BY5 one on PostgreSQL). With none on, `review84` and `share_links` were green.

| Guard taken out | Caught by |
|---|---|
| The hook of `follow_makers` | `by1_…` (2 of 3), `share_links` |
| Credential checked again in `make` | `by3_a_session_that_was_ended_makes_no_link` |
| Item public, checked under the lock | both `by5_…` |
| Pause of an agent | `by1_what_comes_back…`, `by3_a_link_made_by_an_agent…` |
| Charge for a wrong address | `by2_many_guesses…` and three others |
| Title withheld; only one's own links withdrawn | `a_person_sees_and_withdraws_their_own_links` |
| No longer session once signed in | the unit test in `session.rs`, `by4_the_longer_session…` of this review; **not** corlith-http `review84` |

## Not covered

- Frontend tests, browser tests, `cargo xtask ci`, the command line suites, kernel unit tests.
- Undo, import and the command line as ways there and back were read, not run.
- Several server processes, a real older binary, timing, load.
- A link's table held by a long lock instead of missing (reasoned: the change fails after 10 seconds).

## Exploit tests

They go in `crates/corlith-admin/tests/review84b.rs`. The helpers (`Site`, `local`, `from`, `post`, `EDITOR`, `NEW_PASSWORD` and the imports) are those of `review84.rs` beside it, lines 4–148, 629–668 and 709–733, with `.database_sessions()` added to the builder in `Site::new` (CA1 needs it).

```rust
use corlith_auth::UserStatus;
use corlith_kernel::governance;

fn operator() -> Actor {
    Actor::testing_operator()
}

async fn set_roles(site: &Site, roles: &[&str]) -> corlith_core::Result<User> {
    let change = governance::UserChange {
        username: "ada".into(),
        email: "ada@example.com".into(),
        password: None,
        status: UserStatus::Active,
        roles: roles.iter().map(|role| (*role).to_owned()).collect(),
    };
    governance::update_user(&site.ctx, &operator(), site.ada.id, change, &[]).await
}

/// One person asks for wrong addresses; another behind the same address opens a good link.
#[corlith_db::test]
async fn by2_a_neighbour_shuts_out_a_good_link(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut ada = login(&site.app, "ada").await;
    let link = site.link(&mut ada, draft.id, 7).await;
    let peer = "203.0.113.9:4000";
    for _ in 0..FAILURES_PER_MINUTE {
        let wrong = format!("/shared-preview/item?token={}", "ab".repeat(32));
        assert_eq!(from(&site.app, wrong, peer).await, StatusCode::NOT_FOUND);
    }
    let good = from(&site.app, local(&link).to_owned(), "203.0.113.9:4001").await;
    assert_eq!(good, StatusCode::OK, "a good link is refused for a neighbour's wrong ones");
}

/// BY3, what is left: the owner finds a session they do not know and ends that one, on the page of
/// their own sessions. The link made in it goes on showing the draft.
#[corlith_db::test]
async fn ca1_ending_a_session_ends_the_links_made_in_it(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let mut intruder = login(&site.app, "ada").await;
    let link = site.link(&mut intruder, draft.id, 7).await;
    let mut ada = login(&site.app, "ada").await;
    let page = ada.inertia_get("/account/security").await.page();
    let others = page.props["sessions"]["others"].as_array().expect("others");
    let key = others[0]["key"].as_str().expect("key");
    let body = json!({ "session": key, "password": PASSWORD });
    let done = post(&mut ada, "/account/security/sessions", body).await;
    assert_redirect(&done, 302, "/account/security");
    let shut = intruder.inertia_get("/admin/account/security").await;
    assert_ne!(shut.status, StatusCode::OK, "the session is over");
    assert!(
        !site.shows(&link).await,
        "the link made in the session that was ended still shows the draft"
    );
}

/// What follows a change of authority must not be able to refuse it: a revocation goes through
/// whatever state the links' table is in.
#[corlith_db::test]
async fn ca2_an_account_is_blocked_though_the_links_are_in_trouble(db: Db) {
    let site = Site::new(db).await;
    let away = match site.db.backend() {
        corlith_db::Backend::MySql | corlith_db::Backend::MariaDb => {
            "RENAME TABLE content_preview_links TO links_away"
        }
        _ => "ALTER TABLE content_preview_links RENAME TO links_away",
    };
    corlith_db::testing::execute_raw(&site.db, away).await.expect("away");
    let blocked =
        governance::set_user_status(&site.ctx, &operator(), site.ada.id, UserStatus::Blocked).await;
    let password =
        governance::set_password(&site.ctx, &operator(), site.ada.id, NEW_PASSWORD).await;
    let roles = set_roles(&site, &[]).await;
    let status = site.ctx.users.get(site.ada.id).await.expect("ada").status;
    eprintln!("trouble {:?}: {blocked:?} | {password:?} | {roles:?}", site.db.backend());
    assert_eq!(status, UserStatus::Blocked, "the account could not be blocked");
}

/// What a change of another account costs with links made with many tokens.
#[corlith_db::test]
async fn ca3_cost_of_a_change_by_the_tokens_links_were_made_with(db: Db) {
    let site = Site::new(db).await;
    let draft = site.item("Draft", false, json!({})).await;
    let bob = user(&site.ctx, "bob", &[]).await;
    let change = async |site: &Site| {
        let begun = std::time::Instant::now();
        let who = operator();
        let work = governance::set_user_status(&site.ctx, &who, bob.id, UserStatus::Blocked);
        let (blocked, statements) = corlith_db::testing::count(Box::pin(work)).await;
        blocked.expect("changed");
        let took = begun.elapsed();
        governance::set_user_status(&site.ctx, &operator(), bob.id, UserStatus::Active)
            .await
            .expect("changed");
        (statements, took)
    };
    change(&site).await;
    let mut taken = vec![(0, change(&site).await)];
    let epoch = site.ctx.users.credential_epoch(site.ada.id).await.expect("epoch");
    let eve = user(&site.ctx, "eve", &["sharer"]).await;
    let eves = site.ctx.users.credential_epoch(eve.id).await.expect("epoch");
    for n in 1..=100_u32 {
        // At most fifty tokens an account.
        let (owner, epoch) = if n <= 50 { (site.ada.id, epoch) } else { (eve.id, eves) };
        let new = NewToken {
            owner,
            name: format!("t{n}"),
            scopes: Some(EDITOR.map(str::to_owned).to_vec()),
            expires_in_days: None,
        };
        let token = api_tokens::create(&site.ctx, &operator(), new).await.expect("token");
        let now = corlith_db::Timestamp::now();
        let until =
            corlith_db::Timestamp::from_datetime(chrono::Utc::now() + chrono::TimeDelta::days(1));
        let row = Query::insert()
            .into_table(LINKS)
            .columns([
                "id", "digest", "item", "made_by", "maker_epoch", "made_with", "made_at", "until",
            ])
            .values([
                Uuid::now_v7().into(),
                format!("{n:064}").into(),
                draft.id.into(),
                owner.into(),
                epoch.into(),
                token.record.id.into(),
                now.into(),
                until.expect("time").into(),
            ])
            .expect("row")
            .to_owned();
        site.db.execute(&row).await.expect("stored");
        if n == 50 || n == 100 {
            taken.push((n, change(&site).await));
        }
    }
    eprintln!("cost {:?}: {taken:?}", site.db.backend());
    let (without, with) = (taken[0].1.0, taken[2].1.0);
    assert!(
        with < without + 100,
        "blocking another account takes {with} statements under the gate instead of {without}"
    );
}

/// An administrator gives a confirmed account another address: the choice of update mail its
/// holder made for the old one is not the new one's.
#[corlith_db::test]
async fn ca4_a_choice_does_not_move_to_an_address_nobody_confirmed(db: Db) {
    let site = Site::new(db).await;
    let ctx = &site.ctx;
    let confirmed = Query::update()
        .table("users")
        .value("email_verified_at", corlith_db::Timestamp::now())
        .and_where(Expr::col("id").eq(site.ada.id))
        .to_owned();
    site.db.execute(&confirmed).await.expect("confirmed");
    ctx.users.choose_updates(site.ada.id, true).await.expect("chosen");
    let change = governance::UserChange {
        username: "ada".into(),
        email: "stranger@example.org".into(),
        password: None,
        status: UserStatus::Active,
        roles: ["sharer".to_owned()].into(),
    };
    governance::update_user(ctx, &operator(), site.ada.id, change, &[]).await.expect("changed");
    assert_eq!(ctx.users.email_verified_at(site.ada.id).await.expect("reads"), None);
    assert!(
        !ctx.users.updates_opt_in(site.ada.id).await.expect("reads"),
        "update mail is wanted at an address nobody confirmed"
    );
}

/// A link to a translation made while its original is deleted: neither may fail for a lock.
/// (A race: it failed in one of two runs on PostgreSQL.)
#[corlith_db::test]
async fn ca5_a_link_to_a_translation_while_its_original_goes(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx.clone();
    let root = ctx.access.principal_for(Some(site.root.id)).await.expect("root");
    let mut failed = Vec::new();
    for round in 0..25_u64 {
        let original = site.item("Original", false, json!({})).await;
        let translated = site.item("Translation", false, json!({})).await;
        let as_translation = Query::update()
            .table("entities")
            .value("translation_of", original.id)
            .value("language", "de")
            .and_where(Expr::col("id").eq(translated.id))
            .to_owned();
        site.db.execute(&as_translation).await.expect("stored");
        let making = {
            let (ctx, root, id) = (ctx.clone(), root.clone(), translated.id);
            let actor = Actor::unattended(site.root.id);
            tokio::spawn(async move {
                share::make(&ctx, &root, &actor, &name("content"), id, None).await.map(drop)
            })
        };
        let deleting = {
            let (ctx, root) = (ctx.clone(), root.clone());
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(round * 2)).await;
                ctx.entity_access.delete(&root, original.id).await.map(drop)
            })
        };
        let (made, deleted) = tokio::join!(making, deleting);
        for (what, result) in [("make", made.expect("ends")), ("delete", deleted.expect("ends"))] {
            if let Err(error) = result
                && !matches!(error, corlith_core::Error::NotFound(_))
            {
                failed.push(format!("{round} {what}: {error:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// CA5 every time, on the three servers: the test is the deletion, stopped between its two locks.
/// It prints who lost; as a regression test, assert that neither did.
#[corlith_db::test]
async fn info_the_locks_of_a_link_are_in_the_other_order(db: Db) {
    if db.backend() == corlith_db::Backend::Sqlite {
        return;
    }
    let site = Site::new(db).await;
    let ctx = site.ctx.clone();
    let root = ctx.access.principal_for(Some(site.root.id)).await;
    let root = root.expect("root");
    let original = site.item("Original", false, json!({})).await;
    let translated = site.item("Translation", false, json!({})).await;
    let as_translation = Query::update()
        .table("entities")
        .value("translation_of", original.id)
        .value("language", "de")
        .and_where(Expr::col("id").eq(translated.id))
        .to_owned();
    site.db.execute(&as_translation).await.expect("stored");
    let lock = |id: Uuid| {
        Query::select()
            .column("id")
            .from("entities")
            .and_where(Expr::col("id").eq(id))
            .lock_exclusive()
            .to_owned()
    };
    let mut tx = site.db.begin_write().await.expect("begins");
    let _: Vec<(Uuid,)> = tx.fetch_all(&lock(original.id)).await.expect("locked");
    let making = {
        let (ctx, actor, id) = (ctx.clone(), Actor::unattended(site.root.id), translated.id);
        tokio::spawn(async move {
            let made = share::make(&ctx, &root, &actor, &name("content"), id, None).await;
            made.map(drop)
        })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let second: corlith_core::Result<Vec<(Uuid,)>> = tx.fetch_all(&lock(translated.id)).await;
    drop(tx);
    let made = making.await.expect("ends");
    eprintln!("order {:?}: deletion {:?}, link {made:?}", site.db.backend(), second.map(drop));
    // Whatever came of it, the gate is free.
    set_roles(&site, &[]).await.expect("the gate is free");
}
```

## Status

| Finding | Severity | Status | Test |
|---|---|---|---|
| BY2, neighbours | Low | owner's decision | `by2_a_neighbour_shuts_out_a_good_link` |
| CA1 | Low | open | `ca1_…` |
| CA2 | Low | open | `ca2_…` |
| CA3 | Low | open | `ca3_…` |
| CA4 | Low | open | `ca4_…` |
| CA5 | Low | open | `ca5_…`, `info_the_locks_…` |
