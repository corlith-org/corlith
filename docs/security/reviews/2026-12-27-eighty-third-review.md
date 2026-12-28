# Eighty-third review: account mail that waits out an outage, form limits, sheets and zones of public pages, themes on the pages that take a password, mail in the site's look, the choice about update mail (2026-12-27)

Attacks were run, on all four databases wherever storage is involved.

Nobody gets somebody else's link, more mail than an inbox's allowance, another visitor's zones, or a design's sheet on a page that takes a password, in anything I ran. I found one Medium problem and four Low ones; none is Critical or High. The fixes of BW9, BW11, BW12 and BW15 hold; BW10's is the new part 1 and leaves BX1 and BX2; BW13's fix leaves BX4.

No product code is changed. My exploit tests are committed on `worktree-agent-a010ce53ba2788552` as `175f6c1c` (author and sign-off Aaron Simpson, no other trailers), on top of `next` at `b92d6d9a`. The worktree is clean. `target/agents/review83` and my scratch directory are deleted. Nothing was pushed.

## Scope

`git diff b348574f next`, plus the fixes of BW9 to BW15 of the eighty-second review, which no independent reviewer had read.

## How I ran things

- **Databases:** SQLite, PostgreSQL (54329), MySQL (33069) and MariaDB (33079), the servers that were already running.
- **My tests:** 30, in five files, each named `tests/review83.rs`, in `corlith-mail` (15), `corlith-auth` (2), `corlith-jobs` (4), `corlith-admin` (7) and `corlith-theme` (2). Six fail on purpose (BX1 to BX4) until those are fixed, so the branch is red by design.
- **Final runs:** every figure below is from binaries rebuilt on the unmodified source after the mutation switches were reverted.
- **Mutations (rule 11):** 30 guards made switchable by an environment variable, built once, each switched off alone. The mail, auth and jobs suites and the listed admin and kernel tests were run against each, on SQLite; the BW12 one also on MariaDB, MySQL and PostgreSQL.
- **Binaries built:** all tests of `corlith-mail`, `corlith-auth` and `corlith-jobs` (with their lib tests); `corlith-theme`; admin `form_limits`, `error_pieces`, `page_styles`, `accounts`, `themes`, `thirteenth_review`, `address`, `plugin_menu`, `review83`; kernel `mail` and `address`.
- **The batch's own tests** pass on all four databases:
  - mail `outages` (17), auth `address` (12) and `self_service` (20), jobs lib (44) and `review82` (6);
  - admin `error_pieces` (3), `form_limits` (3), `page_styles` (2), `accounts` (14);
  - admin `address` (12), kernel `mail` (12) and kernel `address` (5) on SQLite and PostgreSQL only: I stopped the server round before it reached MySQL and MariaDB with them.
- **Full suites:** all of mail, auth and jobs pass on SQLite. On PostgreSQL the mail and auth suites showed no failure and I stopped the jobs suite to save time. The full suites were not run on MySQL and MariaDB.

## Findings

### BX1 — Low — an attempt at a request that is stopped half-way makes the job read "succeeded" with nothing sent
- **Where:** `crates/corlith-mail/src/notifier.rs:633-637`. An attempt that finds `ACCOUNT_EFFECT` claimed returns `Ok(())`.
- **Cause:** the claim is given back only by an attempt that returns. One that is stopped keeps it: by the attempt's time limit, by a worker told to stop (a restart or deploy), or by a lost lease. The next attempt then takes the request for carried out.
- **Result:** the mail server takes the connection and says nothing; the attempt is stopped. When the server is back, the job is `succeeded` after 2 attempts, 0 messages were sent, and the person was told "Accepted". This is what BW10 was to remove ("an outage costs a person nothing but the time"; a request not carried out "does not read as done").
- **When it happens:**
  - a restart while a message is under way. With a silent server each attempt is under way for up to `mail.timeout_secs` (60 s by default), 18 times in three hours;
  - on every sign-up and address request when `mail.timeout_secs` reaches about half of `jobs.timeout_secs` (300 s by default), because from the second attempt on `reach` and `send` each wait that long. Neither setting has an upper bound in `settings.rs`.
