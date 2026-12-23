# Forty-third security review — `git diff f5a8fcb..7f8ddc5` (branch `foundation`)

**This is an agent review.** It was made by an automated reviewer that wrote none of this code. Human review of these security-critical kernel changes (the content tools, the save record, the outbox, stable keys) remains outstanding and is not replaced by this document.

**Nothing was executed.** No cargo, test, build, migration or Docker command was run and no file in the repository was written. Everything is from reading the tree at `7f8ddc5`. "Would fail without the guard" is judged by reading the test against the code. The builder's tables, commit messages and comments were treated as claims. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.** *Confirmed*: the path was followed in the source. *Plausible*: the path exists, but whether it happens depends on runtime behaviour not observed.

## Summary

- No finding lets a web or agent caller gain authority or read an item's content it may not view. The tools go through `admit`, `corlith_kernel::items` and the entity access layer; no tool body reaches storage another way. Attribution (tool, token, front) comes from the bound actor only; no input chooses it. The interim rule holds on all three fronts for the four tools declared destructive.
- The record of a save is still weaker than the documents say. AI1 and AI7 are only partly closed: the daily heads record accepts whatever it finds (AJ1), and one trim record or one waiting outbox row switches an item's anchors off (AJ2). The "at most a day" statement in three documents is false.
- The interim rule classifies by tool name, not by effect. A token can permanently retire a stable key through `content.update` (AJ3), and can reach takedown equivalents (AJ9).
- Two places where a tool tells a caller more than the web API does: a deletion's conflict message (AJ7) and key resolution in menu links (AJ6).

**Counts:** 0 High, 4 Medium (AJ1–AJ4), 14 Low (AJ5–AJ18), 3 Info (AJ19–AJ21).

## Findings

### AJ1 (Medium; confirmed). The daily heads record launders a rewrite
`corlith-kernel/src/revisions.rs:619-637` (`anchors.last()` only), `:311-368` (`anchor_heads`), `:591-595`.
A database writer rewrites an unpublished item's history with recomputed hashes, or cuts its tail. If no `audit verify --content` runs before the next `content.anchor_heads` job (at most 24 h), the job records the rewritten head as the newest anchor and the check passes for good. Older `content_heads` rows are kept but never read; `anchor_heads` does not check descent from the previous anchor. `docs/guide/self-hosting.md`, `docs/guide/command-line.md` and the ROADMAP say the blind spot is a change "after the last record naming the item — at most a day"; it is any change, of any age, to an item no publication record names.
Fix: verify every anchor (its revision and hash must still be in the item's chain unless a recorded trim or deletion covers it), or have `anchor_heads` verify descent and record a break instead of a fresh head. Correct the three documents. Test: rewrite, anchor again, expect a break.

### AJ2 (Medium; confirmed). One trim record, or one waiting row, switches off every anchor check for an item
`revisions.rs:596` (`if !found.trimmed.contains(&item)`), `:529-533` (waiting rows count as recorded), `paths/follow_ups.rs:693-706`.
Any `content.revisions.trim` record for an item excuses every publication and heads anchor of that item, for ever. Cards past five revisions therefore have no anchoring. A database writer gets the same for any item by inserting one `content_records` row (trim, item X, a `newest_hash` of their choosing): X's rewrite verifies, and the runner carries the forged row into the audit chain as a genuine record naming whatever actor the row says.
Fix: a trim excuses only revisions older than the place it cut at (carry the place or hash in the record); accept trims only for the types that trim; a waiting row excuses nothing once older than a short bound.

### AJ3 (Medium; confirmed). A token can permanently retire a stable key: an irreversible change classified `write`
`corlith-kernel/src/tools/content.rs:711-726`, `:756-759` (`set_key` on `content.update` / `term.update`); `tools/site.rs:493-508`, `:653-693`; `keys.rs:196-206`, `:225-239`.
`content.update --set-key b` on an item whose key is `a` retires `a` for ever; nothing in the site releases a retired key (the ROADMAP says so). By the project's own definition ("what it removes or replaces cannot be had back from the site itself") this is destructive, yet it is a `write`: offered to agents and run for a token holding `content.set_keys`. Scenario: an agent steered by text in content re-keys `page/home`, `page/about`; every content file and, once keys are read from configuration, every piece and menu link naming those keys is dangling, and no tool or command restores them. The same account can burn any free name in a type by setting and replacing it on one item.
Fix: changing or removing an existing key is a tool of its own, destructive (person present, confirmed, not on the agent front); giving a first key to an item may stay a write. Add the operator's release command before keys are read from configuration.

### AJ4 (Medium; confirmed). A content record the runner cannot carry blocks the queue for ever, silently
`paths/follow_ups.rs:660-688` (an unknown action or an undecodable `by` fails the batch; the same oldest row is read next time), `:420-442` (`stuck()` reads `path_follow_ups` only); `revisions.rs:529-533`.
One bad row (written by a newer release during a rollback or a rolling upgrade, or by hand) stops every later deletion, publication and trim from reaching the audit log. `audit verify --content` stays green because waiting rows count as recorded, and `content_records` is not append-only, so the waiting rows can later be deleted and the records are gone. Order and exactly-once are otherwise sound: the record and the row's removal are one gate transaction, rows are taken oldest first.
Fix: carry a bad row as an explicit "invalid content record" audit record (or skip and report it); include `content_records` in `stuck()` and `db check-paths`; the content check fails on rows waiting longer than `STUCK_AFTER`.

### AJ5 (Low; structure confirmed, trigger plausible). The key of a save can be dropped, or written in another transaction, while the revision's log says it was set
`keys.rs:161-165` (`slot.lock().take()`), `:166-181`; `corlith-entity/src/service.rs:338-344` (`write` retries a transaction on a deadlock or serialization failure), `storage.rs:347-349`, `:751-757`.
The keying is taken out of its task-local slot the first time any entity transaction of the task reaches its before-commit step. (a) If that attempt then loses a lock conflict (the key insert itself is a likely place), the retry finds the slot empty and commits the save **without** the key; the tool answers `key` among its changes and the revision's log, covered by its hash, says "Created with the key …" / "Key set to …". (b) For an update (`item: Some(id)`) the step does not check that the transaction wrote that item: a save nested earlier in the same task (a plugin's `before_save` handler saving another item) takes the keying and commits the key in its own transaction, so the key stays if the outer save then fails. For a create, such a nested save fails with an internal error.
Fix: the key is a parameter of the save (or the step reads the slot without emptying it and requires `written` to contain the keyed item). Test: fail the first attempt after the step; a nested save before the keyed one.

