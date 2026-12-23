# Forty-fourth security review — `git diff 1c89884..8b6b3c5` (branch `foundation`)

**This is an agent review.** It was made by an automated reviewer that wrote none of this code. Human review of these security-critical kernel changes (the hook bus owner, stable keys, the content check, the outbox, the content tools) remains outstanding and is not replaced by this document.

**Nothing was executed.** No cargo, test, build, migration or Docker command was run and no file in the repository was written. Everything is from reading the tree at `8b6b3c5`. "Would fail without the guard" is judged by reading each test against the code. The builder's status table, mutation notes, commit messages and comments were treated as claims. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.** *Confirmed*: the path was followed in the source. *Plausible*: the path exists, but whether it happens depends on runtime behaviour not observed.

## Summary

- No finding lets a web, token or agent caller gain authority, read hidden content or reach a destructive tool. `content.rekey`, `term.rekey` and `content.release_key` are `Destructive`: `admit` (`corlith-tools/src/lib.rs:642-652`) refuses a caller with no person present before confirmation is even looked at, `Definition::off` keeps them from the agent front, and `content.release_key` is additionally off the web API and refused in its plan to anyone but the operator. No input shape of `content.update`, `term.update` or the create tools replaces or removes a key.
- The hook bus change is safe in the two shipped entry points only because of call order (`serve` and `jobs work` stop the workers before the application is dropped). The structure itself now lets background work meet a closed bus, and the bus does not then "veto": saves are refused, but access questions answer an ordinary "deny" or "hide", one alias handler is skipped, and after-commit notifications vanish silently (AK1, AK2). Before-commit steps (content records, keys, file uses) are bound to the storage, not the bus, and are never skipped.
- The content check is stronger (every anchor, every digest, trims limited to what they cut). What a database writer can still do is narrower but not nil (AK3), and the new `content.record_invalid` record throws away the row it replaces (AK4).
- Several fixes have no test, or a test that cannot see its guard removed (AK7, AK8, AK10). AGENTS rule 11 is not met for those.

**Counts:** 0 High, 0 Medium, 10 Low (AK1–AK10), 4 Info (AK11–AK14).

## Findings

### AK1 (Low; mechanism confirmed, trigger plausible). An access decision in flight when the bus closes is allowed
`corlith-kernel/src/access.rs:1148-1175` (`hooks_allow`), `corlith-kernel/src/display.rs:579-646` (`visible_fields` / `hooked_fields`); `corlith-core/src/hooks.rs:265-278` (`dispatch` on a closed bus returns no outcomes).
Both ask `idle` first (fails closed) and then loop `dispatch` over up to three scoped hook names with an await between them. If the bus closes after `idle` answered "handlers exist" — in particular while the first scope's handler is running — the later scopes dispatch to nothing and the function returns `true` / "every field visible". `corlith-media/src/scan.rs:95-98` already guards exactly this ("the handlers went away after we saw them"); these two do not. Before this change a context held the bus open for as long as work held it, so the gap was unreachable; `context::Owner::Detached` makes it reachable for any work holding an upgraded context. Scenario: a plugin denies anonymous viewing of a term at the subtype scope; an alias job computing `{parents}` for a child (`paths/generated.rs:172-181`) is between scopes when the application is dropped; the parent's title goes into a public address.
Fix: one primitive on the bus (a dispatch that reports "closed" checked after its snapshot), used by both; or check `is_closed()` after the loops and deny/hide. Test: close the bus from inside a first-scope handler and expect a denial.