- **Ran:** the time-limit path, with an attempt limit of 1 s and a server that never answers; fails on all four databases. The restart and lost-lease paths are traced only (`queue.rs` 1125-1131 and 1345-1350 leave `job_effects` alone).
- **Not new in kind:** the claim is older than this batch. The batch makes a request live through up to 18 attempts and says it is never lost silently.
- **Fix:** do not answer success for a claim this attempt does not hold. Write `waiting` before the send, and let a later attempt that finds a claim whose holder is gone count it as one cut-off send (`cut_off + 1`), take the claim over and go on while below `MOST_CUT_OFF`; after that end dead with "may have sent". At the least, end such a job as `Dropped` with a reason, not as succeeded.

```rust
// crates/corlith-mail/tests/review83.rs
#[corlith_db::test]
async fn bx1_an_attempt_stopped_half_way_does_not_read_as_done(db: Db) {
    let config = JobsConfig { timeout: Duration::from_secs(1), ..JobsConfig::default() };
    let site = site_with(db, common::config(), config, "Example").await;
    site.user("ann").await;
    site.server.silent.store(true, Ordering::SeqCst);      // takes the message, never answers
    site.asks_for_a_reset("ann@example.com").await;
    site.runner.run_due().await.expect("runs");
    assert_eq!(site.only_job().await.state, JobState::Pending);
    site.server.silent.store(false, Ordering::SeqCst);     // the server is back
    site.pass(MINUTE * 240).await;
    let (job, sent) = (site.only_job().await, site.sent().len());
    assert!(sent == 1 || job.state != JobState::Succeeded, ...);
    // fails: 0 messages, and the job is succeeded after 2 attempts: None
}
```

### BX2 — Low — a request made after a change joins the one that waits from before it, and is dropped with it
- **Where:**
  - `notifier.rs:584-587` and `:835-845`: the unique key is the kind and the address, or account, epoch and address.
  - `crates/corlith-auth/src/account.rs:707` and `:362`: "not as it was" ends the request.
  - `crates/corlith-auth/src/address.rs:124`: `waits_for`.
- **Cause:** while a request waits, asking again returns the waiting job. That job still carries what it found at its first attempt, so at its next attempt (up to 15 minutes later) it ends as outdated. The later request, made after the change, ends with it. The person was answered "Accepted".
- **Face 1, a reset:** Ann's reset waits in an outage. An administrator sets a new password for her. She does not know it and asks for a reset again. Result: 0 messages, one job `cancelled ("what was asked for changed while the message waited; nothing was sent")`.
- **Face 2, an address:** Ann asks for `first@`, half an hour into the outage for `second@`, then for `first@` again. Result: the link goes to `second@`, not to the address she asked for last. Jobs: `succeeded`, `cancelled`.
- **Ran:** both fail on all four databases.
- **Why the address test of the batch does not show it:** `an_address_that_waits_gives_way_to_a_later_one` asks twice, never a third time.
- **Fix:** let the waiting job know it was asked again. For example, have a deduplicated enqueue mark the job, and have a marked job that finds itself outdated begin anew as a fresh, counted request. Or give up the unique key once a request waits, so a later ask is its own job; the flow's limit of 3 an hour per address bounds that.