### AJ6 (Low; confirmed). `key:<type>/<key>` in a menu link tells a hidden item from none
`tools/menus.rs:238-258`, `:547-560`; `tools/site.rs:237-245`; `paths/changes.rs:579-631`.
`resolved` turns a key into an id with no view check. A key that names nothing answers `not_found` in the plan; a key naming an item the caller may not view passes the plan (a dry run says "would be added") and is refused only by the gate at commit with a validation error on `links.<id>`. A holder of `menus.administer` who may see the type learns which keys exist among items it may not view, contrary to ARCHITECTURE's "one answer". The dry run also promises what the commit refuses (the ROADMAP notes only that part).
Fix: resolve through `items::viewable`, and run the gate's target check in the plan; one answer for all three cases.

### AJ7 (Low; confirmed). `content.delete` / `term.delete` pass on a conflict message the web API masks
`tools/site.rs:762-778`; `corlith-entity/src/service.rs:842-858`; `corlith-kernel/src/api/handlers.rs:1439-1449`.
The web API replaces the entity crate's conflict ("entity X is referenced by entity Y (field `f`)") because it "may name referrers the caller cannot see". The tool returns it unchanged: a signed-in caller deleting through `POST /api/v1/tools/content.delete?confirm=true` learns the id of a referring item it may not view (or that a pending version references it) and the field's name.
Fix: map the conflict in `items` (one function both fronts call), as the handler does.

### AJ8 (Low; confirmed for the structure). `content.revert` is not held to the revision the plan read, and its "never publishes or takes down" is a check before the save
`corlith-kernel/src/items.rs:526-557`; `tools/site.rs:741-758`; `corlith-entity/src/service.rs:1141-1181` (`status: revision.status`, against `current.revision_id` read inside).
The revert carries no expected revision: an edit made between plan and commit is overwritten without a conflict (it stays in the history). The published state is compared in `revertible` and then restored from the revision in a later read, so a publication or takedown landing in between is undone by a tool that says it never does that. `docs/guide/agents.md` ("a change made meanwhile is a conflict, never overwritten") and ARCHITECTURE state the guarantee for every content tool. `content.delete` also takes no expected revision.
Fix: `revert_keeping` takes the expected revision and the published state to keep; the tool passes what its plan read.

