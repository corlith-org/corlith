# Eighty-second review: accounts that change their own address, background jobs, imports that keep addresses free (2026-12-25)

Attacks were run, on all four databases where locks matter.

Nobody can take over an account or get an address confirmed that they do not read, in anything I ran. I found three Medium problems and several Low ones; none is Critical or High. Nothing was fixed, committed or pushed. The worktree is clean at c7768258 and my target directory and scratch directory are deleted.

How I ran things: attack tests on SQLite, PostgreSQL, MySQL and MariaDB. For rule 11 I made guards switchable by an environment variable, built once, and ran the existing tests with each guard off. I built only these test binaries: auth `address`; jobs `turns_pauses_attempts`, `queue`, `workers`, `schedules` and lib; paths `store`; kernel `address`; admin `address` and `operations`.

## Findings

### BW1 — Medium — another account can keep an account from confirming its own address, and so from a password reset
- **Where:** `crates/corlith-auth/src/address.rs:109-112`. The budget is keyed by the address alone, `throttle::ADDRESS`, 3 per hour by default, whoever asks.
- **Steps:** An administrator changes Ann's address, so it is unconfirmed. Bobby, any account, asks three times an hour to change his address to Ann's. Ann then asks for the link to her own address.
- **Result:** Ann is told "We have sent a message to your address" and gets nothing. A reset goes only to a confirmed address (`account.rs:606`), so she has no reset either, for as long as Bobby repeats it. Ann also gets Bobby's "somebody asked for your address" notices.
- **Ran:** failing at auth level and end to end through the pages, on all four databases.
- **Fix:** do not let other accounts' requests spend the budget of the account that has the address. Key the asker's budget by account and address, keep a separate small cap on the "in use" notice per owner, and count a request for the address the account already has against the account alone.

Auth test (`crates/corlith-auth/tests/`, with `mod common`):
```rust
async fn ask(h: &Harness, user: &User, address: &str) -> RequestOutcome {
    let ask = AddressAsk { account: user.id,
        credential_epoch: h.users.credential_epoch(user.id).await.expect("epoch"),
        address: address.to_owned() };
    h.users.start_address_confirmation(&authorized(), ask, None).await.expect("asks").outcome
}
#[corlith_db::test]
async fn bw1_a_stranger_keeps_an_account_from_confirming_its_own_address(db: Db) {
    let h = Harness::with_self_service(db, SelfServiceConfig::default()).await;
    let ann = h.user("ann").await;
    let bob = h.user("bob").await;
    h.set_all("users", "email_verified_at", Option::<corlith_db::Timestamp>::None).await;
    for _ in 0..3 { assert_eq!(ask(&h, &bob, "ann@example.com").await, RequestOutcome::Accepted); }
    h.notifier.take();
    let outcome = ask(&h, &ann, "ann@example.com").await;
    let links = h.notifier.notices().iter()
        .filter(|n| matches!(n, AccountNotice::ConfirmAddress { .. })).count();
    assert!(outcome == RequestOutcome::Accepted && links == 1, "{outcome:?}, links {links}");
    // fails: Throttled { retry_after: 3600s }, links 0
}
```
End-to-end test (helpers as in `crates/corlith-admin/tests/address.rs`):
```rust
#[corlith_db::test]
async fn bw1_another_account_keeps_an_account_from_confirming_and_from_a_reset(db: Db) {
    let (app, sent) = app_with_mail(db).await;
    let ctx = app.context();
    let ann = user(ctx, "ann", &[]).await;
    user(ctx, "bobby", &[]).await;
    administered(ctx, ann.id, "ann.lee@example.com").await;
    let mut bob = sign_in(&app, "bobby").await;
    for _ in 0..3 {
        post(&mut bob, "/account/address",
            json!({ "email": "Ann.Lee@example.com", "password": PASSWORD })).await;
        deliver(ctx).await;
    }
    sent.take();
    let mut hers = sign_in(&app, "ann").await;
    post(&mut hers, "/account/address/link", json!({})).await;
    deliver(ctx).await;
    let link = sent.take().into_iter()
        .filter(|m| m.text.as_deref().is_some_and(|t| t.contains("token="))).count();
    let mut anybody = visitor(&app).await;
    post(&mut anybody, "/forgot-password", json!({ "email": "ann.lee@example.com" })).await;
    deliver(ctx).await;
    assert_eq!((link, sent.take().len()), (1, 0)); // fails: (0, 0)
}
```

### BW2 — Medium — a cancellation asked while leases are recovered is lost, and the job runs again
- **Where:** `crates/corlith-jobs/src/queue.rs` `recover_expired`/`recover` (about 1456-1547) and `crates/corlith-jobs/src/admin.rs:373-418` `cancel`.
- **Cause:** recovery reads `cancel_requested` in a SELECT and decides the new state from that read; its UPDATE checks token, state and lease but not the flag. A cancel landing in between is acknowledged as `Requested`, the job goes back to `pending`, and the next claim clears the flag.
- **Second face:** when recovery's write lands first, `cancel` finds the job neither pending nor running and answers `AlreadyFinished` for a job that waits and will run.
- **Result:** in 200 rounds, 199 jobs ran after their cancellation was acknowledged (SQLite, and PostgreSQL in the rerun; the first run on all four databases showed 136-199 lost). The realistic moment is an administrator cancelling a job that looks stuck because its worker died; the erasure's "asked to stop" for running jobs takes the same path.
- **Not new:** the old three-statement recovery had the same window between its statements, and `cancel` is unchanged. The batch rewrote recovery and kept the race.
- **Fix:** put `cancel_requested = <as read>` into `recover`'s WHERE and read the row again when it does not match. Have a claim cancel, not run, a pending job whose flag is set. Make `cancel` try again when neither of its two updates found the job in a non-final state.