```rust
#[corlith_db::test]
async fn bx2_a_reset_asked_for_after_the_change_is_not_dropped_with_the_one_before(db: Db) {
    let site = site(db).await;
    let ann = site.user("ann").await;
    site.server.refuse.store(100_000, Ordering::SeqCst);
    site.asks_for_a_reset("ann@example.com").await;
    site.pass(MINUTE * 30).await;
    site.users.set_password(&witness, ann.id, "a quite different phrase").await.expect("changed");
    site.asks_for_a_reset("ann@example.com").await;          // after the change
    site.server.refuse.store(0, Ordering::SeqCst);
    site.pass(MINUTE * 240).await;
    assert_eq!(site.sent_to("ann@example.com"), 1, "jobs: {states:?}");
    // fails: left 0, jobs: ["cancelled (Some(\"what was asked for changed while the message waited; nothing was sent\"))"]
}
// bx2_the_address_asked_for_last_gets_the_link: fails with left (0, 1), right (1, 0)
```

### BX3 — Medium — whoever types an address first decides whether its owner "asked for update mail"
- **Where:** `crates/corlith-auth/src/account.rs:385` stores the choice only when the pending account is made; `:370` gives an existing pending account a fresh link and leaves the choice.
- **Steps:** anybody posts `{ "email": "victim@example.com", "updates_opt_in": true }` to `/register`. Later the owner of the address signs up with the box empty, gets the link and confirms.
- **Result:** the active account has `updates_opt_in = true`. The person who confirmed never ticked the box. No session, no account and no knowledge of the victim is needed, only an address that has no account yet.
- **The tests assert it:** `crates/corlith-admin/tests/accounts.rs:486` ("a later register request does not change the stored choice") and `crates/corlith-auth/tests/self_service.rs:95`.
- **Why Medium:** the stored value is a record of consent and it is false. Nothing sends on it yet (`account.rs` says so), so nobody receives mail today. The day something does, it mails people who did not ask.
- **Ran:** fails at auth level and through the pages (`/register`, `/register`, `/verify`), on all four databases.
- **Beside it, read only:**
  - nothing lets an account see or withdraw the choice;
  - neither when nor to which wording it was given is stored;
  - the personal data export (`plugin_personal.rs`) names nothing of the account row, so not this either;
  - a copy without personal data keeps the column (`backup/src/tables.rs:154`), which is right for a flag;
  - one box covers "product updates and security updates".
- **What held:** the answer to `/register` is the same with and without the box, and for an address that has an account (the choice is stored only for a new pending one). An older queued sign-up reads as off.
- **Fix:** ask on the page the link leads to, with the username and the password, so that the holder of the link decides. Store when and to what it was given, and give the account a way to see and change it.

```rust
// crates/corlith-auth/tests/review83.rs
let stranger = SignUp::new("victim@example.com").updates_opt_in(true);
h.users.request_registration(stranger, IP).await.expect("requests");
let owner = SignUp::new("Victim@example.com").updates_opt_in(false);
h.users.request_registration(owner, None).await.expect("requests");
let token = h.notifier.token_for("victim@example.com", TokenPurpose::VerifyEmail).expect("a link");
let account = h.users.verify_email(&witness, token.expose(), "victim", PASSWORD).await.expect("confirms");
assert!(!h.users.updates_opt_in(account.id).await.expect("reads"));
// fails: the account is recorded as having asked for update mail
```