### AJ9 (Low; confirmed; owner decision). The interim rule is by tool name: takedown equivalents are open to tokens
`tools/content.rs:711-726`, `:889-904`, `:1222-1237`; `tools/menus.rs:175-184`.
`content.unpublish` is destructive because "a takedown is a change a person must approve". A token can still blank a published item's title and values with `content.update`, restore an empty early revision with `content.revert`, hide a link with `menu.update --disable`, or point an existing link at another site's URL. Each is recorded and can be undone by a person (revisions; `menu.update` records before and after). `content.publish` by a token puts an unreviewed item of an unstaged type in public at once. None is a bypass of a check; the classification is what the owner should confirm, since "refused every destructive tool" reads as stronger than it is.

### AJ10 (Low; confirmed). Menu changes are read-modify-write with no version
`tools/site.rs:801-809`; `paths/changes.rs:539-570`; `paths/mod.rs:712-753` (read through the cache).
Two `menu.*` calls at once each read the menu and save the whole tree; the later one silently removes the other's link, as a `write`. `tools/menus.rs:8-9` says "a change made meanwhile to another link is kept". The ROADMAP records the lost update; the module's doc does not.
Fix: the gate's save takes the document version the change was computed from, under its lock.

### AJ11 (Low; confirmed). The purity test's narrowing lets any cache bin be filled, and never compared values
`corlith-cli/tests/tools.rs:809-830` (`FILLED_BY_READS`, keys only).
The entries read are not viewer-dependent (rendered text is keyed by format and a hash of the text; `menus`, `doc:`, alias lookups hold stored data), so no poisoning was found. What the test can no longer see: a plan that stores something computed with the caller's rights under a key without the viewer (`themes/placements.rs` was not read), and a dry run filling the shared render cache with text never saved. A changed value was never visible to it, before or after.
Fix: an allow-list of bins or key prefixes a plan may fill, and a test that a plan run as a privileged caller changes no answer an anonymous read then gets.

### AJ12 (Low; confirmed). The baseline's rows are not checked against their digest once a second anchor exists
`revisions.rs:619-637`. Raise `unhashed` in the baseline row of an item, null its hashes, wait for the next anchor (AJ1): the AI7 downgrade is invisible. Fix with AJ1.

### AJ13 (Low; confirmed). `content_heads` grows without bound; the anchor and the start are expensive
`revisions.rs:311-368`, `:350`. One row per item per day for ever; `anchor_heads` loads every revision of every item, bodies included, one query per item; `anchor_at_start` runs in the application's build behind an unbounded wait for the gate; the check re-reads the four actions' whole log per breaking item. Fix: an aggregate query, a prune, a bounded wait.

### AJ14 (Low; plausible). The card trim still chooses "old" by id — `cards.rs:1557-1572`. With a clock that went back it can remove the chain head. Order by place.

### AJ15 (Low; confirmed). `entity_revisions.seq` has no unique index — `corlith-entity/src/schema.rs` (`0006_revision_place`). Assignment under the row lock is sound on the four databases today (every path writes the item's row before reading the head; existing rows keep NULL and the first new revision takes place 1 after the newest by id). A unique index on `(entity_id, seq)` would make a future path that skips the row write fail instead of forking.

### AJ16 (Low; plausible). The sink skips any revision that carries a stage — `revisions.rs:155`. If a type stops being staged and its items keep `stage`, later publications write no record. Skip only when the transaction wrote a stage-move record.

### AJ17 (Low; confirmed). A plugin's publication is recorded as a plugin named `plugin` — `governance/mod.rs:1971`, `:2026-2030`. A made-up id that a real plugin could have. Carry the plugin's id in the attribution, or record none.

### AJ18 (Low; confirmed). An item's history is unbounded and read whole
`tools/site.rs:354-370`; `items.rs:540`; `tools/content.rs:1155-1190`. `content.revisions` has no page and loads every revision with its field bodies to answer summaries; `content.revert` does so in plan and commit. A token may save an item any number of times (256 KiB per field); each later call reads it all. Fix: a summaries query without bodies, a page, and a cap or trim policy.