### AK2 (Low; confirmed for the code, plausible for a trigger in shipped paths). A closed bus is not a veto for background work, and nothing structural keeps jobs from meeting one
`corlith-kernel/src/context.rs:131-135` (the claim), `:201-210`; `corlith-jobs/src/worker.rs:212-216` (`Drop` only stops claiming: running handlers keep running); `corlith-kernel/src/app.rs:210-219`; `corlith-entity/src/service.rs:623-629`, `:756-770`, `:1658-1716` (`after_save`, `Deleted` through `notify`); `corlith-kernel/src/paths/generated.rs:242`, `paths/layout.rs:214`, `paths/resolve.rs:223` (`idle(..).is_ok_and(|idle| !idle)` reads "closed" as "nobody subscribed").
What a job handler holding a detached context gets once the application is dropped:
- a save or restricted query: an error (`try_filter`, `idle`, `collect`) — refused cleanly, nothing half-committed;
- a save already past its before-save hooks: committed whole, with every before-commit step, but its `inserted/updated/saved/deleted/revision_created` notifications reach no one — the cache invalidation handlers (`pages.rs:144-158`), the search index queue (`search.rs:331-357`), generated aliases and alias removal (`paths/generated.rs:836-924`), translation cleanup, the editorial schedule and every plugin `saved` handler. Nothing logs it and nothing repeats it. With a database-backed cache, a scheduled unpublication committed this way can stay in the page cache across the restart;
- an access question: `Ok(false)` / an empty field set, indistinguishable from a real decision. `term_parents` then stops at the first parent, `follow_pattern` writes the shorter alias with a redirect and the job reports success: durable, not retried;
- `path_alias.<type>.generate`: skipped, the unaltered alias is written.
In the shipped paths this is not reached: `corlith-cli/src/serve.rs:53` and `jobs.rs:134` shut the workers down (grace, then abort) before the application goes, and what no abort reaches — the follow-up runner and `carry_out_detached` — touches only the gate and the job queue, never a hook. So no app is kept from shutting down, no plugin handler runs after the close, and no weak context becomes an owner (`Owner::weak` of a detached context hands on the same weak owner; `upgrade` never constructs `Owning`). But the guarantee is held by the order of two calls, where before it was held by ownership, and the change was made to cure a flaky test. An embedder, a test, or a future task that drops an `App` with a job running gets the behaviour above.
Fix at the invariant: on a closed bus the access layer returns an error, not a denial, so background work fails and is retried; `after_save` on a closed bus logs an error; `App::drop` (or `Worker::drop`) stops running handlers; correct the doc comment and ARCHITECTURE to say what a closed bus does to each kind of call.

### AK3 (Low; confirmed). The outbox still carries a database writer's row into the audit log as a genuine record within a second
`corlith-kernel/src/paths/follow_ups.rs:675-724`, `:733-760`; `corlith-kernel/src/revisions.rs:497-527`, `:592-596`, `:633-645`, `:729-746`.
The ten-minute rule only bounds a row the runner does not carry. A well-formed forged row is carried at the next wake, naming whatever actor its `by` says, and from then on is the log. What that still buys: (a) a forged `content.delete` for item X excuses X's disappearance for good and frames an account; (b) the same row's `newest_hash` joins the hashes X's history "may start from" (`found.anchors`), so the front of a present article's history can be cut wherever no heads record and no publication names the cut revisions (everything saved between two daily anchors that was never a head at anchor time); (c) for account cards a forged trim with a `destroyed` list of the writer's choosing excuses any anchor of the card — the list is forgeable through the outbox exactly as the hash was. The audit chain has no key (no MAC in `governance/audit`), so the writer could also append directly; this is therefore no new power, but AJ2's second sentence stays open and the documents should say it.
Fix: authenticate waiting rows with a site-held key at write, or accept it in writing; a deletion's start hash should be accepted only for an item that is absent.

### AK4 (Low; confirmed). `content.record_invalid` discards the row it stands for
`follow_ups.rs:683-706`.
The record keeps the row id, item, the action's first 64 characters, a fixed reason and the time; the row's `summary` (revision count, newest hash, the cut list, the published revision and its hash) and its `by` are dropped and the row is deleted. Two consequences. (1) Version skew: when a later release adds a fifth content action, an older instance in a rolling upgrade or after a rollback turns every such row into `record_invalid` and destroys the genuine record — AJ4's blocked queue became silent loss of content. (2) A writer who corrupts one byte of a genuine waiting row's `action` or `by` has its actor and hashes removed from the record for ever (the change itself is then reported as unrecorded, so it is detectable, but not attributable). Flooding needs database write access and costs one audit record per row under the records lock, 200 a batch; no application path writes an unreadable row.
Fix: carry the original `summary` and `by` verbatim (size-bounded) inside the invalid record, or move the row to a quarantine table instead of deleting it. Test: a row with an unknown action keeps its actor and hashes in the log.

