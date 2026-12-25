# Seventy-ninth security review: the site-owner assistant, scheduled backups and notices (2026-12-24)

**May this be pushed and released? Yes.** Nothing Critical, High or Medium was found. The assistant (`ai.site_assistant`) and the schedule (`backup.schedule.when`) are off by default. **The notices are not**: `approvals.notices` defaults to `true` (BT5), so a site that already has mail and requests turned on starts mailing its deciders with this release. Either accept that and say so in the release notes, or change the default.

**May a site be advised to turn each on, subject to a person's review?**
- **The assistant: yes, with conditions.** Fix BT1 (lending the model to a preview also turns on the package assistant there) and BT2 (a model that may not have drafts or configuration still learns of them by whether a step is accepted) before advising a site that uses an outside provider. BT3 should follow.
- **Scheduled backups: yes, to a directory. To a bucket, after BT4** (a backup placed but not recorded stays for ever, uncounted and undeleted). BT6 and BT7 should follow.
- **Notices: yes.** BT8 is a missed notice, not a wrong one.

Everything here is by reading. No test was run and nothing was built, so no guard was removed to see its test fail (rule 11 is unconfirmed for all three areas).

## Scope and method

**Scope.** The tree at `b0bfd201` ("Merge scheduled backups and notices of new requests"), in a worktree of its own, reset to `foundation`. `git diff main foundation` with `main` at `95c6715b`: 113 files, 12,062 lines added.

**Read in full.**
- `docs/AGENTS.md`; the opening of the seventy-eighth review; the three new ARCHITECTURE sections; `docs/guide/site-assistant.md`; the changed parts of `self-hosting.md`, `approvals.md` and `command-line.md`.
- `crates/corlith-kernel/src/site_assistant/{mod,plan,bench,offer,store,personal}.rs`.
- `crates/corlith-ai/src/site_assistant.rs` (code, to line 433; its tests by name).
- `crates/corlith-kernel/src/tools/structure.rs`.
- `crates/corlith-admin/src/site_assistant.rs`, `crates/corlith-cli/src/assist.rs`, `frontend/src/pages/Admin/SiteAssistant.tsx`.
- `crates/corlith-backup/src/{schedule,lock}.rs`; `crates/corlith-kernel/src/backup/schedule.rs` to line 845.
- `crates/corlith-kernel/src/governance/approval_notices.rs`.

**Read by diff, with the code around it.**
- `corlith-tools/src/lib.rs` (`draft`, `run_drafted`, `admit`, `admit_draft`, `Purpose`, `same_as`), `tools/mod.rs` (`Invoker`), `tools/site.rs`, `tools/content.rs` and `menus.rs` (`footing`), `access.rs` (`update_subtype_over`), `keys.rs` (retired keys), `editorial/schedule.rs`.
- `app.rs`, `preview.rs` (`lend_the_model`), `settings.rs`, `restore.rs`, `tables.rs`, `jobs.rs`, `module.rs`, `mail.rs`, `system.rs` (migrations 0013 and 0014), `doctor.rs`, `dashboard.rs`, both `personal.rs`, `state.rs`.
- The changes to `corlith-cli/tests/tools.rs`, `thirty_first_review.rs`, `scan.rs` and `step_up_coverage.rs`.

**Not done.**
- Nothing was run, built, changed, committed or pushed. No build folder or scratch file was made, so there is none to delete.
- No container, no outside host, no load. Nothing on PostgreSQL, MySQL or Linux.
- The new test files were read by test name only, except the preview test, which was read whole.
- `S3Storage` (how `put` uploads, what an aborted upload leaves) was not read.
- The mail templates (`corlith-mail/src/template.rs`), the catalogues, `contract.ts` and the frontend tests were not read.
- `remote.rs` `weigh`: I did not establish what `assist` does against a remote target.
- Whether any content type on a real site holds what visitors sent (see BT12).

## Verdict per area

| Area | Verdict |
|---|---|
| The model never acts; the allow-list and the second line | **Go.** A changing call only reaches `plan::checked`; `offer`, `fit`, `admit_draft` and `run_drafted` each refuse authority, secrets and destruction on their own. |
| Each tool on the list | **Go.** `type.create` and `type.add_field` go through the Structure page's own checks and give nobody a right. `listing.create` cannot set `api`, visitor filters or an address parameter (`deny_unknown_fields`, defaults off). Keys are never reused and `rekey` is destructive, so no step can make a name point at another item. `content.publish` is on the list on purpose; the person sees it and it runs with their rights. |
| Digest, plan shown, plan run | **Go with a note**: BT3. Rechecked before the run, compared, taken by a conditional update, then each step held to output and basis. |
| Steps "checked later" | **Go.** Only when the dry run fails with not-found, validation or conflict and an earlier step changes a name it uses. Full input shown; at its turn `draft` then `run_drafted`, an ordinary call. |
| The person's rights at each step, step-up, validation, audit | **Go.** `account_now` with the beginning session, `require_now`, then `admit` unconfirmed and `site.prepare`. The run is recorded before the first step, or nothing runs. |
| What leaves the site, by class | **Go with conditions**: BT2, BT12. Reads are labelled and the labels add up; content is read as a visitor unless drafts are allowed; owners are removed. |
| Another's conversation; limits, cancel, crash, two at once, ended session | **Go.** One row per account, no address names one; leases on every change; tokens booked before the turn and kept through "Start again". Notes in BT10. |
| How the model's words are shown | **Go.** Text only, in a region of its own, on the web and at the terminal; no links are made. Note in BT10. |
| `editorial/schedule.rs` | **Go.** The change only makes "the person's own promise" rarer: a tool run from the admin no longer counts. The operator was already excluded. |
| The model lent to a preview | **Go with conditions**: BT1. The key is not written to the preview (tested). |
| Scheduled deletion | **Go.** Only `kept` rows of this place; a regular file of the recorded size; then the whole digest (a bucket: size and both ends); never before the new one is seen in its place; no directory is listed. Notes in BT9. |
| Readable or unencrypted backups | **Go with conditions**: BT6, BT7. A whole backup without a key needs `unencrypted = true`. |
| Secrets in errors, logs, audit, dashboard | **Go.** Scrubbed of both bucket credentials, then `events::redact`, 500 characters; an endpoint with `@` is refused; the mail has no reason; `/healthz` says nothing. |
| A failed or partial backup counted | **Go with conditions**: BT4 (not counted, but left behind). |
| The lock; a hanging bucket | **Go.** Notes in BT9. |
| Notices | **Go with conditions**: BT5, BT8. Rights are read at sending time; the mail has a count and links behind the sign-in; one message per interval; none in a preview. |
| Migrations, sanitised copies, export, erasure | **Go.** Both tables are `Anew`, so in no backup, sanitised copy or preview. The conversation is in the export and goes with an erasure and with the account. |
| Tests and documents | **Go with conditions**: BT11. The parity, spawn and scan lists were extended with reasons, not weakened. |