### BX4 — Low — a plugin whose id is another's but for an underscore is shown under the other's id (BW13's fix)
- **Where:** `crates/corlith-kernel/src/menu.rs:70-78` (`is_its_id` drops spaces, `-` and `_` from both sides) and `:289-299` (`like_another` compares page names only, never another plugin's id).
- **Result:** the fix shows the id beside every name "but one that says just the id". A name without an id therefore reads as the id. These are shown without one:
  - plugin `forms_` as "Forms", beside "Contact (forms)";
  - plugin `f_orms` as "forms";
  - plugin `webforms` as "Web forms", beside "Entries (web_forms)";
  - plugin `web_forms` as "WEBFORMS".
- **Ran:** a test over `MenuRegistry::grouped` (no database); fails with those four.
- **Reach:** the plugin has to be installed and enabled by an administrator who saw its real id then.
- **Fix:** show the name alone only when it is the id exactly, letter case and one space for one `_` aside, and when no other installed plugin's id is the same once underscores are dropped. Or always show the id.

### BX5 — Low — guards of the batch with no failing test (rules 4 and 11)
Each was switched off alone. No test of the batch fails; where noted, one of mine now does.
- `crates/corlith-mail/src/delivery.rs:790`: a send that was cut off is not given back to the inbox's allowance. Giving it back passes every test. Mine: `a_send_that_was_cut_off_stays_counted`.
- `crates/corlith-mail/src/limits.rs:249`: a refund is of the hour that was charged. Without the condition a third message goes out in an hour whose allowance is two. Mine: `a_refund_is_of_the_hour_that_was_charged`.
- `limits.rs:250`: `sent >= cost`. Nothing fails. I found no way to reach it while the line above holds, so it is redundant; say so in a comment or drop it.
- "A role changes the epoch", for a request that waits: the batch tests password, address, status and another account. Mine: `a_reset_that_waits_ends_with_a_change_of_roles` (it passes; it fails with either "ended" guard off).
- `crates/corlith-kernel/src/themes/mod.rs:796`: the document of an account page links no design's sheet. None of the admin tests I built fails without it. A kernel unit test names it (`stylesheets_reach_credential_pages_and_never_the_admin`); I did not build the kernel's unit tests. Mine: `the_document_of_an_account_page_links_no_design_whatever_the_page_says`.

### BX6 — Info
- **Which request found an account is seen by its state.** In an outage a reset for an account waits (`pending`, attempts, an error), and one for nobody's address is `succeeded` at once. The job pages show neither address nor account (run: list and page of each job, and `JobInfo` as written out), so a holder of `jobs.administer` learns it only for a request whose time they know. That now lasts three hours where it was seconds.
- **An inbox's allowance is one for each class of mail, not one together.** With `per_recipient_per_hour = 1`, a reset, a sign-up and another account's wish for the address brought 3 messages after an outage. The module text of `notifier.rs` ("The mailer's hourly allowance of a recipient bounds them together") is true within one class only.
- **Ending an account's sessions** ends a reset that waits and leaves a reset link that is already under way valid (run; `end_sessions` never voided reset links). Not new.
- **Quoted spellings** (`"victim"@example.com`, `"victim+a"@example.com`) pass the auth check and count as another mailbox there. The mailer refuses them as addresses (run), so they reach no inbox. I did not trace what such a job does in its 18 attempts.
- **Account mail has Corlith's own look on every site:** the dark header, the diamond and the orange of corlith.org are constants in `template.rs`. Nothing of a site's theme goes in, so no colour can inject anything; an operator of another site may not want it.
- **`#password` passes the stylesheet filter.** Attribute selectors on `value`, `name` and `type` are refused, but a field is reached by its id all the same. `css.rs` reads as if no field could be singled out.
- **A request asked for shortly before the three hours are up** joins a job that then dies; the person has to ask a third time. Read.
- **During a rolling deploy** an older worker ignores `waiting` and counts the request again. Read.

## The decision about themes on pages that take a password

This reverses D9 and is recorded as the owner's in docs/ROADMAP.md. What I measured for it:

**Reading what is typed, or sending anything off the site: nothing got through.** 57 hostile stylesheets, each compiled as a real package through `CompiledTheme::compile`, were all refused:
- value, name, type, `href` and `action` selectors, also escaped, in upper case and inside `:has()` and `:not()`;
- `@import`, `@font-face` with `unicode-range`, `@property`, `@namespace`, `@supports selector()`, `@container`, `@scope`, `@layer corlith-protect`, nesting;
- remote, protocol-relative, `data:`, query, fragment, `..` and root-path `url()`, an escaped `url`, `image-set`, `attr()`, `cursor`, `mask`, `filter`;
- `--corlith-…`, `!important` on outlines, and hiding in focus rules.

**Hiding, moving, covering and relabelling: all of it passes.** 15 sheets were accepted, each scoped to `.corlith-themed`, which the sign-in page now carries:
- `form{display:none}`, `input{opacity:0}`, `label{visibility:hidden}`;
- `label::after{content:"Password"}`;
- `form::before{content:"Sign-in has moved. Go to evil.example and sign in there."}`;
- reordering the fields under labels that stay;
- a transparent button over the whole page;
- `a{pointer-events:none}` on the way to a forgotten password;
- `#password{opacity:0}`;
- `#updates_opt_in + label::after{content:" and keep me signed in"}`;
- `input:not(:placeholder-shown){background-image:url(filled.png)}`, which fetches a file of the theme's own from the site.

`frontend/src/styles/app.css` protects the focus ring and the layers, nothing of the form.

**So the risk is deception, not theft:** a theme cannot take a password, but it can tell people to type it elsewhere, or get the username field to receive it.

**What makes it larger than "a signed and reviewed theme" (read):** `ThemeSpec::added_since` (`crates/corlith-theme/src/spec.rs:553`) makes an upgrade wait for review only when it adds a stylesheet, font, zone or option; "changed contents of files it already had do not". An upgrade of the theme in use can therefore restyle the sign-in form with no new review. Fonts I did not test; the ROADMAP names them.

**Recommendation for the owner:** keep the decision for the themes that come with Corlith. For any other theme, either keep account pages on the colours alone, or make a change to a stylesheet or font that an account page links wait for review; and add a short protected rule set for the account card (visible, in place, not covered).

## Verdicts on the fixes nobody had read

| | Verdict | How checked |
|---|---|---|
| BW9, mailbox key | closed | Tags, letter case and full-width forms are one key. Quoted spellings count apart in auth and are refused by the mailer. With the tag rule off, 7 tests fail. |
| BW10, a request counts once | closed for what it names; see BX1, BX2 | `outages.rs` passes on all four databases. With "count again", "keep" or either "ended" check off, 4 to 16 of its tests fail. |
| BW11, cost of bounding an error | closed | A 1 MiB error with 492 payload strings that all match (also in other letter case, for a sensitive job): the slowest round of two jobs took 0.17 to 0.48 s in a debug build on the four databases, and what is stored is at most 1000 characters. The old code took 48 s for one. |
| BW12, deadlocking claims | closed | Six processes running what is due while 180 jobs come in: no error and each job once, 3 runs on each server. With the retry off, 3 of 4 runs on MariaDB end with error 1213; none on MySQL or PostgreSQL. So the test shows the defect where it exists, which the batch's injected error could not. |
| BW13, plugin names | closed for what was reported; BX4 is left | |
| BW15, the unique key is not written out | closed | `JobInfo` as written out, alone and in a list, has neither the key nor a name put into it. With the attribute off, 3 tests fail. |
| `Dropped` | holds | A dropped sensitive job is `cancelled`, its reason has the address taken out in either letter case, its payload is gone, it cannot be tried again, and no hook payload names it (run, four databases). |
| `keep` | holds | Only the attempt that holds the lease writes; with that check off the crate's own test fails. Only `notifier.rs` calls it, and no plugin can return `Dropped`. |

## What I tried that held

**Account mail in an outage**
- **A link from before a change never works.** Password, roles, address and status delete every token of the account (`end_credentials`). Run for a reset link and an address link that were already under way while the password or the roles changed: both are dead when they arrive.
- **A request that waits ends** with a new password, another address, a blocked account, an address that became another account's (the batch's tests) and a change of roles (mine).
- **Counted once.** 1 row in `login_attempts` for a reset tried for two hours, 3 for an address (the batch's tests, all four databases).
- **Refunds give no more than the allowance.** Twelve messages to one inbox within fifty minutes with every other attempt refused: exactly 2 delivered with an allowance of 2, and 2 more in the next hour. A message charged in the last second of an hour and refused in the first of the next gives nothing back to the new hour. A refused multi-recipient message reaches nobody (read: lettre ends the transaction at the first refused recipient, and no pool is compiled in).
- **What is kept and shown.**
  - Payload: account and epoch while it waits, never a token, and it is erased when the job ends as cancelled or dead.
  - Job pages, tools and hooks: no payload.
  - Audit: one record for a request however often it is tried (with that check off, kernel `address` fails).
  - Logs: the kind only.
- **By hand.** A waiting request that is cancelled sends nothing when the server is back, keeps nothing and cannot be tried again; nor can one that died after three hours. The mail queues cannot be paused (read).
- **Failure classes of the SMTP library (read lettre 0.11.26 with the batch's scripted-server test).** Only a 4xx answer, a TLS or client error and a refused connection count as "certainly not sent"; everything else is "may have been sent" and is handed over at most three times.
- **Older queued payloads** read with the choice off and nothing waiting (the batch's unit test).

**Forms**
- **Who is read how far.** A visitor's large form: 0 of 2048 parts are read, and the answer is the redirect to sign-in. A visitor's 100 KiB to `/forgot-password`: answered on the form with "64 KB". An account with no permission at all: all 2 MiB are read and then refused; that is the open item already in docs/ROADMAP.md.
- **Other body readers.** I searched the three crates and `corlith-http` for other ways to read a body. Each has a bound of its own; the Inertia middleware's copy of old input is 64 KiB by declared length.
- **Legitimate forms.** I went through every handler that takes the small `Input`: none carries whole texts, lists or trees. The fields with large limits (items 256 KiB, working copies 1 MiB, plugin panels 512 KiB) all sit behind `LargeInput`.

**Public pages**
- **A design's sheet reaches no page that takes a password.** Sign-in, sign-up, forgotten password, the reset and confirmation pages with a live token, and `/account/address` signed in: each shows the designed piece in its zone, has no `page_styles` and links no `/design-styles/` sheet in the document. The address is in the embedded page data, since the piece carries it, and the client links sheets only through `wantedStyles`, which leaves account pages out (read). Every page that takes a password is an `Auth/*` component (`Site/Account` takes none).
- **Zones of error pages.** 640 requests from a visitor and a signed-in member, in both orders, over ten placements with nested prefixes, an exclusion, an exact path, roles and page kinds: each address got exactly what it matches, the member's piece never reached the visitor nor the reverse, and the cache gained 5 entries, one for each way to match.
- **How many entries the cache can get (read).** Patterns are an exact path or a prefix with `/*`, so the ways to match grow with the number of patterns (at most 100 placements of 20 paths each), not exponentially, times the languages.
- **What else is in a kept piece.** Only the menu trail depended on the address; it is left out of what is kept and put back for each request. Language, plugin decisions and the budget for live parts are in the key; a signed-in visitor's zones are never kept.

**Account mail in the site's look**
- A site name of markup, template syntax and table ends stays text in all three kinds of message: no foreign link, no script, exactly one `?token=` link with the site's own escaped address, no line break in the subject.
- Nothing a visitor chooses goes into a message (read): site name, the site's links, the expiry, the code.

## Mutations

Guards switched off one at a time; "fails" means at least one test does.

- **Mail, each by a test of the batch:** keeping what was found, the throttled end, the outdated end, the cut-off limit, asking the server first, no refund at all, "certainly not sent", HTML escaping.
- **Auth, each by a test of the batch:** the reset's and the sign-up's "not as it was", counting again, `waits_for`, the tag rule.
- **Jobs, each by a test of the batch:** the reason of a dropped job, the retry of a claim, the lease check of `keep`, pruning dropped requests, the hidden unique key, the bound on what is read of an error.
- **Kernel, each by a test of the batch:** the sign-in check of `LargeInput`, the 64 KiB limit, `page_styles` left off account pages, the key of error zones (both ways), the trail left out, the trail put back, the id beside a plugin's name, the audit written once.
- **No test of the batch fails:** the five in BX5.

## What was not covered

- **Not built or run:** the kernel's unit tests (`extract.rs`, `menu.rs`, `themes/mod.rs`), CLI and backup tests, frontend unit and browser tests, clippy and fmt on the product, `cargo xtask ci`. Mailpit tests of `smtp.rs`: not run, since no container was to be started.
- **BX1:** only the time-limit path was run; restart and lost lease are traced.
- **Concurrency:** refunds were run with one runner at a time, not with several workers.
- **Fonts on account pages; plugin pieces on error pages**, which are still kept by address (an open item in the ROADMAP).
- **Timing** of the request path and the cost of many waiting requests were not measured. By reading: at most 2000 admissions per class and hour, so some thousands of waiting jobs, each tried 18 times in three hours; with a silent server each attempt holds a mail worker for up to `mail.timeout_secs`.
- **`cargo xtask locks`** and the fuzz lock file were only read.
- **Left out as instructed:** real containers, real models, overloading a site.

## Read before a release

- `crates/corlith-mail/src/notifier.rs`, `run` (632-712): the whole waiting logic; BX1 is its first four lines, BX2 its unique key.
- `crates/corlith-auth/src/account.rs`, `start_registration` (328-417): BX3, and the two tests that assert it.
- `crates/corlith-mail/src/delivery.rs`, `deliver` (742-797), and `limits.rs`, `refund`: who gets what back.
- `crates/corlith-mail/src/transport.rs`, `surely_not_sent`: the one place that decides whether a failure may be retried without limit.
- `crates/corlith-theme/src/css.rs` (the property and pseudo-element lists) with `spec.rs`, `added_since`: what the decision about account pages rests on.
- `crates/corlith-kernel/src/themes/placements.rs`, `pieces`, `matching`, `mark_menus`: anything added to a piece that depends on the address must be left out of what is kept.
- `crates/corlith-kernel/src/menu.rs`, `is_its_id`: BX4.
- `crates/corlith-kernel/src/extract.rs`: any new handler that takes a `LargeInput` holds 2 MiB for every signed-in account.

## Status of the findings

Open: BX1, BX2, BX3, BX4, BX5. BX6 is for information. Nothing is fixed, and none of this has been seen by the builders.

**Added after the review, 2026-12-27:** BX1 to BX5 are fixed, and each of the tests below passes. The fixes were written by the project's own builder and read by no independent reviewer yet. The test of BX3 in `corlith-auth` writes the choice of an older version into the pending account, since a sign-up does not carry it any more; what it asserts is unchanged.

Tests on the branch, by finding:
- **BX1:** mail `bx1_an_attempt_stopped_half_way_does_not_read_as_done`
- **BX2:** mail `bx2_the_address_asked_for_last_gets_the_link`, `bx2_a_reset_asked_for_after_the_change_is_not_dropped_with_the_one_before`
- **BX3:** auth `bx3_the_choice_about_update_mail_is_made_by_who_confirms_the_address`; admin `bx3_a_stranger_does_not_choose_update_mail_for_somebody_elses_address`
- **BX4:** admin `bx4_a_plugin_does_not_pass_for_one_whose_id_differs_by_an_underscore`
- **BX5:** mail `a_send_that_was_cut_off_stays_counted`, `a_refund_is_of_the_hour_that_was_charged`, `a_reset_that_waits_ends_with_a_change_of_roles`; admin `the_document_of_an_account_page_links_no_design_whatever_the_page_says`

Test files:
- `crates/corlith-mail/tests/review83.rs`
- `crates/corlith-auth/tests/review83.rs`
- `crates/corlith-jobs/tests/review83.rs`
- `crates/corlith-admin/tests/review83.rs`
- `crates/corlith-theme/tests/review83.rs`