### AK5 (Low; confirmed; disclosed in ROADMAP as part of AJ13). The check now holds every anchor of every item in memory
`revisions.rs:667-676`, `:626-632`.
`heads` is one `BTreeMap` per `content.heads` record: items × days entries, for ever, plus one `content_heads` query per anchor. Ten thousand items after a year is some 3.6 million entries before a single chain is read. The AJ1 fix is right in what it checks; as built it makes the detection control the first thing to fail on a mature site, and AJ13's proposed "prune of rows a later record makes redundant" would reopen AJ1 unless designed with it.
Fix: fold anchors into distinct `(revision, hash)` per item while verifying each digest in a stream; prune only rows whose `(item, revision, hash)` a kept row repeats.

### AK6 (Low; plausible). `save_menu_over` compares a re-serialised menu with the stored document
`corlith-kernel/src/paths/changes.rs:367-373`, `:611-618`; `corlith-paths/src/menu.rs:47-76` (`#[serde(default)]` on `title`, `position`, `enabled`, `children`, `links`); `tools/site.rs:880-882` (the base is read through the cache).
The base is `serde_json::to_value(&Menu)`; the store holds whatever was written. A menu document stored without a defaulted member (a hand-written configuration import, if imports store documents as given — not verified) never equals its own re-serialisation, so every `menu.add/update/remove` answers "changed meanwhile" until someone saves the menu through the form. A stale cached menu gives the same conflict until the cache catches up. Both fail closed.
Fix: compare parsed `Menu` values, or a version of the stored document. Test: a stored menu without `position` accepts a tool's change.

### AK7 (Low; confirmed). "A first key only" is not enforced where the key is written
`corlith-kernel/src/keys.rs:285-295` (the step retires the item's current key for any keying); `tools/site.rs:536-547` (`key_change`, read outside the save's transaction); `tools/content.rs:851-861`.
The plan and the commit both refuse, and a race between two key-giving saves is stopped by the entity's expected-revision compare-and-swap, so no path was found that retires a key through `content.update`. But the invariant lives in two pre-checks and an unrelated lock, and the builder's own note says neither refusal is caught alone by a test.
Fix: `Keying` carries `replace: bool`; the step, under its row lock, refuses to retire a key unless it is set. Then one unit test per guard is possible (rule 11).

### AK8 (Low; plausible). The new visitor test probably cannot see what it is for; the allow-list is three whole bins
`corlith-cli/tests/tools.rs:4700-4734` (`a_privileged_plan_changes_no_visitors_answer`), `:819` (`PLAN_MAY_FILL`).
The test reads three pages, runs every plan, and reads them again. The first read is what fills the page cache, so the second is likely answered from it whatever a plan put in `text`, `paths` or `kernel`; and the sample plans act on other items than the pages read. `kernel` is the bin of nearly everything computed from configuration. The builder's "Partly" is accurate; the test adds little to it.
Fix: the structural one — a plan runs with a cache handle that fills nothing shared — then assert the cache tables unchanged outright. Short of that: read the visitor's pages only after the plans, on a site whose page cache is empty, against a twin site without the plans.