Test (`crates/corlith-jobs/tests/`, with `mod common`; `task` makes a `Task::new(n, Action::Succeed)` job):
```rust
#[corlith_db::test]
async fn bw_a_cancellation_asked_while_leases_are_recovered_is_not_lost(db: Db) {
    let f = fixture(db).await;
    let (mut asked, mut lost, mut finished_but_waits, mut ran) = (0, 0, 0, 0);
    for n in 0..200 {
        let id = f.jobs.enqueue(task(&f.app, n)).await.expect("enqueues").id;
        assert_eq!(f.runner.abandon_one("gone", "default").await.expect("claims"), Some(id));
        f.clock.advance(Duration::from_secs(600));
        let (recovered, cancel) = tokio::join!(f.jobs.recover_expired(), f.jobs.cancel(id));
        recovered.expect("recovers");
        let state = f.jobs.get(id).await.expect("reads").expect("there").state;
        match cancel.expect("cancels") {
            CancelOutcome::Requested => { asked += 1; if state == JobState::Pending { lost += 1 } }
            CancelOutcome::AlreadyFinished if state == JobState::Pending => finished_but_waits += 1,
            _ => {}
        }
        f.runner.run_due().await.expect("runs");
        if f.log.ns().contains(&n) { ran += 1; }
    }
    assert_eq!((lost, finished_but_waits, ran), (0, 0, 0));
    // SQLite: asked 101, lost 101, finished-but-waits 98, ran 199
    // PostgreSQL: asked 195, lost 195, finished-but-waits 4, ran 199
}
```

### BW3 — Medium — with `run_due` a package's job has no turn while the modules have work
- **Where:** `crates/corlith-jobs/src/claim.rs:98-121` (`take` with no queue) and `crates/corlith-jobs/src/due.rs:43`.
- **Cause:** a claim over all queues takes the modules' queues first and looks at the shared ones only when it finds nothing. Before this batch the order was priority, then due time, over all queues.
- **Result:** a package job enqueued first did not run in ten runs of `run_due(3)` while three module jobs came due before each. This touches sites that run jobs through `run_due` only (I did not trace which commands call it); workers claim by queue and are not affected.
- **Ran:** failing on all four databases.
- **Fix:** give the shared queues a turn in the all-queues claim, for example every n-th claim, or whenever the oldest shared job is due before the best module job.

```rust
#[corlith_db::test]
async fn bw_run_due_gives_a_package_its_turn_among_modules(db: Db) {
    let f = fixture(db).await;
    let shop = f.mint.package("shop", Grants::new().job::<Task>()).expect("valid");
    f.jobs.enqueue(task(&shop, 999)).await.expect("enqueues");
    for round in 0..10 {
        f.clock.advance(Duration::from_secs(60));
        for n in 0..3 { f.jobs.enqueue(task(&f.app, round * 10 + n)).await.expect("enqueues"); }
        f.jobs.run_due(3).await.expect("runs");
    }
    assert!(f.log.ns().contains(&999)); // fails
}
```

### BW4 — Low — `without_addresses` leaves addresses in several spellings
- **Where:** `crates/corlith-jobs/src/redact.rs:63-82`; used by `attempts.rs:101`, `queue.rs:1323-1326` and `admin.rs:164`.
- **Claim it weakens:** `job_attempts` is listed as "without mail addresses" in `crates/corlith-cli/tests/personal_tables.rs`.
- **Ran:** a unit test in `redact.rs`. All of these come out with the address, or its local part, readable:
  - `ann%2540example.com` (encoded twice)
  - `ann&#64;example.com` and `ann&commat;example.com`
  - `ann=40example.com`
  - `"ann lee"@example.com` (the local part stays)
  - `ann\u0040example.com` inside JSON
  - `ann＠example.com` (full-width sign)
  - `ann (at) example.com`
  - "mailbox ann.lee of example.com"
  - a text that `bound_error` cuts at 1000 characters just before the `@` (the local part stays)
- **From 456149f0:** a job that is not sensitive keeps `550 ANN.LEE@EXAMPLE.COM unknown` in `last_error` when its payload has the address in lower case. Its attempt row is redacted; `last_error` is not.
- **Fix:** decode percent-encoding repeatedly, and entities, before looking; treat `=40`, `\u0040`, U+FF20 and U+FE6B as the sign; take addresses out before cutting; apply it to `last_error` of every job as it is to every attempt.