### AJ19 (Info). Keys: `key_for` answers "taken" or "retired" for keys of items the holder of `content.set_keys` may not view (`tools/site.rs:467-489`); two creations racing for one key end in the primary key's database error, not a conflict (`system.rs` `0010_entity_keys`). `key:<key>` as an item's id is checked by `viewable` after resolving, one answer: no oracle there.

### AJ20 (Info). Documents ahead of the code: ARCHITECTURE "Fields at run time" says a reference value may be `key:<type>/<key>` (only menu links and ids resolve keys) and calls the input map `fields` (it is `values`, while errors and changes are keyed `fields.<name>`); the claims named in AJ1, AJ6, AJ8, AJ10.

### AJ21 (Info). Vocabulary and tests: the word "node" (of the token tree) in `governance/api_tokens.rs:579-580`, `tests/forty_second_review.rs:104` and the review's status table; no other prohibited term, other system's name or AI attribution in the added lines, and every commit carries a sign-off and no AI or session trailer. `ai3_a_dropped_request_loses_no_record` never drops a future; AI15 has no test; `chain.rs:239-241` still says "by id"; a trim wakes no runner; a `mod` made by a macro still escapes the scan.

## AI1–AI18

| Id | Status | Test fails without guard? | Reason |
|---|---|---|---|
| AI1 | **Partly** | Yes, for what it tests | Publication records and the latest heads are checked; AJ1, AJ2, AJ12; documents understate |
| AI2 | Closed | Yes | Recorded at the sink, unconditionally |
| AI3 | Closed in structure | Yes | Row in the change's transaction, carried exactly once; AJ4 |
| AI4 | Closed | Yes | Place under the row lock, covered by the hash; AJ14, AJ15 |
| AI5 | Open by design; deadline closed | Yes | Records corrected |
| AI6 | Closed | Yes | `for_record` sets `no_authority` |
| AI7 | **Partly** | Yes | Defeated by AJ12 with AJ1 |
| AI8 | Closed | Yes | Strings and numbers tagged; every column and the place covered; no ambiguity found |
| AI9 | Closed, residuals | Yes | AJ16, AJ17 |
| AI10 | Closed | Yes | |
| AI11, AI12 | Not fixed (disclosed) | — | |
| AI13 | Partly (disclosed) | — | |
| AI14 | Closed, small residue | Yes | AJ21 |
| AI15 | Mostly closed, untested | No test | Waiting rows as recorded opens AJ2, AJ4 |
| AI16, AI18 | Open (owner) | — | |
| AI17 | Documented | — | |

**Tests changed.** `content_record.rs` now expects `Downgraded` beside `Unhashed` (not weakened). `tools.rs`: `carried({"type":"object"})` flipped to accepted for the `values` map (a parity check, loosened on purpose); a tool that saves revisions may declare no audit action; the purity narrowing is AJ11. No access or refusal assertion was removed.

## AH5, AH6, AH8–AH10
AH5 **open** (correctly recorded; the witness has a deadline). AH6 **closed** by AI6. AH8 **partly** (AI11, AI12 unfixed). AH9 **closed** by AI10. AH10 **closed**, with the macro residue.

## Verdict: go with conditions

Before `main`:
1. **AJ3** — changing or removing an existing key is not a `write` for tokens and agents.
2. **AJ5** — a save never commits without the key its revision's log names.
3. **AJ7**, **AJ6** — the deletion's conflict masked; menu keys resolved through the view check.
4. **AJ1, AJ2 as far as the documents** — remove "at most a day"; say that a re-anchored rewrite and any trimmed item are not detected. **AJ8, AJ10 as far as the documents** — stop claiming a conflict for `content.revert` and kept changes for `menu.*`.

Before a token's or an agent's content changes are relied on as audited (the forty-second review asked for AI1 before the tools were built; they were built with it partly closed): AJ1, AJ2, AJ4, AJ12 in code; AJ8.
Before the first release: AJ9's decision, AJ10, AJ11, AJ13–AJ18.

## The six owner decisions
1. **Menus one link at a time** — agree; add a version to the save (AJ10) and note that `menu.update` can hide or retarget a link (AJ9).
2. **Input map named `values`** — acceptable (`--fields` is taken on the command line), but key errors and changes the same way, or say plainly that `fields.<name>` names a member of `values`.
3. **`term.create` makes published terms** — consistent with typed-in terms and with `content.publish` being a token's write; it must follow if publishing is ever kept for a person.
4. **Purity-test narrowing** — only with an allow-list of what a plan may fill (AJ11).
5. **Plugin publications naming no plugin id** — not as built: the record names a made-up plugin `plugin` (AJ17).
6. **Retired keys never reusable** — a sound default, but only with an operator's release and with retiring a key kept from tokens and agents (AJ3).