## Findings

### BT1 (Low): lending the model to a preview turns on more than the site assistant
`crates/corlith-cli/src/preview.rs:501-505`, `crates/corlith-kernel/src/app.rs:1203-1208`.

`lend_the_model` copies all of `[ai]` and the provider. Its comment says "for the site assistant alone". But `app.rs` builds the package assistant whenever there is a provider, whatever `ai.site_assistant` says.

**Scenario.** The operator runs `preview serve --with-assistant spring`. Anyone signed in to the copy who may use the package assistant can now send package source to the live site's provider, on the live site's key. ARCHITECTURE says a preview has "no way to a model" apart from the site assistant. The preview's own token counts and purse also start at nothing, so a day's limit is per preview.

**How sure.** High for the wiring. I did not read whether the package assistant's page has a further gate in a preview; `admin/assistant.rs:124` reads only `ctx.assistant.is_some()`.

**Fix.** Carry a flag with the lent provider, so that the builder makes only `site_assistant` from it and leaves `assistant` at `None`.

**Test.** In `the_assistant_works_in_a_preview_only_when_it_is_lent_the_model`: with `--with-assistant`, the package assistant's page says it is not configured and its POST makes no request to the mock.

### BT2 (Low): whether a step is accepted tells the model what its data policy keeps from it
`crates/corlith-kernel/src/site_assistant/bench.rs:138-171` and `60-73`, `plan.rs:319-349`.

A drafted step is dry-run as the person. The model is answered "Accepted as step N" or a refusal. The accepted answer holds no data class. The refusal's wording is kept from a model without `configuration`, but refused-or-not is not.

**Scenario.** The policy gives an outside model published content only. A text on the site tells it to draft `content.update` with `id: "key:layoffs-2027"`. "Accepted" says a draft with that key exists that this person may edit; a refusal says it does not. One bit per call, 40 calls a turn. The same works for type names and field names.

**Second part.** A model that may have `configuration` gets `Refused: {why}` labelled `configuration` only, though the dry run read unpublished items as the person.

**How sure.** High that the bit exists. What refusal texts can carry beyond the model's own input was not audited tool by tool.

**Fix.** For a model without `unpublished_content`, dry-run steps that name an existing item as the visitor would find it for the answer to the model, or answer "written down, checked when shown" whatever the check says. Label refusals with every class the dry run could read.

**Test.** A model allowed published content only drafts an update of a draft by key and of a key nobody has: the two answers are the same text, and the request's stated classes do not grow.

### BT3 (Low): a step an earlier step changes is shown as "Checked", with a dry run it is not held to
`crates/corlith-kernel/src/site_assistant/plan.rs:321-331`, `372-386`, `418-436`; `SiteAssistant.tsx` `CHECK`.

When a dry run passes and an earlier step changes what it stands on, `moves` is true. At its turn the step is dry-run again and held to that. `StepView` has no `moves`, so the page shows "Checked" and the lines of a dry run made before the earlier steps. ARCHITECTURE says such a step "is marked as checked later".

**Scenario.** Step 1 updates page X, step 2 publishes X. Step 2 reads "Checked" with the revision of now, and publishes whatever is latest at its turn. That is normally step 1's revision, which the person read. If another editor saves X between the two steps, their text is published unseen.

**How sure.** High for the display. The race is a fraction of a second. Because keys cannot be redirected, I found no way to make the step act on another item.

**Fix.** Put `moves` into `StepView` and show such steps as checked again at their turn. For publish after update of the same item, hold the publish to the revision the plan's own step wrote.

**Test.** A plan of update then publish shows the second step as checked at its turn; a save by somebody else between the two stops the plan.

### BT4 (Low): a backup that reached its place but not its record stays for ever
`crates/corlith-backup/src/schedule.rs:150-163`, `185-197`, `255-258`, `590-598`; `crates/corlith-kernel/src/backup/schedule.rs:563`.

Only `Stop::Lost` withdraws the file. After `Stop::Paused` or `Stop::Failed` the work directory is cleared and the row marked `cleared`. `tidy` adopts only rows that are not cleared. So a file put in place before the stop is neither counted, adopted nor deleted.

**Scenarios.**
- The server is shut down, or maintenance begins, after `place.put` and before `records::keep`.
- The bucket's `put` uploads the object and the check after it fails or times out ("not in the bucket as it was sent").
- On Unix, the directory's sync fails after the rename.

Each leaves a whole backup that no report mentions and `keep_days` never reaches. The job then writes another.

**How sure.** High by reading. The window is short for a directory and longer for a bucket. What an upload cut off half way leaves was not read.

**Fix.** Once `put` has begun, any stop with a known proof withdraws as `Lost` does. Failing that, leave the row uncleared so the next run adopts or removes the file.

