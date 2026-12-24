# Seventy-fourth security review: the fixes of the seventy-first and seventy-second (2026-12-24)

## Scope and method

**Scope.** The tree at `8309a2d`, in a worktree of its own, reset to that commit.
- The fixes of the seventy-second review: `git diff 9189b43 a8716e7` (46 files, about 1,500 lines).
- The fixes of the seventy-first review: `git diff 42510e7 e1f1f55` (49 files, about 2,400 lines).
- The two merge commits `acf09df` and `8309a2d`.

Nothing was changed, committed or pushed. No container was started, stopped or removed. No outside host was asked.

**Read.**
- `docs/AGENTS.md`, both review files with their status tables, and the documentation diffs of both ranges (ARCHITECTURE, ROADMAP, RELEASING, the guides, the changelog).
- Both code diffs in full, tests included.
- Code around the diffs that the fixes lean on:
  - every place that builds an HTTP client;
  - the vendored object-store client (how it builds its own client, and what it does with a 3xx);
  - `request_actor`, `author_of`, `Actor::attribution`, `from_recorded`;
  - the schedule's run (`claim`, `already_performed`, `unconfirmed_change`);
  - `write_documents_over`, the restore's main flow and the staging of plugins;
  - the work directory and stop handler of `sync`, `agreed` and `weigh` in `remote.rs`;
  - `unfinished` in `imports.rs`, the tool fronts of the web API, and the whole release workflow.
- The merges by their combined diffs. Only `run_main` and the ROADMAP were joined by hand; every other list merged without a conflict. I checked the list of actors made from an account alone against a search of the merged sources: it agrees.

**Ran**, on Windows, SQLite, at `8309a2d`, single test files, all green:

| Test program | Result |
|---|---|
| `corlith-ai`, `hostile_providers`, `bm1_no_provider_is_followed_to_another_host` | 1 passed |
| `corlith-kernel`, `tests/agents.rs` | 13 passed |
| `corlith-media`, unit test `no_request_follows_a_redirect_to_another_host` | 1 passed |
| `corlith-backup`, unit test `a_restore_whose_commit_got_no_answer_keeps_what_the_rows_need` | 1 passed |
| `corlith-cli`, `tests/import.rs` | 15 passed |
| `corlith-cli`, `tests/targets.rs` | 8 passed |
| `xtask`, `a_release_is_a_draft_until_everything_is_there` | 1 passed |

So the merged tree compiles unoptimised for the kernel, the admin, the backup crate and the command line. The build folder and the scratch folder were deleted afterwards.