## Not examined
- No build, test or migration on any backend; no behaviour was observed.
- `corlith-kernel/src/api/tools.rs` and the agent route beyond their one changed line (unchanged in this range; the marking in `corlith-tools/src/agent.rs` was re-read: output and refusals are both enclosed, `structuredContent` is unmarked as documented).
- `stage_create` / `stage_save`, `load_latest`, `hidden_revisions`, `display::offer` and `apply_offer`, `entities.check_draft` (which references a draft may name), `viewable_versions` and a disabled language in `language`.
- The admin's term forms compared with `term.create` / `term.update` beyond the hierarchy hook; public menu rendering of links to items a visitor may not see (stored by id as before; not changed here).
- The `placements` and layout cache keys; whether plans render text; cache eviction.
- `docs/guide/tool-commands.md` beyond a search; the Fluent catalogues; the media crate; `Governance::lock_for_records`; the hardened role's grants on the new tables; non-default isolation levels.
- Part 1's code was read by a second instance of this reviewer; its three Medium claims were checked against `revisions.rs:529-637` and `follow_ups.rs`.

**This is an agent review; human review of the security-critical kernel changes it covers remains outstanding.**

## Status of AJ1–AJ21 (builder, 2026-12-28)

Written by the builder of the fixes, not by a reviewer: every line is **written, awaiting
independent verification**. Tests are in `crates/corlith-kernel/tests/forty_third_review.rs`
(`aj1_…`, `aj2_…`, `aj4_…`, `aj7_…`, `aj8_…`, `aj10_…`, `aj12_…`, `aj15_…`),
`crates/corlith-kernel/src/keys.rs` (`aj5_…`) and `crates/corlith-cli/tests/tools.rs` (`aj3_…`,
`aj6_…`, `a_privileged_plan_changes_no_visitors_answer`, and the changed purity, key and
interim-rule tests).