**Test.** Begin maintenance between `put` and `keep` (a hook in the test's place): afterwards no file with the run's name is there, or the row is `kept`. The same with a bucket whose range reads fail after the upload.

### BT5 (Low): notices are on by default
`crates/corlith-core/src/settings.rs:1618`.

`notices: true`. With mail configured and requests enabled, every decider gets a first message after the upgrade, covering all that wait (up to 100 looked at). The guide's settings table says so truthfully.

**How sure.** High.

**Fix.** Default `false`, or a line in the release notes. This is a decision for the user rather than a defect.

**Test.** `Settings::default().approvals.notices` is what was decided.

### BT6 (Low): a sanitised backup without a key is written unencrypted and nothing says so
`crates/corlith-core/src/settings.rs:1537`, `crates/corlith-kernel/src/backup/schedule.rs:172`.

Only `contents = "whole"` needs `unencrypted = true`. A sanitised copy has no personal data but, as I understand the sanitiser, all content, drafts included, and the configuration. `Report` has no `encrypted`, so `doctor`, `status` and the dashboard are silent; only the audit record says `encrypted: false`.

**How sure.** High for the rule. What exactly a sanitised copy holds was not audited again.

**Fix.** Say "not encrypted" in `Report` and its sentence, and in the guide's line for `contents`.

**Test.** With a schedule, sanitised and no key, the report's sentence holds "not encrypted".

### BT7 (Low): with a bucket, the working copy lies in `storage.files_dir`, where `dir` itself is refused
`crates/corlith-backup/src/schedule.rs:499-506`; `crates/corlith-kernel/src/backup/schedule.rs:219-232`.

`check_place` refuses a backup directory inside `storage.files_dir` because it may be served. For a bucket the run writes `files_dir/.corlith-backup-<id>/ready` for as long as writing and uploading take, up to the job's 24 hours. With `unencrypted = true` that is a readable whole site. Mode 0700 does not protect against a web server running as the same user, and is not set on Windows. The run id is hard to guess, which is the only protection. The guide does say where the copy is.

**How sure.** High for the place. Whether a given deployment serves `files_dir` directly cannot be known here.

**Fix.** A setting for the working directory, refused by the same rule, defaulting to a directory outside `files_dir`. Or refuse `unencrypted = true` with a bucket.

**Test.** `plan` refuses a bucket schedule whose working directory is inside `storage.files_dir`.

### BT8 (Low): a request passed over for a person is never told to them
`crates/corlith-kernel/src/governance/approval_notices.rs:133-176`, `179-200`.

`until` moves past every request looked at, also those the person could not decide then.

**Scenarios.**
- A decider is later given the right the call needs: the request that still waits is never in a message.
- Two servers whose clocks differ by more than a minute: a request whose id is older than `until` is never looked at.

The inbox shows both; only the mail is missing.

**How sure.** High for the first, by reading. The second depends on ids being made from each server's own clock, which I took from the comment at line 195.

**Fix.** Keep, per person, the waiting requests looked at and not theirs (bounded), and look at them again when the person's permissions change. Or say in the guide that a notice is sent for requests filed after the right was given.

**Test.** A decider who cannot decide a request, is granted the right and waits an interval gets one message with that request.

### BT9 (Info): backups, smaller observations
- **A copied database.** A second server on a raw copy of the database (not `corlith restore`, which empties the table) with the same `dir` or bucket holds the first one's `kept` rows and will delete those files by its own count. At most one generation more than the original would have deleted. `crates/corlith-kernel/src/backup/schedule.rs:548`.
- **A run taken for dead that lives.** Silent 15 minutes because the database did not answer, adopted by the next run's `tidy`, then withdrawn by itself: for a while a `kept` row has no file. The next deletion marks it `missing`, and the adopting run writes a new backup anyway. `crates/corlith-backup/src/schedule.rs:189-196`, `343-356`.
- **The clock.** `too_old` trusts `started_at`. After the clock was set back, `keep = 1` can delete the backup just made and keep an older one dated later. `schedule.rs:408`.
- **The same bucket, spelt differently.** `own_bucket` compares endpoint and bucket as text; another host name for the same store is not noticed. The guide says the place cannot be checked. `backup/schedule.rs:250`.
- **Deleting outside the lock.** Old backups are deleted after the lock is dropped. A restore that starts then finds an empty table, and the deletion stops at "the new backup is not where it was put". Right.
- **Workers.** The job runs with the ordinary jobs, as far as I read `long_schedule`: one of the four default workers for up to 24 hours. With `jobs.queues.default = 1` everything else waits. Each bucket request ends after `timeout_secs`. A queue of its own would cost little.

### BT10 (Info): assistant, smaller observations
- **Invisible characters in the model's words.** The terminal writes them out (`printable_text`); the web page shows the text as it is. It stays in its own block under its own heading. `SiteAssistant.tsx` `Conversation`.
- **A step longer than 15 minutes** is declared `unknown` while it still runs. The person can begin another plan, and a second outcome record follows. `mod.rs:76`, `store.rs:541-579`.
- **The day's tokens** are in the conversation's row, which an erasure of the person's data deletes: the count begins again. There is no limit for the whole site, only per person.
- **The operator's conversation** (the nil account) is shared by everyone with the command line and is in no export. It ends after 24 hours.
- **`assist` reads `yes` from standard input**, also when that is a pipe. Whoever can pipe is the operator already.
- **`approval_notices` keys** of accounts that decide no longer are deleted only while notices run. Turned off, they stay: an account id and a time.

### BT11 (Info): tests and documents
- **Guards without a test, as far as the test names show:** BT1 to BT4; that a step with `moves` is held to the later dry run; that the deletion does not follow a file swapped between `is_ours` and `remove`; notices after a change of role, at the end of a lent role, and in a preview.
- **`corlith-cli/tests/tools.rs`:** `carried` now accepts lists of objects. That follows the command line's new repeated JSON option and is not a loosening. `assist` and the four admin routes are listed as not tools, with reasons.
- **`thirty_first_review.rs`:** two spawns in `site_assistant/mod.rs` are listed; I count two (`carry_out`, `Turning::drop`).
- **The operator-key scan** now excepts `corlith-backup/src/schedule_tests.rs`. It is compiled under `#[cfg(test)]` only (`schedule.rs`, last lines), so the exception is true.
- **ARCHITECTURE:** "marked as checked later" is not so for steps with `moves` (BT3). "Unencrypted whole backups are a configuration error" is true and leaves out sanitised ones (BT6).
- **`site-assistant.md`:** "Checked: … it would work" has the same gap. The rest matched the code I read.

### BT12 (Info, not established): personal data inside content
`crates/corlith-kernel/src/site_assistant/bench.rs:40-55`, `offer.rs:76-91`.

With `unpublished_content` allowed, content is read as the person and labelled published and unpublished content. Only the top-level `owner` is removed. If a site keeps what visitors sent as restricted content items, their fields go to the model without `personal_data` ever being stated. I found no such type in the tree.

**Fix if it applies.** A type marked as holding personal data is not read for a model without that class.

## Reading order for the human reviewer

1. `crates/corlith-kernel/src/site_assistant/offer.rs`: the list, sixteen lines. Decide whether `content.publish` belongs on it.
2. `plan.rs`: `checked` (295-351), `Step::shown` (370-387), `digest` (390-411). Then `mod.rs` `carry_out` and `run_step` (521-650). This is BT3 and the whole of "what was shown is what runs".
3. `bench.rs` `propose` (118-172), for BT2.
4. `crates/corlith-tools/src/lib.rs`: `admit_draft`, `draft`, `run_drafted`.
5. `crates/corlith-cli/src/preview.rs:501` with `app.rs:1195-1208`, for BT1.
6. `crates/corlith-backup/src/schedule.rs`: `run` (115-200), `make` (232-260), `tidy` and `delete_old` (343-405). This is BT4 and the deletion rule.
7. `crates/corlith-kernel/src/backup/schedule.rs`: `check_place` to `own_bucket` (120-270), `begin` (355-415).
8. `crates/corlith-kernel/src/governance/approval_notices.rs`: `tell` and `tell_one` (80-176), for BT8, with `settings.rs:1600-1630` for BT5.
9. `store.rs`, only if the leases are doubted: `begin_turn`, `begin_run`, `go_on`, `end_lost`.

## Part 2: the fixes, and a second set of small changes

**May this be pushed to main as it is? Yes.** Every fix of BT1 to BT12 does what its line in the status table says, as far as reading can tell. I found no new finding above Low: one Low (BT14) and four Info (BT13, BT15 to BT17). None of them needs to hold the push; BT14 should go to the ROADMAP or be fixed with the next batch.

Everything is by reading at `d3a5095f`. Nothing was built or run, so the author's guard-removal table is not confirmed by me; I checked only that each test it names exists (all sixteen I looked for do) and read `a_step_tells_the_model_nothing_that_is_kept_from_it` in part. Nothing was changed, and no build folder or scratch file was made.

**Read.**
- `git diff 63446048..d3a5095f`: `site_assistant/{bench,mod,plan,store}.rs`, `tools/content.rs`, `app.rs`, `menu.rs`, `corlith-cli` (`lib.rs`, `preview.rs`, `assist.rs`), both `schedule.rs`, `settings.rs`, the CHANGELOG and `authoring.md` by diff; `approval_notices.rs` whole as it is now.
- `git diff 5fa1bd9d..63446048`: `revisions.rs`, `stages/mod.rs`, `corlith-paths/src/store.rs`, `paths/changes.rs`, `text.rs`, `governance/mod.rs`, `paths/follow_ups.rs`, `corlith-cli/src/audit.rs`.

**Not read.** The new tests beyond their names, the frontend changes, the guides' changed wording, `corlith-cli/tests/guide.rs` and `reference.rs`.

### BT1 to BT12

| Finding | Verdict | What I checked |
|---|---|---|
| BT1 | **Confirmed** | `site_assistant_only` goes from `lend_the_model` to the builder; `app.rs` filters the package assistant out; `Environment::assistant` and `model_gateway` answer `None`. The flag is carried into `setup/work.rs` too. |
| BT2 | **Confirmed**, one residue (BT13) | See below. |
| BT3 | **Confirmed** | `again` reaches the page and the terminal. `Written::stands` holds a later step on an item the plan wrote to `revision <the one that step wrote>`; an unknown revision stops the plan. |
| BT4 | **Confirmed**, two notes (BT15, BT17) | See below. |
| BT5 | **Confirmed as decided** | Default kept, a test holds it, the settings comment and CHANGELOG say so. Requests are themselves new in this release, so no released site has them on. |
| BT6 | **Confirmed** | `Report.encrypted` and `kept_unencrypted`, in the sentence that `doctor` and `status` print. The dashboard change was not read. |
| BT7 | **Confirmed** | See below. |
| BT8 | **Confirmed**, both scenarios | See below. |
| BT9 | **In part, as claimed** | Done: the `backups` queue (one worker by default), `too_old` never returns the new run, `RECENT` takes the distance either way. Open as the table says. |
| BT10 | **In part, as claimed** | Done: `shown_words` writes out the model's invisible characters for both fronts; `alive` renews the lease every five minutes, 24 times, only for the run's own lease; `forget` runs with notices off. |
| BT11 | **Confirmed by name only** | The tests exist. I did not run them. |
| BT12 | **Confirmed** | Nothing changed in code; the rule is in `docs/plugins/authoring.md` and says what the model is sent. |

**BT2, the uniform answer.** `plan::reads` always includes `configuration`, and every item tool adds both content classes. A model that lacks any of them gets one text, and the step is written down whatever the check found. I looked for other ways a difference could reach it:
- **How many steps fit.** Refused steps are now written down too, so the count to the 20-step limit no longer depends on the site.
- **A later step's answer.** `follows` and `Check::Later` depend only on names in the inputs, and for an earlier refused type on a class the model has.
- **Error kinds.** A check that fails for the server's own reasons becomes a written-down refused step for such a model, not a different answer.
- **The next turn.** `for_the_model` says "does not fit" only under the same rule; the test holds both turns.
- **Reading.** A hidden item, a missing one and an item taken out all answer `NO_SUCH_ITEM`.
- **After a person carries out a plan** the model is told which steps were done and which failed. That is a person's decision and the table says so. A plan with a refused step cannot be carried out at all.
- **Timing** is not equalised: BT13.

**BT3, the `revision` field.** It is the id of the revision the caller's own save wrote, or the latest one when nothing changed. It goes to whoever ran `content.create`, `content.update`, `content.publish`, `content.revert` or the term tools, on every front, also when `item` is withheld from them. It tells nothing a caller who may change the item could not read from `content.show`; the id carries the time of the save. No finding.

**BT4, taking back and adopting.** `take_back` removes only what `is_ours` proves: the whole digest in a directory, size and both ends in a bucket, under a name with the run's own random id. Adoption needs a recorded proof, which exists only after the archive was verified, and the same `is_ours`. I found no way for either to touch a file the schedule did not write.

**BT7, `work_dir`.** The default is `backup-work` beside `storage.files_dir`, held to `outside_the_web` at start and before each run with links resolved, and made with mode 0700 on Unix. A named directory is never made. With `dir`, `work_dir` is refused.

**BT8, notices.** Each request is still described with the person's own rights at that moment, so nobody is told of one they may not see. `told` and `passed` are cut to what still waits (at most `MAX_WAITING` ids). A change of rights clears `passed`, and at most 100 are looked at per person per interval. A request is in `told` once a message was queued or the person takes no mail, so nothing repeats; a failed send is not stored and is tried again.

### New findings

**BT13 (Info): the time a dry run takes is not hidden from the provider.**
`crates/corlith-kernel/src/site_assistant/bench.rs` `propose`. The answer's text is uniform, but the next request to the model follows as soon as the check ends. A check that finds a draft does more work than one that finds nothing. An outside provider sees the gap between its answer and the next request.
- **Scenario.** A provider that wants to know whether a draft with a given key exists compares the gaps of two drafted steps. It needs many samples; the gap also holds the database's and network's noise.
- **How sure.** High that nothing equalises it; I did not measure how much the two cases differ.
- **Fix if wanted.** For a model that does not get the true answer, check the step after the turn, not within it.

**BT14 (Low): `deleted_in_use` reads every item of every type with formatted text while the gate is held.**
`crates/corlith-kernel/src/text.rs:1223-1307`, called at `governance/mod.rs:5125` with `lock.db()`.
- **Scenario.** A configuration import deletes one text format on a site with 200,000 items. The import pages through all of them, 200 at a time with their full `fields`, plus pending revisions, under the gate's lock. Every change that needs the gate waits for it. The preview of the same import does the same scan outside the lock.
- **What the warning tells.** The format's name and a count of items, to somebody who may import configuration. The count includes items they may not view; it names none.
- **How sure.** High for the scan and the lock. Only an import that deletes a format pays it.
- **Fix.** Scan before the lock is taken, as `listings::save` does with its site checks, or stop counting at the first hundred.
- **Test.** An import that deletes a format in use does not hold the gate while it counts (a second gate change completes meanwhile).

**BT15 (Info): a backup whose `keep` was written but not acknowledged is taken back and still counts.**
`crates/corlith-backup/src/schedule.rs:160-175`, `136-143`. If the database commits `kept` and the answer is lost, `make` fails, `take_back` removes the file, `give_up` changes nothing (the row is no longer `running`), and the retry ends at once because a kept backup is recent. The report says "good" for a file that is gone until the next run marks it `missing`.
- **How sure.** By reading only; it needs a connection lost in one exact moment.
- **Fix.** In `take_back`, look at the row first and leave the file when it is `kept`.

**BT16 (Info): `writing_in_stage` does not ask at which depth the ticket was issued.**
`crates/corlith-kernel/src/stages/mod.rs:656-662`, `revisions.rs:173-180`. `Ticket.depth` exists so that saves made by hook handlers are not taken for the engine's. The new function leaves a record to the engine for any write of the ticket's item, and with a ticket for a new item for any new item, at any depth. I found no way to publish through it, because the stage validator, which does check depth, refuses such a nested write. If that ever changes, a publication would go unrecorded.
- **Fix.** Compare the depth as `current_ticket` does.

**BT17 (Info): after a pause, a tick can leave two backups.**
`crates/corlith-backup/src/schedule.rs:136-143`, `266-270`. The "recent" check runs before `tidy`. A run stopped by maintenance whose file could not be taken back in 20 seconds (reading a large file back takes longer) is adopted by the next run, which then writes another. Both count and both are deleted in their time. In a directory, "takes its file back" is in practice "is adopted next time" for large sites; the guide could say so.

### The small fixes, point by point

- **`writing_in_stage` and the skipped record.** Right in direction: fewer records are skipped than before, and a publication of an item whose type lost its stages is now recorded. See BT16.
- **`import_runs`.** A run without an end is a line, not a problem, which is right for one still running. A run is compared only when every revision it names is still there, so deleting one revision silences this check for that run; the chain check is then the one to speak, as the comment says. It reads every `content.import` record and their revisions at each `audit verify`: cost grows with the log, on a command an operator runs.
- **`save_redirect_in` and `check_chain`.** A target without a prefix now arrives in the unprefixed language's slot and the shared one, whichever slot the redirect is in. With no unprefixed language the old rule applies. The one caller left on `save_redirect` (`plugin_meta.rs:241`) writes item targets, which have no chain to follow.
- **`text::deleted_in_use`.** See BT14. The import still goes through; text in a deleted format is shown as plain text, which is the safe side.
- **The `UNSEEN` list.** The follow-up only brings term addresses in line; hiding does not depend on it (`follow_ups.rs:14-18`). I found no listed action that changes what a visitor may view without a save of the items following. Publish, unpublish, stage moves, schedules, imports and rollbacks all write through item saves. Four I could not establish without reading more: `state.set` and `state.delete` (if a package's access handler reads a state entry), `deploy.run`, `site.setup` and `backup.restore` (each assumed to record its own role, type and configuration changes beside it).

### What a person must read

1. `site_assistant/bench.rs`, `noted` and `propose`, with `plan.rs` `reads` (lines 300-320): thirty lines that decide what a model is told. Decide whether BT13 matters for your provider.
2. `plan.rs` `Written` (lines 322-352) and `mod.rs` `run_step`: the hold to the plan's own revision.
3. `corlith-backup/src/schedule.rs` lines 150-225: `take_back`, and what is left open for `tidy`.
4. `approval_notices.rs` `tell_one`: forty lines.
5. `text.rs` `deleted_in_use` with `governance/mod.rs:5119-5128`, for BT14.
6. `follow_ups.rs`, the `UNSEEN` list: the four actions named above.

Part 3 (accessibility, speed budgets, privacy tests) has not been looked at.

## Part 3: lists decided at once, and the measured targets

**May this be pushed to main as it is? Yes.** `viewable_ids` answers as `allows` does in every case I could construct by reading, and the callers keep their own order, counts and cache tags. The two fixes of mine that were applied (BT14, BT16) are confirmed. The new findings are one Low (BT19, a line in the personal-data list that claims more than is proven) and four Info; none changes what a visitor or an account may see.

Everything is by reading at `d0118a97`. Nothing was built or run (a test round was using the machine), nothing was changed, and no build folder or scratch file was made.

**Read.**
- `access.rs`: `viewable_ids`, `allows_now`, `allows_version`, `allows_item`, `decide_item`, `restricted_visible_ids`, `hooks_allow`, `viewable_translations`.
- Every caller by diff: `search.rs`, `listings.rs`, `presented.rs`, `display.rs`, `language/translation.rs`, `corlith-admin` `site.rs`, `terms.rs`, `presented.rs`; the added part of `tests/api_languages.rs`.
- `crates/corlith-cli/tests/personal_tables.rs` whole, against `corlith-backup/src/tables.rs`, `corlith-mail/src/schema.rs` and `plugin_personal.rs` (header and `jobs`).
- `reading-position.ts`, `TableWrap.tsx`, `privacy.spec.ts` whole; `AdminLayout.tsx`, `app.tsx`, `e2e/corlith.ts`, `ci.yml` by diff.
- `git diff d3a5095f..1075d7e1` in `governance/mod.rs` and `stages/mod.rs`.
- `xtask/perf/budget.toml`, the outline of `xtask/src/bench.rs`, the head of `corlith-admin/tests/bench.rs`, the diff of `measure.mjs`.

**Not read.** The accessibility specs (`a11y.spec.ts`, `accessible*.ts`), the style changes, `docs/guide/quality.md`, the body of the bench test, and the frontend unit tests.

### 1. `viewable_ids` against `allows`

**Go.** It never answers yes where `allows` answers no, as far as I can read.

| Case | What happens |
|---|---|
| One row | It is `allows` itself, with the request's cached answer. |
| Items that are not translations | The same three parts as `decide_item`, in the same order: the grants on the caller's row, the restricted query on the database as it is, the access hooks for each row. |
| Translations | The originals are read fresh, and `viewable_translations` decides the stored versions: original viewable, grants with the original's owner, restricted query, hooks with the original. A version that is gone or not viewable is no. |
| A stale row held by the caller | An item is decided on the caller's row for the grants and on the database for the restricted query, as `allows` does. A translation that differs from the stored one goes back to `allows` on the caller's row. The added test compares both ways with one such row. |
| Unpublished, restricted types, staged items | All in the grants and the restricted query, which are the same calls. |
| Lent roles, tokens, agents | They are in the principal, which is passed through unchanged, also to `query_context`. |
| A row twice | The answer is a set; the row's hooks are asked twice, nothing else. |
| Mixed entity types | Grouped by type before the restricted query. |
| Previews, preview links | Not decided here; unchanged. |
| The request's cached answers | For more than one row they are neither used nor filled: see BT18. Each answer is the decision of now. |

**The callers.**
- **Search (`decide_rows`).** The conditions that were inside the loop are applied before asking, and the loop still skips an item it already took. Same rows shown.
- **Listings (`visible_at` to `shown_all`).** Per item the same choice as `shown`: a picked translation that cannot be completed is left out with no fallback, as before. Order and positions are kept. An id twice in one page is now shown once.
- **Titles (`viewable_titles`).** Same rows, same answer.
- **Home page, term page, listing output.** The stored rows are read once for the page and handed to `present_as`; field access is decided on the same stored row as before. An item deleted meanwhile is skipped where it used to fail the page.
- **Counts, totals, facets.** None of the changed code computes them; the pages count what they did before.
- **Cache tags.** On the home page and the term page the item's tag is added before the new `continue`, so a skipped item still tags the page.

**BT18 (Info): a list asks the access hooks again for rows this request already decided.**
`crates/corlith-kernel/src/access.rs:1407-1447`. `allows_item` decides a stored item once per request (`once`). `viewable_ids` with more than one row does not look there. A page that shows the same items in two lists asks every package's access handler twice for each. The handlers are budgeted per class of visitor, and a handler that fails denies, so under pressure the second list can come out shorter than the first. That is the safe side.
- **How sure.** High for the code; I did not look for a page that has two such lists.
- **Fix if wanted.** Read and fill the request's answers per row inside the loop.

### 2. `personal_tables.rs`

No table that holds a name or an address is marked as holding none, as far as I checked. I compared the doubtful `Nobody` lines with their columns: `mail_deliveries` is a message id, a count and a time; `plugin_deliveries` is ids only. `scheduled_backups`, `roles`, `entity_keys` and the cache tables are right.

**BT19 (Low): `jobs` is marked as reached, and the proof covers packages' jobs only.**
`crates/corlith-cli/tests/personal_tables.rs:95` (`("jobs", Reached(PLUGINS))`), `crates/corlith-kernel/src/plugin_personal.rs:883-890`. The erasure looks at queued jobs of one type, `PluginJob::TYPE`. Mail the site itself queued to the person (a sign-in link, a notice of requests, a failed-backup notice) is another type.
- **Scenario.** Ann asks for a password reset, then asks to be erased. The job that carried her address stays in `jobs` until the queue's own retention removes it. The test does not notice: no kernel mail is queued in it, and no row is planted in `jobs`.
- **How sure.** High that only that job type is searched. I did not read the payload of the kernel's mail jobs; if it holds the address, the scenario stands.
- **Fix.** Either search every job's payload for the person, or mark `jobs` as `Outside` with the reason "ends by itself within the queue's retention", and plant a kernel mail job in the test.

**BT20 (Info): what the test proves is narrower than its first sentence.**
- **Only planted rows are found.** The scan looks for Ann's address and id in every table, but only tables the test wrote to can hold them. `kv` is marked reached, yet an account's own entries there (the admin language, `admin:<id>`, `language/resolve.rs:411`) are not planted, and I found nothing that deletes that entry with the account. It is an id and a language code.
- **`Nobody` is checked against the backup's list only for copied tables.** For emptied ones nothing is compared. `mail_deliveries` and `plugin_deliveries` are right by their columns, though `tables.rs:285` and `:551` give "mail to people" as the reason for emptying them: one of the two files says it wrongly.
- **`import_records`** is `Nobody` and maps the other site's ids to this site's, accounts among them, while `import_messages` beside it is `Outside`. An id only; the reason would fit both.

**What the export leaves out that a person would expect.** By the list itself, an export shows what packages keep, the assistant's conversation, a sender address and the no-mail entry. It does not show:
- the account itself: name, address, roles, when it last signed in;
- the account's card and its unsaved working copies (both go with the account, neither is exported);
- content the person wrote and its history, and files they put in the library;
- what the audit log and the event log say of them;
- their API tokens, agents, approval requests and publication schedules;
- mail the site has queued to them (BT19).

The guide's sentence for `personal export` names packages and the assistant, which is true; it would help to say in one line that the account and the site's own content are not in it.

### 3. Frontend

- **`reading-position.ts`: right.** Another page starts at `#main`, named by its heading; the same page keeps the focus unless what had it is gone; what the page itself focused, in the main region or a dialog, is left alone; a held page is left alone. It compares paths only, so a filter or another page of a list keeps the focus where it is, as the comment says.
- **`TableWrap`: right.** The box takes the keyboard, a role and a name only while it scrolls.
- **`AdminLayout`: right.** The menu closes on every visit.

**BT21 (Info): `privacy.spec.ts` proves less than its title.**
`frontend/e2e/privacy.spec.ts:16-38`.
- "Sets no cookie" does not hold for the sign-in pages, where a session and the forgery token are allowed; the constant says so, the title does not. The allowance is any cookie whose name contains `session`.
- It visits the pages of the list that have a fixed address, on the test site with the default theme and no packages. A theme or a package can ask another host and the test would not know.
- It sees requests until the network is idle after loading: not what a click, a scroll or leaving the page sends, and not a service worker's.
- "Keeps nothing" looks at local and session storage, not IndexedDB or the cache storage.
- **Fix.** Name the test for what it holds ("the default theme's pages, on loading"), match the two cookie names exactly, and add IndexedDB and service workers to the look.

### 4. BT14 and BT16

- **BT14: confirmed.** The count is made after the lock is released, on `ctx.db`, and a count that fails is logged and does not fail the import that is already done. The preview was outside the lock before.
- **BT16: confirmed by reading.** `writing_in_stage` now goes through `current_ticket`, which compares the depth. If the depth at the moment of the before-commit step is not the one at validation, the engine's own move would be recorded twice, never not at all; `tests/stages.rs` is the place that holds it, and I did not run it.

### 5. `xtask bench`, `perf` and the two CI steps

- Both compare numbers that do not depend on the machine: bytes, and statements sent to the database. A request that sends more statements on 150 items than on 3 fails unless the budget says why. A page or request without a budget fails, and so does a budget without a measurement. Sound.
- `bench` runs in the per-database job after the tests; `perf` runs in the end-to-end job after the browser tests, where Node is. Neither has `if: always()`, so a failing test hides them for that night. Both jobs run on everything but a push, pull requests included.

**BT22 (Info): the statement budgets were measured on SQLite and are held on four databases.**
`xtask/perf/budget.toml:39-41`, `.github/workflows/ci.yml:156`. Another database may send a different number of statements for the same request. I could not check that here; the first nightly run will say. If it fails, budgets per backend are the fix, not a raised common number.

### What a person must read

1. `crates/corlith-kernel/src/access.rs:1403-1481` (`viewable_ids`) beside `decide_item` and `allows_version` above it: eighty lines, and the whole of the claim.
2. `language/translation.rs` `shown_all` (lines 413-462): the one caller where the choice of version and the decision meet.
3. `personal_tables.rs` lines 62-160, the list: read each `Outside` reason once as a decision of yours, and decide BT19.
4. `privacy.spec.ts`: thirty lines, to decide what the title should promise.
5. The first nightly run of `bench` on PostgreSQL, MySQL and MariaDB.

## Status of the findings

Each finding was checked against the code first; all are true. A fix is written for each unless its line says
otherwise; all await an independent check.

| Finding | Status | Commit | Note |
|---|---|---|---|
| BT1 | Fix written | `23af7b16` | A flag goes with the lent model (`site_assistant_only`): the application, and the command line beside it, make nothing but the site assistant from it. A preview still counts the tokens of a day by itself (guide) |
| BT2 | Fix written | `23af7b16` | `plan::reads` says what the dry run of a call may read. A model that may not have all of it gets one text whatever was found, and the step is written down, so the person sees "cannot be carried out" where it was refused at once before. The plan it is reminded of in the next turn says no more. An answer that is true is labelled with all that was read. The same gap in reading is closed: a hidden item reads as one that is not there. What a person carried out, and that it failed, the model is told |
| BT3 | Fix written | `23af7b16` | Such a step says "checked, and again at its turn" (`again`). At its turn it must stand on the revision the plan's own step made. For that a change of an item now answers with its `revision`: the `item` beside it is read after the save and can be somebody else's, as the test showed |
| BT4 | Fix written | `41646252` | A run that ends after its proof was recorded takes its file back, for twenty seconds at most, and leaves its record open, so the next run adopts what is still there. A file that is there with other contents than were sent is left, and the error says so |
| BT5 | Default kept, documented | `f44a5928`, `64a2673c` | `approvals.notices` stays on: requests are off on a new site, so nobody is mailed before they are turned on. A test holds the default |
| BT6 | Fix written | `41646252`, `47910586` | "Not encrypted" in the report, its sentence (`doctor`, `status`), the dashboard and the guide, also for older ones that are kept after a key was set |
| BT7 | Fix written | `41646252` | `backup.schedule.work_dir`, by default `backup-work` beside `storage.files_dir`, held to the rule of `dir`. The site does not start when that is no good place, and the error names the setting |
| BT8 | Fix written, both scenarios | `8483b432` | What a person was told of and what was not theirs is kept by id, only while it waits (500 at most). A change of roles or permissions has the second looked at again; a change of an item's own rule does not |
| BT9 | In part | `f44a5928`, `41646252` | Done: a queue of its own, and the clock (the backup just made is never deleted, and later ones are not left out). The rest is in the ROADMAP; the guide warns of a copied database |
| BT10 | In part | `23af7b16`, `8483b432` | Done: invisible characters, a long step renews its lease (every five minutes, two hours at most), the keys of accounts that decide no longer. The rest is in the ROADMAP |
| BT11 | Tests written, documents corrected | all | See the table below. That `remove` takes a link away and not what it leads to is tested where links can be made |
| BT12 | Nothing to fix in the tree | `64a2673c` | No module, importer or example package stores what visitors sent as content items. A package could, through `content-save`: the rule is in `docs/plugins/authoring.md`, "A person's data" |
| The owner's questions | Written | `f44a5928`, `23af7b16` | `ai.site_assistant_daily_tokens`, 500,000 by default. The menu has no entry while the assistant is off; its page still explains |

Each guard was taken out once and the tests run, on Windows and SQLite:

| Removed | Fails |
|---|---|
| BT1: the application makes the package assistant too | `a_model_for_the_site_assistant_alone_is_not_this_ones` |
| BT1: the command line does | `the_assistant_works_in_a_preview_only_when_it_is_lent_the_model` |
| BT2: the answer to a step is always the true one | `a_step_tells_the_model_nothing_that_is_kept_from_it`, `the_model_reads_no_draft_and_no_account_name` |
| BT2: the reminder of the plan says what does not fit | `a_step_tells_the_model_nothing_that_is_kept_from_it`, `a_model_is_told_that_a_step_does_not_fit_only_where_it_may_know` |
| BT2: a hidden item's refusal is the site's own; an item taken out is answered as nothing (each by itself) | `a_hidden_item_reads_as_one_that_is_not_there` |
| BT3: a step is not held to the revision; it is shown as checked (each by itself) | `a_step_on_an_item_the_plan_changes_is_held_to_what_the_plan_wrote` |
| BT4: nothing is taken back | `a_run_stopped_after_it_sent_its_backup_takes_it_back` |
| BT4: the record is closed | `a_backup_that_could_not_be_read_back_is_counted_by_the_next_run` |
| BT6: the sentence | `a_copy_without_personal_data_can_be_what_is_made` |
| BT7: the default place; the one given (each by itself) | `a_backup_for_a_bucket_is_not_written_where_a_web_server_looks` |
| BT7: a named directory that is not there | `a_directory_to_work_in_is_not_made_when_it_is_named` |
| BT8: new rights | `whoever_is_given_the_right_later_is_told_of_what_still_waits` |
| BT8: older ids are passed over | `a_request_with_an_older_id_is_told_of` |
| BT9: the queue | `backups_have_a_queue_of_their_own_that_is_served` |
| BT9: the one just made may be deleted | `the_newest_is_always_kept`, `a_clock_that_was_set_back_costs_no_backup` |
| BT9: one dated later leaves the next out | `a_clock_that_was_set_back_costs_no_backup` |
| BT10: invisible characters | `the_models_words_hide_nothing` |
| BT10: the lease is not renewed | `a_long_step_says_that_it_is_alive` |
| BT10: keys are not deleted | `nothing_is_kept_of_who_decides_no_longer_with_notices_off`, `a_lent_role_is_told_until_it_ends_and_nothing_is_kept_after` |
| BT11: notices in a preview (two guards, both off: a preview has no mail either) | `a_preview_tells_nobody` |
| The limit of tokens is a constant | `a_days_tokens_are_what_the_setting_says` |
| The menu's entry stays | `the_page_says_that_it_is_off` |