**Not done.**
- No guard was taken out again to see its test fail; that part of rule 11 rests on the authors' tables.
- No optimised build (BL4).
- Nothing on PostgreSQL, MySQL, MariaDB or Linux.
- Not run: the unit tests of the kernel (among them the source checks `step_up_coverage` and `tools/scan.rs`), of `corlith-ai` (the gateway's) and of the command line; `tests/tools.rs`, `tests/backup.rs`; the admin tests; the browser tests; the fuzz target.
- The release workflow has never run. What `gh`, cosign and the attestation action do is from memory.
- BO2 is from reading; no test was written for it.
- No load was simulated.

## Status of the findings

"Run" means a test of it passed here on the merged tree; "read" means the code was read and nothing run.

### Seventy-first review

| Finding | Status | By | Note |
|---|---|---|---|
| BL1 | Closed | run, read | The key and the files stay. What the operator is told does not fit every case: BO1. |
| BL2 | Closed | read | The line is printed at every restore that finds a key in use. The left-over temporary key file is in the ROADMAP. |
| BL3 | Closed | read | Guide corrected. |
| BL4 | **Partly** | — | The optimised build was made on the fix branch, on Windows, before both merges. The merged head has more code around the kernel. Not built here or on Linux. |
| BL5 | Closed | run, read | Asked before the first byte. The room is asked for the spool only; what the restore then unpacks is bounded by the older hundredfold rule. `--any-size` now switches three limits off together. |
| BL6 | Closed | read | No queue is left. A destination that never reads and never stops talking makes the command hang, with bounded memory. |
| BL7 | Closed | run (unit), read | One atomic claim. The backup is in the work directory until the claim is won. A real signal at that moment is untested, as the ROADMAP says. |
| BL8 | Closed | read | |
| BL9 | Closed | run | The shell and completion tests ran here with a shell present. |
| BL10 | Closed, as a guard against mistakes | run, read | See the verdict for what it does not hold. |
| BL11 | Closed, with a stated rest | run, read | Decided by machine clocks; ARCHITECTURE and the ROADMAP say so. |
| BL12 | Closed | run | |
| BL13 | Closed | run | |
| BL14 | Closed | run | The test makes the two minutes pass by rewriting rows; the real wait is from reading. |
| BL15 | Closed | run (import), read | The link is asked in the closure; the menu is compared under the gate's lock. |
| BL16 | Closed | read | |
| BL17 | **Partly** | run, read | The tests named are there. The fuzz target has still never run. |
| BL18 | Closed | read | Not provable before the workflow runs once. |
| BL19 | Closed as to the order | read | The fix brought something new: BO3. |
| BL20 | Closed | read | |
| BL21 | Closed | read | Said in RELEASING. |
| BL22 | Closed | read | The three fuzz directories exist. |

### Seventy-second review

| Finding | Status | By | Note |
|---|---|---|---|
| BM1 | Closed | run, read | Both providers and the object storage. Every other client follows none already. See BO4. |
| BM2 | Open by decision | read | Documented in the guide, ARCHITECTURE and the ROADMAP. Nothing was built. |
| BM3 | Closed | run, read | See the verdict and BO5. |
| BM4 | Closed | run, read | One function; no sorting by address exists; no error text tells an address. |
| BM5 | Closed | run | A person's token pauses and does not resume; an agent is refused at the gate. |
| BM6 | Closed | run | The names of agents on an item's revisions stay readable to whoever may read the revisions, which is attribution. |
| BM7 | Closed | read | Its test is in `tests/backup.rs`, not run here. |
| BM8 | Closed | run | For an item. A translation takes the same way, by reading. |
| BM9 | Closed | read | |
| BM10, BM11 | Open by design | read | In the guide and the ROADMAP. |
| BM12 | Open by design | read | Documented. |
| BM13 | Closed | read | It was no defect. |
| BM14 | Closed | read | The gateway's unit tests were not run here. |
| BM15 | Open by design | read | Documented. |

## Verdict per area

| Area | Verdict |
|---|---|
| Redirects (BM1) | **Go** |
| Schedules and derived records (BM3) | **Go** (BO5 is a note) |
| Addresses (BM4) | **Go** |
| Pausing, reading about agents (BM5, BM6) | **Go** |
| Data policy (BM14, the default) | **Go** |
| Restore with an unknown commit (BL1, BL2) | **Go with a condition**: BO1, a sentence and a hint |
| Sync and targets (BL5 to BL10) | **Go** |
| Importers (BL11 to BL17) | **Go with a condition**: BO2 decided either way |
| Release workflow (BL18 to BL22) | **Go with conditions**: BO3; one manual run and one pre-release before the first real release |
| Tests and documents | **Go**, with the corrections named in BO1, BO2 and BO3 |
| The batch | **Go with conditions**: one optimised build of the command line at the merged head (BL4), and the source checks of the kernel run once on it |

Nothing Critical, High or Medium. Three Low, two Info.

### Redirects (BM1)

Every way a client is made was searched for:

| Client | Follows a redirect |
|---|---|
| Model providers (one shared constructor) | no — tested for both providers, five statuses, streamed and not |
| Object storage | no — tested for put, get, metadata and delete |
| Server rendering (two places) | no |
| Plugins' outside connections (also the catalogue, the link check, the import of media) | no |
| Mail | SMTP, no redirects |
| Health check | a socket |

A redirect from a model provider is a configuration error. It repeats neither the key, the body nor the target, and is not retried.

**Does a legitimate use break?** A store that redirects to a regional endpoint is now an error. By reading, such a redirect never worked with signed requests: the HTTP client drops `Authorization` on the way to another host, and the signature covers the host. So nothing that worked is lost. An endpoint that upgrades `http` to `https` by a redirect did work with `allow_http` and now fails; the guide says to give the endpoint that answers itself.

The replacement client differs from the library's own in three ways: the user agent, no shuffling of resolved addresses, and no explicit switching off of compression. The workspace enables no compression feature, so the last has no effect today.

### The schedule and derived records (BM3)

- A revision that names an agent no longer moves its owner's publish schedule. At its time the schedule finds a newer revision and is skipped.
- The owner's own later save does not move it either: the swap starts from the revision the save replaced, which is the agent's. That errs on the safe side.
- The cancel record is built from the revision's attribution. The eviction record is built from the recorded actor that travels in the follow-up row and is taken out of the summary before it is written.
- A revision's attribution is made in one place, from the actor of the request. So every save an agent makes inside its request carries the agent.

**Can anything be recorded as somebody it was not?** I found no way. The recorded actor is read where the scope is set, with the same principal the account id comes from.

**Can a schedule publish what its owner did not see?** I found no way from an agent. The rest is BO5.

### Addresses (BM4)

- The web API (`/me`, `/users`, `/users/{id}`) and the tools (`user.list`, `user.show`) ask one function.
- A search needs every address to be visible, on both.
- The account list is ordered by username only; nothing sorts or filters by address.
- No error text of these operations carries an address.
- An agent whose scope names `user.administer` now also sees its owner's address on `/me`. That agrees with the rule and the guide.

### Pausing and reading (BM5, BM6)

- The two pause tools declare no change of authority; resuming and resuming all do. Each inherits from the right definition.
- The gate refuses an agent before the lock.
- The read handles refuse an agent everything but itself, with one answer for another agent and for a name nobody has.
- A consequence worth knowing: a leaked token of a person that names `agents.administer` can now stop every agent, and only full authority with a step-up starts them again. That is the stated design.

### Data policy (BM14 and the default)

- A request that states nothing is refused before the provider is asked, on both ways of asking.
- The only labelling constructor is private to the crate; other crates can state "nothing" and no more.
- Configuration is refused to an outside provider by default and allowed to a provider of the site's own.
- No caller sends configuration today, so no existing site loses anything.

### Restore (BL1, BL2)

- A commit whose answer is lost is a state of its own. The ledger key and the files stay, and the next restore names the key.
- The instruction is right for a plain `corlith restore`. See BO1 for where it is not.

### Sync and targets (BL5 to BL10)

**Can the trimming of backups delete one that `sync` did not make?** I found no way. A file goes only if all of these hold:
- it is named in the list beside the backups;
- its name is of the form `sync` gives, so it names no other directory;
- it is a regular file, not a link;
- its size and time are still those the list recorded;
- it is beyond the newest three of the list;
- the sync that trims ended well.

A file under such a name that is not in the list, or was changed, stays. A list somebody wrote names nothing outside the directory. Where the list cannot be written, nothing is ever removed. Every failure I could think of errs towards keeping.

**The refusal of a production site (BL10).** The hidden option can be left out by an older client, or by somebody signed in on the server. The command then runs as it did before the fix. That does not weaken anything, because the option guards against a wrong file, not against a person, and ARCHITECTURE says so.
- Faking it only refuses more.
- A site of an earlier version refuses every grave command sent this way, as the guide says.
- A site is production only where its settings say so; the default is development. A production site without that setting is not guarded.

### Importers (BL11 to BL15)

- Beginning is asked and written under the gate's lock.
- The sign of life is a compare-and-swap on the row's time, every five seconds. A run that lost its place learns it within that time or at its next write.
- A rollback beside a run is refused on both of its ways.
- A time far in the future counts as no sign, so nothing blocks for ever.
- Two machines whose clocks differ by more than thirty seconds can still work at once for a few seconds. This is in the ROADMAP. The database's clock would remove it.
- A file its owner had is recorded as not made and survives a rollback. A deleted file is not fetched again. No job removes unused files by itself, so the system cannot be mistaken for a person there.
- New sites get a formatted body. A type that exists is left alone, because creating it answers with a conflict; the test shows the same database opened again untouched.
- The shared test application still makes plain bodies. So most end-to-end tests run on a configuration no new site has, and the browser tests were not run by the author. Both are stated in the ROADMAP.

### Release workflow (BL18 to BL22)

- The order is: draft, sign, attest, push, sign the image, attest the image, upload the signature, publish.
- "Latest" is said at both places.
- Only `publish` holds write rights. It checks out nothing, and no expression is interpolated into a script.
- The test of the order compares positions of text in the file; it is what can be proved offline.

## New findings

### BO1 — Low — After a restore whose commit is not known, the operator is told to do what may not be possible, and not all of what is true

- **Where.** `crates/corlith-backup/src/restore.rs:234-243`; `crates/corlith-backup/src/plugins.rs:171-172`; `crates/corlith-cli/src/sync.rs:738`; `docs/guide/self-hosting.md:1260`.
- **What happens.** The message is: "The backup's files are in the storage. Run the restore again with --replace." Three things are missing.
  1. Inside `sync` the archive is a spool in the work directory, which is removed when the command ends. There is nothing to run the restore again with. The right step there is to run the sync again, or to go back with the backup that was named.
  2. The staged plugins are dropped, by design of the staging. If the commit did go through, the database names plugins whose packages are not in place, beside the packages of the site that was there before. Neither the message nor the guide says that the server must not be started before the second restore.
  3. A ledger key made in this restore is kept, rightly, but not named. The operator hears of it only at the next restore.
- **Test.** The test's name says it "keeps what the rows need". It shows the file and the key: two things left after the lost answer, three after the second restore. The plugin package is the third.
- **Why it matters.** It needs a fault at one moment, so it is rare. But it is the one moment where the operator has only this message.
- **Sureness.** High, by reading; the test was run and its counts read.
- **Fix.**
  - Name the key in this message when one was made.
  - Say that the plugins are not in place and the server stays off until the restore was run again.
  - In `sync`, say "run the sync again, or go back with the backup named above".
  - Rename the test or assert the plugin's absence on purpose.

### BO2 — Low — `import.status` and `import.messages` are kept from the agent interface, not from agents

- **Where.** `crates/corlith-kernel/src/tools/imports.rs:251` and `:385`; `crates/corlith-kernel/src/api/tools.rs:119-130`; `crates/corlith-tools/src/lib.rs:287-292`; `docs/ARCHITECTURE.md:3993` ("no agent has them").
- **What happens.** The two tools are marked as not on the agent front. The front is the way in, not who calls.
  - An agent's token whose scope names `import.administer` can call both through the web API's tool route. That route always uses the API front, and the plan asks only for the permission.
  - A person's token on the agent interface is refused, which nobody asked for.
- **Why it matters.** The reason written in the definition is that these tools name unpublished entries by their titles. An agent given that scope reads them. It needs an owner who puts a restricted permission into the agent's scope, so the reach is small; but the sentence in ARCHITECTURE is not so.
- **Sureness.** High, by reading the front and the plan; not run.
- **Fix.** Refuse by the actor, as `agents::may_read` does for BM6 (an actor that names an agent), and leave the tools on the agent front for people. Or correct the two sentences to "not on the agent interface". Add the case to the agent tests.

### BO3 — Low — The release workflow removes any earlier draft, and nothing in it holds that a version is spent

- **Where.** `.github/workflows/release.yml:252-269`; `docs/RELEASING.md:108`.
- **What happens.**
  - Before making its draft, `publish` deletes a draft release of the same tag, whoever made it. A draft somebody prepared by hand, with notes, goes too.
  - RELEASING now says a version is spent once `publish` has begun. That is a rule for a person. The workflow does the opposite of enforcing it: after a failed run, a tag moved to another commit finds the old draft, removes it, and signs a second build under the same version. This is the case BL19 named.
  - If the look-up of the release fails for another reason, the step goes on to create. Whether a second draft of the same tag is then made was not checked.
- **Why it matters.** Whoever may move a `v…` tag can already do more, so this guards the owner's own mistake, not an attacker. It is the only place where the rule could be made mechanical.
- **Sureness.** High on the order and the text of the step; the behaviour of `gh` is from memory, and the workflow has never run.
- **Fix.**
  - Before deleting, download the draft's `SHA256SUMS` and compare it with this run's. Equal: a re-run of the same build, replace it. Different: stop with "this version is spent".
  - Stop when the image tag of the version exists with another digest.
  - Tell a missing release from a failed look-up.
  - Say in RELEASING that a hand-made draft of the tag is replaced.

### BO4 — Info — A refused redirect of the object storage names no setting, and the door for another transport is public

- **Where.** `crates/corlith-media/src/storage/s3.rs:82-87` and `:129`.
- **What happens.**
  - A 3xx with a `Location` reaches the operator as the library's "non-2xx status" text, without the body in which a store names the right endpoint, and without a word about `s3.endpoint` or `s3.region`. The model providers' error names its setting.
  - `S3Storage::with_connector` is public and takes any transport, also one that follows redirects. Nothing in the workspace calls it but `new`.
- **Sureness.** Medium-high, by reading the library's source; the text itself was not produced.
- **Fix.** Map a redirect to a configuration error that names the two settings. Make `with_connector` private to the crate.

### BO5 — Info — The schedule's rule is "no revision that names an agent", and its test covers one way in

- **Where.** `crates/corlith-kernel/src/editorial/schedule.rs:832-866`; `crates/corlith-kernel/src/governance/mod.rs:2217-2231`; `crates/corlith-kernel/tests/agents.rs` (`bm3_…`).
- **What happens.**
  - A save for the scheduling account made outside a matching request (a spawned task, a deferred event) is attributed as unattended, with no agent, and still moves the schedule. That was so before. It becomes a hole the day an agent's request causes such a save. I found none today: agents cannot create schedules, and no production code spawns work from a request.
  - The test shows the schedule staying behind for `content.update` through the tool route, and the cancel for a PATCH of the web API. It does not show staying behind for the web API's update, a translation, a revert or a move. They share the one attribution, by reading.
- **Fix.** Follow only a save whose attribution says a person at the form, or an explicit list of fronts. Add the web API's update and a translation to the test.

## What a person should read before release, in order

1. `.github/workflows/release.yml:246-270` and `:336-351`, with `docs/RELEASING.md:100-116` — the draft that gives way, and what "spent" rests on (BO3).
2. `crates/corlith-backup/src/restore.rs:200-246` and `:286-310`, with `crates/corlith-backup/src/plugins.rs:171-180` — what is kept and what is dropped when the commit is not known (BO1).
3. `crates/corlith-cli/src/sync.rs:640-745` — the room asked for, the one claim, the backup's name, the trimming.
4. `crates/corlith-cli/src/sync.rs:764-880` — which backups may be removed.
5. `crates/corlith-cli/src/remote.rs:280-360` and `crates/corlith-cli/src/lib.rs:68-72`, `:1303-1311` — the hidden option and the join in `run_main`.
6. `crates/corlith-kernel/src/imports.rs:95-225` and `:641-775` — the sign of life, by machine clocks.
7. `crates/corlith-kernel/src/tools/imports.rs:236-252` and `:372-386`, with `crates/corlith-kernel/src/api/tools.rs:119-190` — a front is not a caller (BO2).
8. `crates/corlith-kernel/src/editorial/schedule.rs:826-866` and `:940-975` — the schedule that stays behind, and the cancel's actor.
9. `crates/corlith-kernel/src/paths/mod.rs:409-480`, `crates/corlith-kernel/src/text.rs:224-250`, `crates/corlith-kernel/src/paths/follow_ups.rs:553-625` — the recorded actor that travels with an address write.
10. `crates/corlith-kernel/src/governance/accounts.rs:26-73` — the one rule for addresses.
11. `crates/corlith-kernel/src/governance/agents.rs:400-428` and `:646-690`, with `crates/corlith-kernel/src/tools/agents.rs:302-325` and `:388-405` — who pauses, who resumes, who reads.
12. `crates/corlith-ai/src/retry.rs:20-29` and `:241-254`, `crates/corlith-media/src/storage/s3.rs:82-170` — the two clients that follow nothing (BO4).
13. `crates/corlith-ai/src/site_data.rs` and `crates/corlith-ai/src/gateway.rs:232-262`, with `crates/corlith-core/src/settings.rs:834-848` — the request that states nothing, and the default.
14. `crates/corlith-kernel/src/system.rs:505-520` and `:644-657` — the body of a new site, and that a type that exists is left alone.
15. The result of one optimised build of the command line at the merged head, and of the kernel's unit tests on it (BL4, the source checks).

## Status of the new findings after the fixes

"Fix written" means fix written, awaiting independent verification. Each finding was checked against
the code first. One detail was wrong: BO4 says that nothing but `new` calls `with_connector`; the test of
the virtual-host style did. BO2 is not part of these fixes.

| Finding | Status | Where | Test |
|---|---|---|---|
| BO1 | Fix written. The message names a ledger key made in this restore, says that the backup's plugins are not in place and that the server must not run until the next try ended well. What that try is depends on the way in: the restore again with `--replace`, or for `sync` the sync again, or the way back it printed if it had made a backup. The two other messages that told `sync` to restore again (tables made anew on MySQL and MariaDB, something left undone after the database) take the same words | `corlith-backup/src/restore.rs` (`Options::again`), `corlith-cli/src/backup.rs` (`restore_passing`), `corlith-cli/src/sync.rs` (`once_more`), `docs/guide/self-hosting.md` | `a_restore_whose_commit_got_no_answer_keeps_files_and_key_and_says_the_rest`, `a_sync_that_went_wrong_is_run_again_and_not_its_restore`. That `sync` hands its words on is from reading |
| BO3 | Fix written. A draft gives way only to the same `SHA256SUMS`; other files stop the run with "is spent", and so does an image of the version that is not the one built. A draft without sums, several releases of the tag, and an answer that does not come stop it too. Releases are listed (`gh api`) instead of asked for one by one: by its source, `gh release view` asks in two ways and can say "release not found" when one of them failed. A draft made by hand is therefore not replaced, other than the finding proposed | `.github/workflows/release.yml` (`publish`), `docs/RELEASING.md` | `a_draft_gives_way_to_the_same_build_alone`, `an_image_of_the_version_is_this_one_or_the_run_stops` (`xtask`): the steps' own text, run by bash with a stand-in `gh` and `docker`. Never run at GitHub; what is left is in the ROADMAP |
| BO4 | Fix written. A redirect, with or without a `Location`, is a configuration error that names `media.s3.endpoint` and `media.s3.region` and not the target. It is found in the transport, so for every request, uploads in parts included. No other crate can choose the transport; the test's host name goes through a constructor of the `testing` feature with the same transport | `corlith-media/src/storage/s3.rs` (`Direct`, `failed`, `testing_at`) | `no_request_follows_a_redirect_to_another_host` |
| BO5 | Fix written. A schedule follows a save only if its attribution is that of an account, names no agent, and comes from the admin or the web API. Every front is listed, so a new one does not compile until somebody decides. New beside agents: a save in a person's name through the agent interface, by a plugin or an import, or outside any request leaves the schedule behind | `corlith-kernel/src/editorial/schedule.rs` (`made_by_the_person`) | `bo5_a_schedule_follows_only_what_its_owner_saved_in_a_request` (`tests/agents.rs`: the web API's update, a revert, a translation, no request; and the owner's own save, which it follows), `a_schedule_follows_a_person_at_two_fronts` |

Three older tests saved in the scheduler's name outside any request and expected the schedule to follow.
They now save inside one (`governance::in_a_request_for_tests`, `testing` feature only); what they expect is
unchanged.

Each guard was taken out once and the test run (rule 11), on Windows and SQLite:

| Removed | Fails |
|---|---|
| BO1: the message does not name the key; it does not say that the plugins are missing; it does not ask for the way in (each by itself) | `a_restore_whose_commit_got_no_answer_keeps_files_and_key_and_says_the_rest` |
| BO3: the sums are not compared; a list that failed counts as empty; a published release, several releases, a draft without sums stop nothing (each by itself) | `a_draft_gives_way_to_the_same_build_alone` |
| BO3: the image is not compared; it is compared by its configuration alone; a registry that fails counts as having nothing; the joined image is not compared, or passes without its parts (each by itself) | `an_image_of_the_version_is_this_one_or_the_run_stops` |
| BO4: a redirect is passed on to the library | `no_request_follows_a_redirect_to_another_host` |
| BO5: only a revision that names an agent is left out, as before | `bo5_a_schedule_follows_only_what_its_owner_saved_in_a_request`, `a_schedule_follows_a_person_at_two_fronts` |
| BO5: every save by the account is followed | the same, and `bm3_what_follows_from_an_agents_save_names_the_agent` |

Not run: anything at GitHub or against a registry; PostgreSQL, MySQL and MariaDB (the changed words about
emptied tables show on the last two alone); the object storage's own tests, which need a store (they compile).