| Id | Status | Fix | Test (a direction each way) |
|---|---|---|---|
| AJ1 | Fix written | `revisions::verify` reads **every** `content.heads` record: each anchor's revision and hash must still be in the item's chain; descent from an earlier anchor is therefore checked whenever a later one is taken | `aj1_a_rewrite_anchored_again_still_breaks` (rewrite, anchor again, break; an untouched item anchored twice verifies) |
| AJ2 | Fix written | A trim record lists the revisions it cut (`destroyed`); an anchor's missing revision is excused only if a trim of a type that trims (`cards::CARD`) lists it, and only such a trim's hash may start a history; a waiting row older than `STUCK_AFTER` counts as recorded no longer | `aj2_a_trim_excuses_only_what_it_cut` (a forged trim of an article excuses nothing; an old row is counted stuck) |
| AJ3 | Fix written | `content.update`/`term.update` give a first key only (`set_key` on an item with another key is refused, in the plan and at the commit); `content.rekey`/`term.rekey` are destructive (person present, confirmed, refused to tokens, not on the agent front); `content.release_key` (command line only, operator only, confirmed, recorded `content.key_release` in the gate's transaction) | `aj3_a_key_is_replaced_by_a_person_and_released_by_the_operator`; `a_key_needs_its_permission_is_unique_and_is_never_reused`; the interim-rule test now covers both rekey tools |
| AJ4 | Fix written | A row the runner cannot read is carried as `content.record_invalid` (system, the row's id, item, the action named, why) and removed, so the rows behind it are carried; `paths::stuck` lists `content_records` older than `STUCK_AFTER` (kind `record`, so `db check-paths` shows them); `audit verify --content` fails on them | `aj4_an_unreadable_record_is_carried_as_what_it_is`; the stuck part of `aj2_…` |
| AJ5 | Fix written | The keys step reads the task's keying without emptying it and writes the key only in a transaction that wrote **the** revision whose log names it (of that item, for a change); a save then checks the item holds the key (`keys::saved_with`) | `aj5_a_key_is_written_only_with_the_revision_that_names_it` (another save of the task writes no key and leaves the keying; the keyed save writes it) and `aj5_a_key_goes_to_the_created_item_its_log_names` (a creation: another new item of the type made first in the task gets no key). The retry case follows from the slot never being emptied; it is not provoked by a test: **unverified** (forty-fourth review AK10) |
| AJ6 | Fix written | `menus::resolved` resolves a key or an id and checks, in the plan, that the caller may view an original of the right kind: one `not_found` for none, another kind and hidden | `aj6_a_menu_link_to_a_hidden_item_answers_as_none` (hidden and absent, by key and by id, dry run and real: one answer; once published, linked) |
| AJ7 | Fix written | `items::delete` / `items::masked_deletion`: one function for the web API and the tools | `aj7_a_refused_deletion_names_no_referrer` |
| AJ8 | Fix written | `EntityAccess::revert_against` and `corlith_entity::Restore`: the revert is made against the revision the plan read and keeps the item's published state in the same save; `content.delete` is held to the revision read (`items::delete`: checked just before the deletion, not inside its transaction — a residue) | `aj8_a_revert_and_a_deletion_are_held_to_the_revision_read` |
| AJ9 | Owner decision | Not changed; recorded in ROADMAP Open items, described plainly | — |
| AJ10 | Fix written | `paths::save_menu_over`: the gate's save compares the stored menu document with the one the change was computed from, under its lock; the menu tools use it | `aj10_a_menu_save_is_held_to_the_menu_read` |
| AJ11 | Partly | The purity test's cache fills are held to an allow-list of bins (`text`, `paths`, `kernel`; never `pages`); entries are stored under a hash of their key, so kinds within a bin cannot be told apart by the test; a new test checks that every tool's plan and dry run as the operator changes no answer a visitor gets | `every_tools_plan_changes_nothing`, `a_privileged_plan_changes_no_visitors_answer` |
| AJ12 | Fix written | Every heads record's rows are held to its digest, the baseline's included | `aj12_the_baseline_is_held_to_its_digest_after_a_later_anchor` |
| AJ13 | Open | Recorded in ROADMAP Open items | — |
| AJ14 | Fix written | The card trim orders by place in the chain (`seq`, then id for revisions without one) | `aj14_the_card_trim_chooses_by_place_not_by_id` (forty-fourth review AK10, `tests/forty_fourth_review.rs`) |
| AJ15 | Fix written | Entity migration `0007_revision_place_unique`: a unique index on `(entity_id, seq)` | `aj15_a_place_in_a_chain_is_taken_once` |
| AJ16 | Open | Recorded in ROADMAP Open items | — |
| AJ17 | Fix written | A plugin publication whose attribution carries no plugin id is recorded as the system's through the source `plugin`, never as a made-up plugin `plugin` | `aj17_a_plugin_publication_without_an_id_names_no_plugin` (forty-fourth review AK10) |
| AJ18 | Open | Recorded in ROADMAP Open items | — |
| AJ19 | Open (Info) | Recorded in ROADMAP Open items | — |
| AJ20 | Fix written | ARCHITECTURE corrected: a field's reference value is an id (keys only where an item's id is asked for and in menu links); the input map is `values` and its errors are keyed `fields.<name>`; AJ1, AJ6, AJ8, AJ10's claims now match the code | — |
| AJ21 | Partly | The word replaced by "entry" in `governance/api_tokens.rs`, `tests/forty_second_review.rs` and the forty-second review (its finding and status table); `chain.rs`'s "by id" corrected. Open: a test that drops the deletion's future, a test for AI15, a trim waking the runner, the macro-made `mod` (ROADMAP) | — |

The "at most a day" statement is removed from `docs/guide/self-hosting.md`,
`docs/guide/command-line.md`, ARCHITECTURE and the ROADMAP: what remains undetectable is revisions
saved after the last record naming their item, until a record names them.

**Mutation checks (builder, SQLite).** Each guard reverted alone, its test run: AJ1 (only the latest
anchor read), AJ12 (only the latest digest held), AJ2 (trims accepted for every type), AJ2/AJ4 (old
waiting rows counted as recorded), AJ4 (an unreadable row failing the batch), AJ5 (the keying
emptied by the first transaction; the log not matched — caught by the creation test), AJ6 (no view
check in the plan), AJ7 (the conflict passed through), AJ8 (the revert not held to the revision
read), AJ10 (the menu not held to its base): each test failed. AJ3: the plan's and the commit's
refusals back each other; removing both fails `aj3_…`. The bus-owner fix: reverting
`context.rs` fails `a_background_holder_does_not_keep_the_bus_open`.