```rust
// in redact.rs `mod tests`
for text in ["GET /reset?to=ann%2540example.com failed", "to ann&#64;example.com",
    "to ann&commat;example.com", "RCPT ann=40example.com refused",
    "user \"ann lee\"@example.com unknown", "{\"to\":\"ann\\u0040example.com\"}",
    "ann (at) example.com", "to ann\u{ff20}example.com",
    "550 mailbox ann.lee of example.com is full"] {
    let out = without_addresses(text);
    assert!(!out.contains("ann") && !out.contains("example.com"), "{out}"); // each fails
}
let long = format!("{} ann.lee@example.com", "x".repeat(MAX_ERROR_CHARS - 8));
assert!(!without_addresses(&bound_error(&long, None, true)).contains("ann")); // fails
let payload = serde_json::json!({ "to": "ann.lee@example.com" });
assert!(!bound_error("550 ANN.LEE@EXAMPLE.COM unknown", Some(&payload), false).contains("ANN")); // fails
```

### BW5 — Low — the list of jobs shows the unique key that the page of one job leaves out
- **Where:** `crates/corlith-admin/src/jobs.rs:119-123` passes `JobInfo` whole; `:163-165` removes `unique_key` only on the job's page.
- **Result:** the list showed `"unique_key":"u:df11773f…"` for an address request. That key is an unsalted SHA-256 of account, epoch and address (`crates/corlith-mail/src/notifier.rs:698-713`). Whoever holds `jobs.administer` and knows the account's id can test guesses of the address it asks for; the reset key is the hash of the address alone.
- **Ran:** failing on all four databases. The tools `jobs.list` and `jobs.show` do not carry it (read).
- **Fix:** drop it from the list as well, or from `JobInfo`'s serialization; key the request hashes with the site key.

```rust
// Ann posts { email: "new@example.com", password } to /account/address; not delivered.
let list = page(&mut root, "/admin/jobs?state=pending", "Admin/Jobs/Index").await;
let request = list.props["jobs"]["items"].as_array().unwrap().iter()
    .find(|job| job["job_type"] == json!("mail.account_request")).unwrap().clone();
assert!(request.get("unique_key").is_none_or(Value::is_null)); // fails
```

### BW6 — Low — a plugin still passes for another with brackets that are not in the list
- **Where:** `crates/corlith-kernel/src/menu.rs:65-70` (`BRACKETS`) and `:283-285`.
- **Result:** these labels are shown as written, with no id beside them: `Forms <other>`, `‹other›`, `«other»`, `〖other〗`, `❲other❳`, `「other」`, `〈other〉` (U+2329/232A), `⟦other⟧`, `＜other＞`. The superscript and small parentheses I tried are caught.
- **Ran:** a kernel integration test with `MenuRegistry::grouped` and one `MainPage` of plugin `trap`; it fails with the nine labels above.
- **Fix:** a deny list will not close this. Decide by Unicode category (Ps/Pe/Pi/Pf plus `<`, `>` and their compatibility forms), or always show the id beside a plugin's page.

### BW7 — Low — guards with no failing test (rule 11)
Each was switched off alone, and the tests named at the top were run.

No failing test on any of the four databases:
- `queue.rs` `recover`: the token condition, the `state = running` condition and the `lease_expires_at < stamp` condition. The last is the guard against a worker that is still alive and renewed its lease.
- `claim.rs` `end_turn`: the compare-and-swap of the turn.
- `claim.rs` `lock`: the `run_at <= now` condition. The `state = pending` condition fails `claims_at_the_same_moment_take_different_jobs` on PostgreSQL and MySQL only (not on SQLite; not run on MariaDB).
- `attempts.rs` `note`: `without_addresses`.
- `queue.rs`: `without_addresses` on a sensitive job's failure. Only the redaction at reading (`admin.rs`) has a test, so nothing proves what is stored.
- `pause.rs` `Held::holds`: the type condition. No test has a schedule of a type that does not wait fire in a paused queue.

No failing test on SQLite, and not tried on the servers:
- `corlith-auth/src/user.rs` `end_sessions`: deleting the confirm-address link. The link is void by its epoch, but the row with the address then stays until it is pruned.
- `corlith-auth/src/address.rs`: the `Some(_) => invalid_token()` branch for an address somebody holds (PostgreSQL, MySQL and MariaDB too), and the `status = pending` condition of the delete. Both are redundant with the unique key and the transaction. The mapping of the unique violation fails a test on MySQL only.
- `governance/address.rs`: `own`'s `is_active`; `confirm`'s `own_account` under the lock; `void_enrolment_codes` after a change.
- `kernel/mail.rs`: `!self.addresses` in the job and `!self.configured` in `request_address`. The page's own check has a test.
- `governance/operations.rs`: the `NEVER_PAUSED` check, the "no such queue" check, the "nothing waits" check, and `resume_queue`'s step-up. `crates/corlith-cli/tests/jobs_cli.rs` may cover the first three; I did not build it.