### AK9 (Low; confirmed; admitted). `content.delete` checks its revision before, not inside, the deletion
`corlith-kernel/src/items.rs:546-558`.
The plan-to-commit window (which may be a person's thinking time) is closed; a save landing between the `load` and the delete is still deleted unseen. `delete_inner` already locks the rows and has them in hand (`corlith-entity/src/service.rs:712-720`): compare the revision there. Also `Restore.keep_status` is switched by `expected.is_some()` (`access.rs:2067-2070`), tying two unrelated decisions; the web API's revert still restores the revision's published state.

### AK10 (Low; confirmed). Fixes without a proving test (AGENTS rules 4 and 11)
- AJ14 (card trim order, `cards.rs:1564-1569`) and AJ17 (`governance/mod.rs:2026-2033`): no test.
- AJ2: the card branch (`cut`, `trim_anchors`) is exercised by no new test, and the "other direction" its doc comment promises (a young row of a real kind still counts) is not asserted (`tests/forty_third_review.rs:219-262`).
- AJ5: the retry case is argued, not provoked.
- AJ7: tested on `items::delete`, not through `content.delete` on a front; a tool that stopped calling it would pass.
- AJ3: see AK7.

### AK11 (Info). AJ5's key is tied to its revision by the log's English text
`keys.rs:224-244`. `Keying::log_for` is both what a person reads and the join key. It works; a save of the task writing the same log for the same type (a creation) would take the key. `saved_with` runs after the commit, so it reports a missing key but cannot prevent one, and it answers an internal error for a save that did succeed if a person re-keys the item in between. Whether a save of a staged type writes its revision with the given log (and so gets its key) was not followed. The reviewer's original suggestion — the key as a parameter of the save — remains the sound form.

### AK12 (Info). Migration `0007_revision_place_unique`
`corlith-entity/src/schema.rs:309-324`. Rows with `NULL` places do not collide on Postgres (default `NULLS DISTINCT`), MySQL, MariaDB or SQLite: correct as written. On data that already holds two revisions at one place the index creation fails and the site does not start, with the database's raw error and no command to find or repair the fork; a pre-check naming the item would make that a diagnosis. Related upgrade note: trim records written before this change carry no `destroyed` list, so a card trimmed before the upgrade whose old head an anchor names reports `Unanchored` afterwards (unreleased code, hence Info).

### AK13 (Info). A released key leaves no trace of the item it named
`keys.rs:186-203`. The release deletes the retired row and records the type and key, not the item that held it. Stored references are ids today (a menu link's `key:` is resolved in the plan, `tools/menus.rs:252-264`), so nothing dangling resolves to the next holder yet. Before keys are read from configuration, the record needs the former holder and the release needs a check of what still names the key.

### AK14 (Info). Small things in the stuck rule
`follow_ups.rs:733-760`: two queries with two readings of the database clock, so a row at the boundary is counted young and stuck at once. `corlith-cli/src/audit.rs:61-67`: the stuck error returns before any break is printed, so one old row hides the breaks behind it. `revisions::verify` does not carry out waiting rows itself; it relies on the start having done so.

**Vocabulary and attribution.** No added line uses another system's name or the terms listed in the brief; the three commits carry a sign-off and no AI or session trailer.

## AJ1–AJ21

| Id | Status | Test fails without guard? | Judgement |
|---|---|---|---|
| AJ1 | Closed | Yes | Every anchor read and held; cost is AK5 |
| AJ2 | Partly | Yes for the article case; card branch untested | Trim switch-off closed; forged rows still carried (AK3); AK10 |
| AJ3 | Closed, not at the sink | Only with both refusals removed | Admission accurate; AK7 |
| AJ4 | Closed for the blocked queue; new loss | Yes | AK4, AK14 |
| AJ5 | Closed | Yes (nested saves); retry unprovoked | AK11 |
| AJ6 | Closed | Yes | One answer by key and id, dry and real |
| AJ7 | Closed | Yes, at the function | Not tested through a tool (AK10) |
| AJ8 | Revert closed; delete partly | Yes | Admission accurate; AK9 |
| AJ9 | Open (owner) | — | Correctly recorded, described plainly |
| AJ10 | Closed | Yes | AK6 |
| AJ11 | Partly | Bins: yes; visitor test: doubtful | Admission accurate; AK8 |
| AJ12 | Closed | Yes | |
| AJ13 | Open; worsened by AJ1's fix | — | AK5 |
| AJ14 | Fix written | No test | AK10 |
| AJ15 | Closed | Yes | AK12 |
| AJ16 | Open | — | Correctly recorded |
| AJ17 | Fix written | No test | AK10 |
| AJ18 | Open | — | Correctly recorded |
| AJ19 | Open (Info) | — | Correctly recorded |
| AJ20 | Closed as far as read | — | Documents not re-read line by line |
| AJ21 | Partly | — | The word is gone; leftovers recorded |

**Tests changed.** None removed. `a_principal_without_the_permission_is_refused_identically_everywhere` now accepts "not found" on the web and skips the command-line/web envelope comparison for a tool not offered on the web; `every_tools_plan_changes_nothing` lets a tool not offered on the caller's front refuse its plan (purity still asserted); `a_key_needs_its_permission_is_unique_and_is_never_reused` expects the new refusal. Each follows from the new operator-only tool or the changed behaviour; no access or refusal assertion was dropped.

## Verdict: go with conditions

Before this tree goes to `main` (whose tool surface today is the first slice, and where the interim rule keeps tokens from every tool declared destructive):
1. **AK1** — a decision in flight when the bus closes denies; with its test.
2. **AK2** — the doc comment in `context.rs` and ARCHITECTURE say what a closed bus does (refuses saves, denies access, drops notifications); and either the application's drop stops running job handlers or the gap is an open item the owner has accepted.
3. **AK4** — `content.record_invalid` keeps the row's own summary and actor.
4. **AK7, AK10** — a test that isolates the commit-side key refusal; tests for AJ14 and AJ17, or their status changed to unverified.

Before a token's or agent's content changes are relied on as audited: AK3 stated in the guides; AK5 with AJ13.
Before the first release: AK6, AK8 with AJ11, AK9, AJ9's decision, AJ16, AJ18, AK12's pre-check, AK13 before keys are read from configuration.

## The owner decisions

- **AJ9 (may tokens blank, revert, hide or publish).** Blanking and reverting are recorded and a person restores them from the history: acceptable for the interim, provided the documents say tokens are refused "the tools declared destructive", not "every destructive change". The two with outward effect deserve more: `content.publish` of an unstaged type puts unreviewed text in public at once, and `menu.update` can point an existing public link at another site. Until the approval inbox exists, both should need a person, or a separate permission a token's scope must name.
- **The restricted key tools.** Agree with all three as declared. Add the in-transaction refusal (AK7) and the former holder in the release record (AK13).
- **Background work meeting a closed bus.** Closing the bus deterministically with the application is a reasonable rule, but it is only "refused and retried at next start" for work that fails on it. Make the access layer answer an error on a closed bus and stop job handlers when the application goes; as built it is safe by call order, not by structure.

## Not examined

- No build, test or migration on any backend; no behaviour was observed. The mutation checks the builder reports were not repeated.
- `docs/ARCHITECTURE.md`, the guides and the Fluent catalogues beyond a vocabulary scan of the diff and the passages quoted here; AJ20's corrections were not re-read against the code.
- `stage_revert` / `stage_save` with an expected revision, and whether a staged type's keyed save writes its revision with the keying's log.
- Whether configuration import normalises a menu document (AK6) and whether the test application caches visitor pages (AK8).
- `check_new_targets`, the menu tools' `update` path beyond `resolved`, `corlith-kernel/src/api/tools.rs`, the agent route, `Invoker::person_present` implementations (unchanged in this range).
- The cache crate's invalidation handlers, the editorial scheduler and the search query path: what each loses when a `saved` notification is dropped was inferred from the registrations, not followed.
- `governance::Recorded` and how `by` becomes an actor; the audit chain's witness.
- `tests/lifecycle.rs` and every other test that drops applications, against the new owner.

**This is an agent review; human review of the security-critical kernel changes it covers remains outstanding.**

## Status of AK1–AK14 (builder, 2026-12-28)

Written by the builder of the fixes, not by a reviewer: every line is **written, awaiting
independent verification**. New tests are in `crates/corlith-kernel/tests/forty_fourth_review.rs`,
`crates/corlith-kernel/tests/plugin_security.rs` (`a_bus_closing_during_a_decision_is_no_decision`),
`crates/corlith-kernel/tests/jobs.rs` (`dropping_the_application_stops_its_running_handlers`),
`crates/corlith-core/src/hooks.rs` (`a_checked_dispatch_fails_once_the_bus_closes_between_dispatches`),
`crates/corlith-kernel/src/keys.rs` (`ak7_…`) and `crates/corlith-cli/tests/tools.rs`
(`aj7_a_tools_refused_deletion_names_no_referrer`, the reworked
`a_privileged_plan_changes_no_visitors_answer`, AK13's assertion in `aj3_…`).

| Id | Status | Fix | Test (a direction each way) |
|---|---|---|---|
| AK1 | Fix written | One primitive on the bus, `HookBus::dispatch_checked`: the closed flag is read after the handlers are copied (`close` sets it and drops the handlers under one write lock), so a bus that closed before the question or between two scopes is an error. Used by the access hooks (`hooks_allow`), field access (`hooked_fields`) and the file scan (`media/scan.rs`) | `a_bus_closing_during_a_decision_is_no_decision` (a first-scope handler closes the bus: access and field access answer an error; not closing: allowed, fields shown); `a_checked_dispatch_fails_once_the_bus_closes_between_dispatches` |
| AK2 | Fix written | A closed bus is an error, not a denial, for the access layer (`hooks_allow` returns `Result`; every caller propagates it) and field access; `paths/generated.rs` (an alias handler's address) fails rather than writing the unaltered alias; a menu whose title handlers are gone is not shown (`paths/layout.rs`); `after_save` and deletions' notifications on a closed bus are logged as errors (`corlith_entity::hooks::notify`); dropping an `App` cancels its worker (`Worker::cancel`: running handlers stopped, jobs handed back). `context.rs`, the hook bus's module docs and ARCHITECTURE ("A closed bus") say what a closed bus does to each kind of call. Not made durable: the lost notifications (ROADMAP open item) | `a_closed_bus_denies_access_decisions` now asserts an error, not `unwrap_or(false)`; `dropping_the_application_stops_its_running_handlers` (other direction: `shutdown_lets_a_running_job_finish_within_the_grace_period`) |
| AK3 | Documented, not fixed | The self-hosting guide ("What someone who can write the database can still forge"), the agents guide and ARCHITECTURE state what a forged waiting row still buys; authentication of waiting rows is a ROADMAP open item | — |
| AK4 | Fix written | A row of an action this release does not know is not selected by the runner: it waits for a release that knows it (stuck after ten minutes, failing the check); a row whose author cannot be read is carried as `content.record_invalid` with the row's summary and author under `unverified`, each bounded to 8 KiB | `aj4_an_unreadable_record_is_carried_as_what_it_is` (rewritten: the newer release's row stays waiting; the garbled row's summary and author are in the record; the record behind both is carried) |
| AK5 | Designed, not built | With AJ13 in ROADMAP Open items: verifier memory bounded by distinct anchors, a prune that keeps every record's digest checkable | — |
| AK6 | Fix written | `save_menu_over` compares the stored document parsed as a menu with the menu read | `ak6_a_menu_stored_without_defaulted_members_takes_a_change`; AJ10's test is the other direction |
| AK7 | Fix written | `Keying.replace`: the keys step, under the key's row lock in the save's transaction, refuses to retire a key the item has unless the keying is the re-key tools' | `ak7_only_a_rekey_retires_a_key_at_the_sink` (refused whole, key kept; a re-key retires it) |
| AK8 | Partly | The visitor test reads only after every plan (the page cache cold), with plans that read and would change the very item it reads, and compares with the answers computed afresh after every cache is cleared. Not done: a plan's cache handle that fills nothing shared, narrowing `PLAN_MAY_FILL` (open item) | `a_privileged_plan_changes_no_visitors_answer` |
| AK9 | Fix written | `EntityService::delete_expecting`: the expected revision is compared in `delete_inner` with the rows locked; `items::delete` names a stale revision as such; `revert_against` takes `keep_status` apart from `expected` | `ak9_a_deletion_is_held_to_its_revision_inside_its_transaction` (a `before_delete` handler saves in the gap: conflict, nothing deleted; held to the new revision: deleted) |
| AK10 | Partly | Tests written for AJ2's card branch and a young record counting (`aj2_a_card_trim_excuses_what_it_cut_and_a_young_record_counts`: the young-record half asserts only when the runner has not carried the row first), AJ7 through `term.delete` on two fronts, AJ14 (`aj14_…`), AJ17 (`aj17_…`), AJ3 at the sink (AK7). AJ5's retry case is not provoked: marked **unverified** in the forty-third review's table | as listed |
| AK11 | Open (Info) | ROADMAP Open items | — |
| AK12 | Open (Info) | ROADMAP Open items (a pre-check and repair path for the unique index; old trim records) | — |
| AK13 | Fix written | The release's record names the item that held the key (`former_item`) | `aj3_a_key_is_replaced_by_a_person_and_released_by_the_operator` asserts it |
| AK14 | Fix written | `waiting_records` splits young from stuck against one reading of the database's clock; `audit verify --content` lists every break before it fails, and names every problem in one error | No test of its own (the content-check tests keep passing) |

AJ9: not changed (owner decision); the reviewer's advice is recorded beside its open item in the
ROADMAP.

**Mutation checks (builder, SQLite).** Each guard reverted alone, its test run: AK1 (the access
hooks dispatched unchecked; field access dispatched unchecked; `dispatch_checked` without its
check), AK2 (a closed bus read as a denial; the application's drop not cancelling its worker),
AK4 (the invalid record without the row's data), AK7 (the step retiring a key for any keying),
AK9 (no revision check inside the deletion), AK6 (menus compared as stored text): each test
failed. Removing only the runner's filter on known actions (AK4) is not caught: the loop also
leaves an unknown action's row in place, so the filter's own work — that such rows never fill a
batch — has no test. AK8's rework and AK13, AK14 were not mutation-checked.