Guards that do have a failing test:
- Auth: the link's account, active state and epoch; the request's active state and epoch; the "in use" notice; ending credentials on a change; the request limit; single use; and what the page shows waiting (epoch and expiry).
- Kernel: session-only, unnarrowed, and the step-up of `ask_to_change`.
- Admin: already confirmed; telling the old address; erasure; no page without mail; no-store; the session for using a link; step-up and permission for pausing; the permission of the job page; the key left off the job page.
- Jobs: not believing a pause row for a never-paused queue (three places); the schedule's hold; the shared queues kept out of the modules' claim; redaction at reading; attempts going with the job (rewrite, purge, prune).
- Paths: the promised path, and no redirect to itself.

### BW8 — Info
- **Backups drop pauses.** `job_queues` is `Unneeded` in `crates/corlith-backup/src/tables.rs:286`, so a restore forgets which queues were paused. A queue paused to stop a plugin runs again after a restore. Read only.
- **A pause is per process registry.** What waits is the set of types this process registered as waiting (`queue.rs` `held_types`). During a rolling deploy two versions can disagree. Read only.
- **Cost with many jobs** (measured, 200,000 pending rows, half of them one package's in the shared queue):

  | Database | Migration 0002 | Claim in the shared queue | `enter_producers` |
  |---|---|---|---|
  | PostgreSQL | 171 ms | 31-40 ms | 14-23 ms |
  | MySQL | 172 ms | 97-185 ms | 1-14 ms |
  | MariaDB | 202 ms | 9-113 ms | 1-15 ms |
  | SQLite | 327 ms | 2-43 ms | 40 ms |

  `enter_producers` runs at every recovery tick. On SQLite the claim holds the write lock for its whole length. The default quota of 1000 unfinished jobs per package keeps real figures far below these. The migration builds its index without `CONCURRENTLY` on PostgreSQL, so writes to `jobs` wait for it.
- **Accounts without a password** cannot change their address, because the step-up needs one. Read only.
- **The waiting entry of another account** disappears when the address's owner is erased (`forget_awaited_addresses` matches by address), so the asker can infer an erasure. Read only.

## What I tried that held

**Addresses**
- Takeover: a link works only for its account, in a session, at the same epoch, once. Another account, another kind of link, an agent, an API token and a narrowed actor are all refused.
- A link is dead after a password change, an administrator's change, ended sessions, blocking and unblocking, deletion, erasure, and expiry.
- A taken address and a free one give the same answer, the same rows, the same page and the same audit record. The owner is told with no token. The synchronous part looks nothing up about the target address.
- The dedupe key is per account and epoch, so one account's request never hides another's.
- Of two accounts, exactly one gets the address, on all four databases. An unconfirmed sign-up is deleted and its own link then fails.
- Erasure takes the waiting address and the queued request, found by the account's address or the new one.
- Backups remake `user_tokens` and empty `jobs` and `job_attempts`.
- The auth-level races I did not chase further, because every writer here goes through the governance lock.

**Jobs**
- A package with many jobs delays no other; two workers run each job once (existing tests pass on all four databases).
- Pauses hold only waiting types, in every process. `mail`, `mail_resets` and `notifications` cannot be paused, and a stored row saying otherwise is not believed.
- A paused schedule leaves one job behind, not one per missed tick.
- Attempts go with their job on purge, prune and rewrite.
- The waiting types are images, the search rebuild, address regeneration, the scheduled backup and plugins' jobs. I found nothing among them that security or the law needs.
- A plugin gains nothing by its name (the turn rotates through sorted names from the last one) or by its number of jobs beyond the leftover places of a claim.

**The rest**
- Imports: the promised-path guard and the no-self-redirect guard each have a failing test. Planned addresses are in their checked spelling, and a file's own address is not counted against it.
- Inertia 3.12.0: I read the published package. Its head manager unescapes the title, calls the callback, then escapes it, on the server and in the browser alike, so `pageTitle` returning plain text is right and the old escaping would now show entities. All four pages use `<Head title=…>`. One cosmetic effect: a title that literally contains `&lt;` is shown as `<`.
- `for_page` / `named`: the version header only chooses between the two admin catalogues on admin pages. The public scope never gets an admin catalogue, and only a current hash is cached.
- `told.rs`: read, nothing found.

## Not looked at
- Frontend tests and the browser tests were not run; node_modules here still has Inertia 3.11.
- CLI tests (`jobs_cli`, `content_files`, `personal_tables`, `tools`), the kernel lib source tests and `cargo xtask bench` were not built or run. No clippy or fmt.
- Whether erasure scrubs the addresses in `user.address` audit records.
- The mail admission buckets beyond reading them; `site down` against pauses (I found no link between them); plugin host calls; the i18n catalogues; docs.
- I did not write a test for an API token opening `GET /account/address`. By reading, it shows the account's address and the one that waits to any principal with a user.
- The guard switches on MariaDB stopped after the four recovery and turn guards.

## Files a person should read before a release
- `crates/corlith-auth/src/address.rs` — the whole security of the address change is `usable` and `confirm_address`; the limit at 109-112 is BW1.
- `crates/corlith-kernel/src/governance/address.rs` — who may ask and confirm, and the order of step-up and epoch.
- `crates/corlith-jobs/src/queue.rs`, `recover_expired` and `recover` — rewritten job by job; three of its conditions have no test, and BW2 lives here.
- `crates/corlith-jobs/src/claim.rs` — new claim logic on four databases, with the turn's compare-and-swap untested and BW3.
- `crates/corlith-jobs/src/admin.rs`, `cancel` — its two-step answer is wrong under recovery (BW2).
- `crates/corlith-jobs/src/redact.rs` — the "no mail addresses" claim for `job_attempts` rests on it (BW4).
- `crates/corlith-jobs/src/pause.rs` with `crates/corlith-kernel/src/jobs.rs` (`NEVER_PAUSED`) and every `WAITS_WHILE_PAUSED` — the list of what may wait is a legal and security decision.
- `crates/corlith-mail/src/notifier.rs`, `request_key` and `run` — the dedupe keys, and what a retry after a failed delivery does to the per-address budget.

## Part 2: the fixes, looked at by another reviewer, who ran the attacks again

All eight findings are closed as far as I ran them, with BW7 only partly re-checked and BW8 only read. The BW4 fix opened one new Medium problem (BW11), and I found four Low ones, one of which is not new.

Nothing was fixed, committed or pushed. The worktree is clean at 8e15e3fd, and my target directory (`target/agents/review82b`) and scratch directory are deleted. My temporary tests went with them, so the steps below are what reproduces each finding.

## Verdict per finding

| | Verdict | How checked |
|---|---|---|
| BW1 | closed | Original auth test and original end-to-end test pass on all four databases |
| BW2 | closed | Original 200-round test on all four: lost 0, finished-but-waits 0, ran 0 |
| BW3 | closed | Original test passes on all four |
| BW4 | closed, but the fix opened BW11 | Original unit test: only the excepted "mailbox ann.lee of example.com" stays readable |
| BW5 | closed | Original test passes on all four; the stored key is in neither `/admin/jobs` nor the job's page |
| BW6 | closed for brackets; see BW13 | The review's nine labels all come out with `(trap)` |
| BW7 | closed for jobs and auth guards | Each guard switched off by itself kills a test (list below) |
| BW8 | read only | `job_queues` is `Copied` in `crates/corlith-backup/src/tables.rs`; CLI backup test not built |

As a check on my own tests, I ran the BW2 and BW3 originals against the jobs sources of 3d2c1b25. They fail there: BW2 lost 142 on SQLite and 196 on PostgreSQL, and BW3 fails on both.

## New findings

### BW11 — Medium — a plugin can make the redaction of one failed job cost seconds of CPU and gigabytes of memory (opened by the BW4 fix)
- **Where:** `crates/corlith-jobs/src/redact.rs:37-56` (`bound_error`), called at `queue.rs:1353`. Also `redact.rs:95-102`, where `addresses` builds a 24-byte `Letter` per character of the whole text.
- **Cause:** the length is not bounded before the work. Every payload string (up to 512, not deduplicated) is searched in the whole original message and every match is kept as a range. The old code replaced one string after another, so later ones found nothing.
- **Reach:** a plugin with the `jobs` capability chooses both payload and error text. I found no cap on the error text in `runtime/mod.rs` `call_job` and did not trace one further; the plugin payload limit is 1 MiB.
- **Ran:** unit test in `redact.rs`, debug build, payload `["aaaa"; 512]` (3.6 KB), error `"a".repeat(n)`:

  | Error length | Fixed code | Ranges held | Code before the fix |
  |---|---|---|---|
  | 64 KiB | 2.3 s | 134 MB | 40 ms |
  | 256 KiB | 10.6 s | 537 MB | 157 ms |
  | 1 MiB | 48 s | 2.1 GB | 0.9 s |

- **Without a payload** the cost is linear, about 0.1 s per MB up to 8 MB, for every hostile piece I tried.
- **No panic** in 60,000 generated inputs: broken `%`, `&#`, `\u` and `\x` escapes, lone surrogates such as `&#xD800;` and `\uD83D`, values out of range, multi-byte characters, and every prefix cut.
- **Fix:** cut the message to a fixed multiple of `MAX_ERROR_CHARS` before any search, dropping the last unfinished run so no address is cut at its `@`. Deduplicate the payload strings and cap or merge the ranges as they are found.

### BW10 — Low — a request that is tried again is counted again, then dropped silently as "succeeded"
- **Where:** `crates/corlith-mail/src/notifier.rs:544-609` (`run` releases the effect at 583 and 603, and the next attempt runs the flow again); the count is charged at `crates/corlith-auth/src/address.rs:119-123`.
- **Steps:** an account asks once for a link to its own address; the mail server answers with a transient error three times (`MemoryTransport::fail_next`).
- **Result:** the fourth attempt is throttled inside the flow. The job ends `succeeded` at attempt 4 with nothing sent. She asks again, is answered `Accepted`, and gets nothing for the hour.
- **Ran:** all four databases, same result.
- **Not new:** the old per-address count behaved the same. For a change of address each retry now also charges the address-wide count.
- **Fix:** charge the limits once per request, not per attempt, or forget the charge when the effect is released. A request the flow throttles should not read as a success.

### BW9 — Low — one inbox gets 20 messages an hour from address changes, not 6
- **Where:** `crates/corlith-auth/src/address.rs:180-196`. `ADDRESS_ASKED` is keyed by the folded address, so `victim+a@` and `victim+b@` count apart. The claim of 6 is in `account.rs:87-93`, ARCHITECTURE ("The last bounds what one inbox gets") and the review's status.
- **Steps:** six accounts each ask six times for `victim+<tag>@example.com` in mixed letter case, with default settings.
- **Result:** 36 requests accepted and 20 messages delivered to the one mailbox. The real bound is the mailer's `per_recipient_per_hour` (20, per class). At the auth level alone, 30 of 30 were let through.
- **Ran:** all four databases.
- **Consequence for the "decided" case:** accounts need not name the exact address to delay somebody's change; tags of the same mailbox fill its delivery budget. One account alone still cannot (6 of 20).
- **Fix:** key `ADDRESS_ASKED` by the canonical mailbox (`Mailbox::canonical`), or correct the documents to the real figure.

### BW13 — Low — names that pass `is_plain` and still read like another page
- **Where:** `crates/corlith-kernel/src/menu.rs:78-136` and `:354-358`; `crates/corlith-i18n/src/lib.rs:392` (`letters`).
- **Ran:** an integration test with `MenuRegistry::grouped`, own entries "Roles", "Jobs", "Files" and another plugin's page "Forms". 40 of the names I tried are shown as written with no id. The kinds:
  - **Latin look-alikes that `letters` does not fold:** `Forrns`, `RoIes` (capital i), `Ro1es`, `FiIes`, `Fórms`, `Fọrms`, `Forṃs`.
  - **Digits of other scripts**, which count as neither Latin nor foreign: `F०rms` (U+0966), `F൦rms`, `F٥rms`, `Ro١es`, and `Forms ١other١`, which reads as `|other|`.
  - **Latin letters drawn like brackets, bars and quotes:** `Forms ʗotherƆ`, `Forms CotherƆ`, `Forms ʃotherʅ`, `Forms ꞌotherꞌ` (saltillo), `Forms ɭotherɭ`, `Forms IotherI`.
  - **An all-Cyrillic `Јоьѕ`** for "Jobs", because `ь` is not in the fold table.
  - **Another id beside the name without brackets:** `Forms – forms`, `Forms, other`.
- **Held:** mixed scripts, the fold-table homoglyphs (`Fοrms`, `Rоlеѕ`, `J0bs`), full-width forms, trailing punctuation and spaces, Cherokee and Canadian syllabics.
- **Fix:** always show the id beside a plugin's page, as the first review suggested. Short of that: allow only ASCII digits, refuse the IPA and Latin Extended-D blocks in `is_latin`, and compare names by a confusable skeleton (`I`/`l`/`1`, `rn`/`m`, stripped marks).

### BW12 — Low — two claims deadlock on MariaDB, and `run-due` ends with the error (not new)
- **Where:** `crates/corlith-jobs/src/queue.rs:835-857` (`claim` is not inside `insist`) and the `UPDATE` at `:877-893`; `due.rs:43` passes the error on.
- **Steps:** a stress test with 240 jobs over the modules' queues and two shared ones. Running at once: one enqueuer, five runners (two over all queues), a worker that abandons its claims, recovery with the clock advancing, and a canceller.
- **Result:** in 5 of 6 runs on MariaDB, 1 to 4 claims failed with error 1213. `SHOW ENGINE INNODB STATUS` shows two transactions both in the claim's `UPDATE jobs … WHERE id IN (?) AND state = ?`, each waiting for a record of `jobs_claim_idx` the other holds. None in 6 runs each on MySQL and PostgreSQL.
- **Effect:** no job is lost, since the transaction rolls back. Workers log and try again (`worker.rs:296`); `corlith jobs run-due` stops with a storage error.
- **Not new:** the code of 3d2c1b25 does the same on MariaDB, and twice in one run on MySQL.
- **Fix:** run `try_claim` inside `insist`, and drop `AND state = ?` from the update of rows the claim has already locked.

### Info
- **BW14, spellings and readability** (`redact.rs:124-126`, `:195-265`).
  - Still readable: `ann{at}example.com`, `ann<at>…`, `ann _at_ …`, `ann at example.com`, `ann(a)…`, `ann [ at ] …`, `ann%u0040…`, `ann\U00000040…`, `ann\100…`, and a quoted-printable soft break.
  - Local part stays for valid but rare addresses: `{ann}@example.com`, `ann|lee@…`, `ann.lee(comment)@…`.
  - Ordinary text blotted out: `plugin shop@1.4.2 failed` becomes `plugin [redacted] failed`; `see (at) main.rs` becomes `[redacted]`; `size=40kb.total`; any path with `%40`; `C:\build\x40\out`; `retry 3 @ 10ms`.
  - A connection URL loses its password and keeps its user, which is the right way round.
- **BW15, `JobInfo` still serializes `unique_key`** (`crates/corlith-jobs/src/admin.rs:69`). Only `row()` in `crates/corlith-admin/src/jobs.rs` takes it out; a `#[serde(skip)]` would hold for the next caller too. Tools and hooks do not carry it (read).
- **Password reset and sign-up now depend on the listings key** (`crates/corlith-kernel/src/mail.rs:305-318`): an unreadable `listings/continuation_key` now fails them with a configuration error. Read only.
- **No site-wide ceiling on account address requests** (`delivery.rs:394-425`): 20 per class and hour per account, bounded otherwise only by the producer's 100,000 waiting jobs. I found no realistic way to fill that, as the jobs finish at once. Read only.
- **"A class nobody else causes mail of"** is not quite so: `ask_to_change` compares `address == user.email` exactly (`governance/address.rs:72`), so a confirmed account that asks for its own address in other letter case causes `OwnAddress` mail, to itself only, 3 an hour. Harmless.

## What I tried that held

**BW1**
- **Other accounts and visitors:** five accounts asking for her address in every spelling (case, `+tag`, full-width, spaces), and four accounts plus visitors' sign-ups and resets for it, end to end. She gets her link three times running, on all four databases.
- **Answer and time:** status and redirect are identical for her address and a free one. Mean time was 8.4 against 8.6 ms on SQLite and 27 to 40 ms on the servers, with no consistent difference.
- **Concurrent requests:** 12 at once for her own address and 16 at once for one new address never pass 3 and 6; on the servers all are refused instead, which errs on the safe side. Refused requests leave no rows. Forty at once from one account: exactly 20 admitted and 20 jobs.
- **Budgets and dedupe (read):** the per-recipient and per-class budgets of `OwnAddress` cannot be reached by another account, and the dedupe key is per account and epoch.

**BW2 and BW3**
- **Stress test, fixed code:** 6 runs on each database. No job left pending or running, none lost at enqueue, and no acknowledged cancellation broken: none ran after `Cancelled`, and at most the current attempt after `Requested`. The same test against the old code shows 7 to 11 broken per run.
- **Exactly once:** six claimers at once (three over all queues) ran 200 jobs exactly once each, with no errors, on all four.
- **Held and flagged jobs:** a paused shared queue whose turn it is does not hold the modules, and `run_due` ends. 65 waiting jobs carrying an old flag are all ended by one `run_due`, in 0.1 to 0.4 s.
- **The `*` row (mostly read):** `check_queue` refuses the name, `queue_names` and `paused()` do not list it, and `pause_in("*")` fails (run).

**BW7, guards switched off one at a time**
- **Jobs, on SQLite:** recovery's token, state, lease and flag conditions; the put-back flag; the claim ending flagged jobs; the turn's compare-and-swap; `lock`'s state and due conditions; the shared turn; the held type; stored redaction. Each kills a test.
- **Cancel's row lock:** kills a test on PostgreSQL, MySQL and MariaDB. Not on SQLite, by design.
- **Auth:** the link deletion in `end_sessions`, the pending-only delete, the unique-key mapping, the own-address limit, the link limit, the link's account, active and epoch checks, and forgetting refused rows. Each kills a test on SQLite; the delete and the mapping also on the three servers.

## Not looked at
- **Not built or run:** the kernel lib tests, so the unit test `attack_a_plugin_does_not_pass_for_another_by_any_brackets` was not run (its labels went through `grouped` in my own test). Also the CLI tests (`backup`, `personal_tables`, `jobs_cli`), `corlith-backup`, frontend and browser tests, clippy, fmt and `xtask bench`.
- **BW7 guards in kernel and admin:** `is_active` in `own`, the enrolment codes, both checks in `mail.rs`, and those in `governance/operations.rs` were not switched off. Their tests pass (kernel `address` 4, admin `address` 12, admin `operations` 9, on all four databases).
- **Jobs:** no test with a real `Worker` and heartbeats, none with `purge`, `prune` or `forget_producer` in the stress run, and no pause or resume at the same moment as claims.
- **Plugins and mail servers:** whether a plugin's error text has a cap below its memory limit; what lettre lets an SMTP reply grow to.
- **Timing:** only measured coarsely, through the in-process test client.
- **No release-build timings:** all figures are from debug builds.
- **Left out as instructed:** real Docker, real models, overloading a site.

## Read first
- `crates/corlith-jobs/src/redact.rs`, `bound_error` — BW11.
- `crates/corlith-mail/src/notifier.rs`, `run` — BW10.
- `crates/corlith-auth/src/address.rs`, `address_limits` — BW9.
- `crates/corlith-jobs/src/queue.rs`, `claim` and `try_claim` — BW12.
- `crates/corlith-kernel/src/menu.rs`, `is_plain` — BW13.

## Status of the findings

Fixed before the batch was published. What is left of BW8 is in the open items of docs/ROADMAP.md.

- **BW1**, fixed: an account's requests for the address it has are counted by the account alone, on the way in, in the flow, when mail goes out and when the link is tried. A change of address counts by account and address, by account, and by address, where 6 an hour is the most one inbox gets from all accounts together. That several accounts together can delay somebody's change is decided and written down (ARCHITECTURE, "An account's own address"). Tests: auth `address.rs` `attack_nobody_keeps_an_account_from_confirming_its_own_address`, `requests_are_limited_by_account_and_by_address`, `attempts_at_a_link_are_limited`; mail `addresses.rs`; admin `address.rs` `attack_another_account_keeps_nobody_from_confirming_nor_from_a_reset`.
- **BW2**, fixed: the flag is in the `WHERE` of every transition of a running job but success (recovery, a failed attempt, a deferral, an unknown type, a release), a claim ends a waiting job that has it, and `cancel` locks the row before it answers. `src/queue_tests.rs`: `a_job_cancelled_after_a_recovery_read_it_is_cancelled`, `a_cancelled_job_is_not_put_back`, `a_waiting_job_with_the_flag_is_ended_by_the_claim`; `tests/review82.rs`: `a_cancellation_asked_while_leases_are_recovered_is_not_lost`, `a_job_put_back_while_it_is_cancelled_is_not_called_finished`.
- **BW3**, fixed: only `corlith jobs run-due` claims over all queues. After three jobs of the modules it takes one of a shared queue, counted in the database. `tests/review82.rs`: `a_package_has_its_turn_though_the_modules_always_have_work`, `packages_do_not_outrank_the_modules`.
- **BW4**, fixed but for "mailbox ann.lee of example.com", which nothing tells from "status of example.com": the documents promise addresses in the usual spellings. `src/redact.rs`: `addresses_are_taken_out_in_the_usual_spellings`, `addresses_are_taken_out_before_the_text_is_cut`, `hostile_text_has_a_bound` and the property `no_address_is_left_whatever_stands_beside_it`; `tests/review82.rs`: `what_is_stored_of_a_failure_names_no_address`.
- **BW5**, fixed: the list leaves the unique key out like the page of one job, and the keys of account requests are digests under a key of the site's. Tests: admin `address.rs` `the_jobs_pages_show_no_key_of_a_request`; kernel `address.rs` `requests_are_told_apart_under_the_sites_key`.
- **BW6**, fixed: first by a rule of what plain words are, which BW13 got round; now see there. What is not seen or turns the text is shown by its code. Test: kernel `menu.rs` `attack_a_plugin_does_not_pass_for_another_by_any_brackets`.
- **BW7**, jobs and `governance/operations.rs`: each named guard has a test that fails without it. `src/queue_tests.rs`: `a_recovery_leaves_…` (token, state, lease), `a_turn_that_moved_since_is_left`, `a_claim_locks_only_what_is_due_and_waits_still`; `tests/review82.rs`: `what_is_stored_of_a_failure_names_no_address`, `a_schedule_of_what_must_not_wait_fires_in_a_paused_queue`; `crates/corlith-admin/tests/operations.rs`: `only_a_queue_where_something_may_wait_is_paused`. The second redaction in `attempts.rs` was redundant once every error is redacted in one place, and is gone.
- **BW7, addresses**, fixed: tests for `end_sessions` (auth `a_link_ends_with_what_it_is_bound_to`), for the condition on the sign-up that is deleted and the unique key (auth `a_link_to_an_address_taken_since_takes_nothing_from_who_has_it`; the redundant branch is gone), for `is_active` in `own` (kernel `only_the_account_itself_in_a_session_does_any_of_it`), for the enrolment codes (admin `the_new_address_counts_once_its_link_is_used`) and for both checks in `mail.rs` (kernel `without_mail_nothing_is_asked_or_carried_out`). `own_account` under the lock is redundant, and its comment says why it stays.
- **BW8**, pauses: a full backup kept them already (only tables marked `Anew` are left out); a copy without personal data did not, and does now. `crates/corlith-cli/tests/backup.rs`: `a_sanitised_copy_has_no_personal_data`. The rest stays in docs/ROADMAP.md.
- **Not looked at, now looked at** (addresses): an erasure leaves `user.address` in the audit log as it leaves `user.update` (admin `an_erasure_leaves_both_kinds_of_change_in_the_audit_log`); a token reads nothing at `GET /account/address` (admin `a_token_does_not_read_what_waits`, kernel `only_the_account_itself_in_a_session_does_any_of_it`).
- **BW9**, fixed: the limit of an address counts by mailbox (`corlith_core::mailbox_key`). Test: auth `address.rs` `requests_are_limited_by_account_and_by_address`.
- **BW10**, fixed: a request counts once, waits three hours for the mail server and brings one link that works; what is throttled or outdated ends as cancelled. Tests: `crates/corlith-mail/tests/outages.rs`.
- **BW11**, fixed: 32 KiB of an error are read, each payload string is searched for once, and an address or payload string that the cut goes through is taken out whole. Test: `src/redact.rs` `a_long_error_costs_no_more_than_what_is_read_of_it`.
- **BW12**, fixed: a claim that the storage gave up is made again. Test: `crates/corlith-jobs/src/queue_tests.rs` `a_claim_the_storage_gave_up_is_made_again`.
- **BW13**, fixed: the id stands beside every plugin's name but one that says just the id. Tests: kernel `menu.rs` `attack_a_plugin_does_not_pass_for_another_by_any_brackets`, admin `plugin_menu.rs`.
- **BW14**, accepted: in docs/ROADMAP.md.
- **BW15**, fixed: `JobInfo` is never written out with its unique key. Test: admin `address.rs` `the_jobs_pages_show_no_key_of_a_request`.

BW9 to BW15 were fixed after both reviewers were done; no independent reviewer has read those fixes.
