# Forty-second security review — `git diff 9d7ab57..34fad3b` (branch `foundation`)

**This is an agent review.** It was made by an automated reviewer that wrote none of this code. Human review of these security-critical kernel changes (the authority gate, the tool executor, the token tree, the revision record) remains outstanding and is not replaced by this document.

**Nothing was executed.** No cargo, test, build, migration or Docker command was run; no file in the repository was written. Everything below comes from reading the tree at `34fad3b` with `git diff`, `grep` and file reads. Whether any test passes, and whether any recorded mutation fails as the builder's table says, was not observed. The builder's status table, commit messages and comments were treated as claims.

**Scope.** `dad68ac` (fixes for the forty-first review's AH1–AH12) and `6bd2d4b` (who made each revision, a per-item hash chain, `audit verify --content`, four new audit actions, the admin revision page). Paths are relative to `crates/` unless they start with `docs/` or `frontend/`.

**Labels.** *Confirmed by reading*: the code path was followed in the source. *Plausible*: the path exists in the source, but whether it happens depends on runtime behaviour not observed (timing, a store's or a server library's behaviour).

---

## Summary

- The AH fixes are mostly at the invariant and their tests would mostly fail without their guards. Two are only partly closed: **AH5** (the witness cannot be reached through the real executor; its test simulates the executor instead of running it) and **AH6** (`for_record` strips the step-up, but an operator's, the system's or an unattended actor's copy still passes every gate). **AH9** leaves one hole in the sweep. **AH8** and **AH10** have residuals.
- The changed test `ae2_a_narrowed_actor_mints_nothing_wider_than_itself` did **not** lose coverage of the ceiling: both refusals it asserts are decided before the new parentage rule is reached.
- The revision record is a real improvement on what was there (nothing), and it records attribution from the actor only; no path was found where input, a plugin, a hook payload or an import sets it. But three of its stated guarantees do not hold as written:
  1. "The audit chain anchors the item chains": the verifier never reads the `content.publish` / `content.unpublish` records, and there is no head for an item's chain anywhere, so whoever can write the database can rewrite or truncate an item's history and recompute the hashes without `audit verify --content` noticing (AI1).
  2. "Whatever destroys revisions writes one audit record": the recording is opt-in per caller and silent when the caller forgot; one caller did (`cards::delete_translation`) (AI2).
  3. The records are written after the commit in the request's own future, behind an unbounded wait for the gate's lock; a client that disconnects, or a crash, leaves the destruction unrecorded, and for a card trim leaves a permanent false "tampered" break (AI3).
- No finding lets a web or agent caller gain authority. No High finding.

**Counts:** 0 High, 3 Medium (AI1–AI3), 12 Low (AI4–AI15), 3 Info (AI16–AI18).

---

## Findings

### AI1 (Medium; confirmed by reading). The item chains are anchored nowhere the verifier looks: a rewritten or truncated history verifies

`corlith-kernel/src/revisions.rs:234`–`:283` (`verify`), `:286`–`:318` (`anchors`); `corlith-entity/src/chain.rs:214`–`:263` (`verify_item`); `docs/ARCHITECTURE.md` "The record of a content save", point 4.

The chain is an unkeyed SHA-256 over columns that are all in the same table. `anchors()` reads only `content.revisions.trim` and `content.delete` records, and uses them for one thing: to excuse a first remaining revision whose `previous_hash` names something gone. Nothing reads `content.publish` / `content.unpublish` (item, revision, hash), nothing compares any revision's stored hash with a hash the audit chain holds, and no head of an item's chain is kept outside `entity_revisions`.

Attack (someone with write access to the database, which is the threat the chain exists for; the CLI test's own comment says "`entity_revisions` has no append-only guard"):

- *Rewrite.* Change revision k's title or fields, recompute `hash` for k and `previous_hash`/`hash` for every later revision of the item. `verify_item` sees a consistent chain. The publish record in the audit log still names the old hash of the published revision, and nothing compares it.
- *Truncate.* Delete the newest n revisions and point `entities.revision_id` at an older one. The chain is intact and the current revision exists. The forty-first review named this ("does not detect a rewritten tail") and made condition 4 the answer; condition 4's records are written but never verified.

So against its stated adversary the chain detects only an attacker who does not recompute hashes. `docs/guide/self-hosting.md` hedges ("only as safe as the record of what replaced or removed them"); ARCHITECTURE and the ROADMAP entry do not, and the command's help lists what it "fails" on without saying what it cannot see.

Expected fix, at the invariant: the verifier checks every audit record that names an item's revision and hash (`content.publish`, `content.unpublish`, and stage moves if they are given the hash) — the revision must exist with that hash, or a recorded destruction must cover it. And the heads need an anchor that does not depend on publication: e.g. a periodic and on-demand `content.heads` audit record holding a digest over every (item, newest revision, hash), which `audit verify --content` checks every item against (an item's newest hash must be the digest's or descend from it). Until then the documents must say plainly that the check finds accidental and naive changes, not a rewrite with recomputed hashes. Test: rewrite a published revision and recompute the chain; truncate the tail; expect a break in both.

### AI2 (Medium; confirmed by reading). Recording a destruction is opt-in and fails open; `cards::delete_translation` destroys revisions with no record

`corlith-kernel/src/revisions.rs:72`–`:80` (`destroying`: `if revisions.is_empty() || DESTROYED.try_with(|_| ()).is_err() { return Ok(()) }`), `corlith-kernel/src/cards.rs:1487`–`:1493`, `corlith-kernel/src/host.rs:437`.

The before-commit step notes a destruction only when the task runs inside `revisions::recording`. Outside one it returns `Ok` and the deletion proceeds unrecorded. The invariant ("whatever destroys revisions writes one audit record") therefore lives in each caller. Callers found:

- `EntityAccess::delete` — wrapped.
- `cards::delete_card` (account deleted, orphan sweep) — wrapped.
- `KernelHost::entity_delete` — wrapped when `self.access` is `Some`, **not** when it is `None` (`host.rs:437`).
- **`cards::delete_translation`** (`cards.rs:1489`: `ctx.cards.entities(public, None).delete(translation.id)`) — **not wrapped**. A signed-in account deleting its own card translation (needs `cards.edit_own`) destroys that translation's whole revision history with no `content.delete` record; for someone else's card there is a `CARD_CHANGE` record but still no count or newest hash.

Scenario: an account writes something into a card translation, then deletes the translation. Nothing anywhere says revisions existed. This is the "cheapest way to erase" pattern condition 2 was written against, on a self-service path. The stakes of card translations are low; the defect is that the sink does not enforce the rule, so the next deletion path added will be silent too (rule 11: the other paths to the same sink).

Expected fix: the storage's delete refuses (or records through a path that cannot be skipped) when no recorder is in scope — the default must be "recorded or refused", never "silently not". Best combined with AI3's outbox: `Destructions::deleting` writes an outbox row in the deleting transaction unconditionally, and who acted is read from `author_of`/the scope if present, else recorded as unknown. Test: every public function that deletes an entity (enumerate them, as the step-up coverage table does) leaves exactly one `content.delete` record per item.

### AI3 (Medium; plausible for the cancellation, confirmed by reading for the structure). The audit records of destruction and publication are written after the commit, in the request's future, behind an unbounded wait for the gate

`corlith-kernel/src/revisions.rs:109`–`:140` (`recording`), `:142`–`:158` (`record`: `governance.lock_for_records()`, which is `Governance::lock()`, no limit), `:182`–`:212` (`record_publication`); `corlith-kernel/src/access.rs:1977`–`:1984`; `corlith-kernel/src/api/handlers.rs:1659`–`:1684`.

The builder states the gap as "a record that cannot be written is logged and the change stands". It is wider than a write failure:

1. *Cancellation.* The record is written by the same future that served the request, after the entity transaction committed. API handlers are not spawned (`api/mod.rs` has no spawn around a handler). If the server drops a request's future when its client disconnects (the usual behaviour of the HTTP stack; not verified here), a caller who closes the connection after the commit and before the record gets a deletion with no `content.delete` record and no error logged. The window is the wait for the gate's lock, which every authority change and every other audit record holds, so contention widens it and a caller can add contention. An API token may delete content today (`delete_item` has no credential rule beyond `may_write`), so "delete the item to erase what the token did, and drop the connection" is reachable by a token. A crash or restart in the window does the same.
2. *A permanent false alarm.* For the card trim the record is also the anchor. If it is lost (cancellation, crash, a failed write — the log line says "the change stands"), the card's first remaining revision names a hash nothing records, and `audit verify --content` reports "the content history was tampered with" for that card for ever; there is no acknowledgement mechanism (AH7's open item covers the audit chain only). Any account that may edit its own card can trigger a trim (six saves) and disconnect.
3. *The gate in the request path.* Deleting an item, publishing, unpublishing and every card save past five revisions now wait, without a limit, for the site-wide authority gate. A long holder of the gate (an import) stalls those requests; before this change none of them depended on the gate. The design note in ARCHITECTURE rejected audit records for saves precisely to keep content writes out of that queue; the trim puts every sixth-and-later card save in it (see AI13).

Severity and blocking: this is not a regression — before this change a deletion left no record at all — and it is disclosed as an open item. It should not block `main` by itself, on two conditions: the ROADMAP item and the guides say that a client disconnect or crash (not only a "write that fails") leaves a destruction unrecorded and a trim's loss leaves a permanent false break; and the outbox lands before any content write or delete tool is built and before a token or agent may delete through a tool. Expected fix: the outbox row written in the change's own transaction (as the open item says), drained under the gate's lock by a task that is not the request's; `lock_for_records_within` for anything still done inline.

### AI4 (Low; logic confirmed by reading, likelihood plausible). "Newest" and "order written" are both taken from revision ids, which are made from each instance's wall clock

`corlith-entity/src/storage.rs:445`–`:456` (`ORDER BY id DESC LIMIT 1`), `corlith-kernel/src/revisions.rs:258` (`sort_by_key(|revision| revision.id)`), `corlith-kernel/src/revisions.rs:84`–`:91`, `corlith-kernel/src/cards.rs:1558`–`:1574`; ids from `Uuid::now_v7()` (`corlith-entity/src/service.rs:181`, `:296`, `:395`).

The row lock does order one item's saves (the read follows the `UPDATE`, MySQL and MariaDB sessions are set to `READ COMMITTED` in `corlith-db/src/db.rs:114`, SQLite has one writer), so two saves never *read* concurrently. But which revision is "the one before" is decided by the largest id, and a version-7 id is the writing process's clock. Two instances whose clocks differ, or one host whose clock was stepped back across a restart, can write a revision whose id is smaller than its predecessor's. Then:

- the next save links to the wrong revision (a fork: two revisions naming the same previous hash), and
- the verifier, which sorts by id, reports `NotLinked` at up to three revisions — "tampered with", permanently, with no way to acknowledge it.

Expected fix: the order is a property of the chain, not of the clock. Either a per-item sequence number assigned under the row lock and covered by the hash (the verifier sorts by it and requires it gapless after the first hashed revision), or the item's row keeps the hash of its chain head (written in the same `UPDATE` that takes the lock) and the verifier walks `previous_hash` links from it. The second also gives truncation a place to be noticed. Test: write a revision with an id smaller than its predecessor's (a fixed clock) and expect an intact chain.

### AI5 (Low; confirmed by reading). AH5: the witness cannot be reached through the executor, and its test does not run the executor

`corlith-tools/src/lib.rs:595`–`:631` (`admit`, `:627`–`:629`), `:716`–`:725` (`run`); `corlith-kernel/src/tools/mod.rs:174`–`:176`; `corlith-kernel/src/tools/site.rs:38`–`:51`; `corlith-kernel/src/governance/mod.rs:2018`–`:2028`, `:1690`–`:1706`; `corlith-kernel/tests/forty_first_review.rs` `ah5_a_password_proof_admits_the_plan_and_the_commit_of_one_call`.

`Registry::run` calls `admit` first. For an authority tool `admit` asks `invoker.may_change_authority()`, which is `require_step_up`: it passes an actor with no account, a stepped-up origin, or an unattended one, and **refuses a session that carries only a password proof**. `Site::prepare` is called after `admit`, and makes a witness only for an authority tool. So:

- a session with a password proof and no step-up — the caller AH5 is about — is refused by `admit` with `step_up` before `prepare` runs;
- a caller that passes `admit` passes `require_second_factor` on its first two lines without the proof or the witness ever being asked (and, for a stepped-up session that also carries a proof, `witnessed()` drops the proof from the copies while the original invoker keeps it unused).

The forty-first review asked for "a test [that] runs `config.import` through `tools::run` with an actor that gave its password and expects the import". The test written calls `ctx.prepare`, `planning`, `bound` and the gate functions by hand ("what the executor does with a call it admitted"); run through `tools::run` the same invoker would be refused. The `corlith-tools` unit test uses a fake site. The pieces are each tested; the path is not, and cannot be today. The status table's "A proof admits one tool call" and ARCHITECTURE's row describe behaviour no caller can obtain.

Residuals in the witness itself (latent with it): once made it has no freshness — the thirty-second lifetime bounded the proof, nothing bounds how long after `admit_call` the commit may use the witness; it is bound to the call's actor copies, not to the tool's declared action (the commit's actor passes one `require_second_factor` for whatever gate function the body reaches); and the plan's read-only copy passes that gate any number of times while the witness is unused.

Expected fix: decide in `admit` what a password proof is worth. Either `may_change_authority` accepts an invoker the site can prepare (ask `prepare` first and let `admit` decide on the prepared invoker), or say in the documents that the witness is unreachable until a front carries a proof and keep AH5 open. Then the end-to-end test the review asked for. Give the witness the proof's deadline.

### AI6 (Low, latent; confirmed by reading). AH6: `for_record` is not record-only for an operator, the system or an unattended actor

`corlith-kernel/src/governance/mod.rs:1887`–`:1896` (`for_record`), `:1942`–`:1956` (`request_actor`), `:1970`–`:1989` (`authoring`, `author_of`), `:2018`–`:2028`; `corlith-kernel/src/editorial/schedule.rs:711`–`:718`.

`for_record` clears `origin.stepped_up`, the password slot and the witness. `require_step_up` and `require_second_factor` exempt an actor with no account and one whose bearer is `Unattended` before they look at any of those. So the "record-only" copy still passes every gate when the scope's actor is:

- the operator (`cards::recorded` → `authoring(actor, …)` with the operator's actor: `author_of` hands back a full operator),
- the system or a plugin kind, or
- an unattended account: the schedule runner scopes `Actor::unattended(scheduled_by).via(Source::System)` with the scheduling account's principal, so any service reached during a scheduled move that asks `request_actor(principal)` receives that account's whole authority, exempt from step-up. The doc comment's "there is **no** fallback to the account's whole authority" and "what is handed out records and does not act" are both false in that scope.

The unit test `ah6_…` checks only a stepped-up session. Every caller today only records (`stages/items.rs:1028`, `access.rs:1637`, `:1979`, `revisions.rs:43`), hence latent.

Expected fix: what `request_actor`/`author_of` return is a type the gate's change functions do not accept (a `Recorder` that `GovernanceLock::record` and `attribution()` take), or at the least `for_record` sets `bound.no_authority` as `Actor::detached` does. Test: `require_step_up(&author_of(p))` is an error inside the operator's and the schedule runner's scopes.

Also latent and worth a line: a principal with no account that is not handed over with `authoring` is attributed as `visitor` (`request_actor` → `Actor::principal` → `Anonymous`). The CLI test `audit_verify_content_detects_a_changed_revision` saves as the operator's principal exactly this way. A future content tool that forgets `authoring` records the operator's saves as "A visitor".

### AI7 (Low; confirmed by reading). A history can be downgraded to "written before the chain existed", and forged unhashed revisions can be put in front of any history

`corlith-entity/src/chain.rs:231`–`:237`; `corlith-kernel/src/revisions.rs:260`–`:263`.

`Unhashed` is reported only after a hashed revision of the same item. Setting `hash` and `previous_hash` to NULL on **every** revision of an item makes the whole item "legacy": no break, only the `unchained` count rises, which the operator has no baseline for. Likewise a forged revision with no hash and an id below the item's first is accepted as legacy, including for items created after the migration. Nothing records when the chain began.

Expected fix: no revision is unhashed after the migration — backfill at `0005` (hash the legacy revisions under a legacy form, or record one audit record "content chain begins" with the count and a digest of the unhashed revisions' ids) and make the verifier fail on any unhashed revision the baseline does not cover, and on an item with no hashed revision whose newest revision postdates the baseline. Test: null every hash of one item; expect a break.

### AI8 (Low; confirmed by reading). The canonical form writes a number as a string that a string can also be

`corlith-entity/src/chain.rs:133` (`Value::Number(number) => Value::String(canonical_number(number))`), `:141`–`:155`.

The number `5` is canonicalised to the JSON string `"n5"`; the field value `"n5"` is canonicalised to the same string. So `{"count": 5}` and `{"count": "n5"}` (and `1.5` / `"f1.5e0"`) have one hash: a stored field can be changed between a number and such a string without breaking the chain. The practical reach is small. It matters because the form is named `corlith.content-revision.1` and can never be changed for revisions already written, so it should be right before the first chain is published.

Expected fix: an encoding where types cannot meet — e.g. tag both (`"s…"` for every string as well), or write numbers as a one-key object with a key no field object can be confused with after strings are tagged. Add the collision to `the_hash_is_canonical_and_covers_every_column`. Not determined by reading: whether every backend returns integers above 2^53 and large floats in a JSON column so that they canonicalise as written (the unit test is in memory only).

### AI9 (Low; confirmed by reading). Publications that write no `content.publish` / `content.unpublish` record

- `corlith-kernel/src/access.rs:1702`–`:1710`: `create_translation` of an item that is not staged creates the translation with `status: edit.published` and returns without calling `self.published(…)`. A published translation appears with no record (the sibling `create` at `:1619`–`:1629` does record).
- `corlith-kernel/src/host.rs:367`–`:401`: a plugin's `entity_save` may set `status` (`"status"` is among the keys copied at `:367`) and saves through `self.entities.update` / `create` directly. A plugin publishes or unpublishes with no record; the revision says `plugin` and nothing in the audit chain anchors it.

Expected fix: the record is made where the published state changes, not at each caller: in the storage's before-commit step (it sees every `Written`; compare the row's published state before and after) feeding the same outbox as AI2/AI3. Test: for every kernel function that can change `status`, one record.

### AI10 (Low; confirmed by reading). AH9: the sweep of descendants stops at a descendant that is already revoked

`corlith-kernel/src/governance/api_tokens.rs:572`–`:609`.

`revoke_descendants` selects children with `revoked_at IS NULL` and descends only through the children it has just revoked. In the scenario AH9's fix is for (rows restored from a backup), a tree G → C → D where C is revoked and D was restored unrevoked is not swept by revoking G again: G's unrevoked children are none, the loop ends, D stays usable. Only revoking C again reaches D. The test restores a direct child only.

Expected fix: walk the whole tree by `parent_id` whatever each entry's state (with a visited set, since a hand-written cycle no longer ends by itself), revoking what is unrevoked. Alternatively make the invariant hold at use: `authenticate` refuses a token any of whose ancestors is revoked or expired, so no sweep is load-bearing. Test: a restored grandchild under a revoked child.

Checked and found as claimed: creation and revocation are both under the gate's lock on every backend, so a child cannot be minted while its parent is revoked; the parent is read under the lock; a narrowed actor with no token is refused before any insert; `revoked_by` is written on descendants. `revoked_by` is an account, so a token revoking its own tree records its owner and not which token did it (the audit record carries the token).

### AI11 (Low; confirmed by reading). AH8: the look at lost originals can starve, and runs ahead of the looks that are due

`corlith-media/src/files.rs:2476`–`:2512` (`look_at_lost`), called at `:2380` before the due looks are read.

Each run takes the `batch` oldest lost rows by `lost_at` and never rotates. With more lost originals than `batch` (a store incident loses many at once), the oldest `batch` are examined every run and the rest never; an operator who restores the newer ones first sees the warning stay — the defect AH8 (1) was about, for the tail. Each examination may wait a whole lease on a store that hangs, and they run before the due looks, so a hung store with many lost rows delays the looks that catch late deletions by up to `batch × lease` per run.

Expected fix: record when a lost row was last examined and take the least recently examined; bound the whole pass by time, after the due looks. Test: `batch + 1` lost originals, restore the newest, expect it cleared within two runs.

Test gap: `ah8_a_deletion_does_not_run_on_without_its_look` fails one look write (`fail_next_looks(1)`), which is the first, in `expect_look`. The retry loop of `look_after_stop` succeeds on its first attempt, so the loop itself (a second failure, the give-up at the limit) is not exercised; replacing the loop by one attempt would still pass.

### AI12 (Low; plausible). AH8 (3): a new look at a key hides a finding that is still true

`corlith-media/src/files.rs:2287`–`:2290` (the upsert now sets `lost_at` to NULL), `:2296`–`:2307` (`forget_look` deletes a row whose `lost_at` is NULL), `:2247`–`:2252`.

When a look is recorded for a key already found lost, the finding is cleared at once and the look is due a limit plus a lease later (`expect_look`). Until then the original, still missing, is not in `lost_originals`, so the health warning and `check-file-uses` are silent about it; and if that deletion then ends of itself, `forget_look` removes the row and the finding is gone for good. Whether a deletion can be attempted on a key a file's row still names depends on the hold protocol (`Claim::Kept` should prevent it), which was not re-read; hence plausible.

Expected fix: keep the finding until a look says otherwise — a look at a lost key sets `look_at` and leaves `lost_at`; the due query takes rows that are lost as well, and clears `lost_at` only when the object is found.

### AI13 (Low; confirmed by reading). Every card save past five revisions writes an audit record under the gate's lock

`corlith-kernel/src/cards.rs:1558`–`:1589`, `:1146`–`:1160`; `corlith-kernel/src/revisions.rs:286`–`:318`.

`KEPT_REVISIONS` is 5, so from its sixth save on, every save of every card writes one `content.revisions.trim` record. Any account with `cards.edit_own` appends to the audit log at the rate of the card-save budget, each append taking the site-wide gate; and `anchors()` loads every such record ever written into memory on each `audit verify --content`. This is the cost ARCHITECTURE gives as the reason not to audit saves ("would queue every role change behind it"), accepted for cards without saying so.

Expected fix: the trim needs an anchor, not a record per trim: keep the newest trimmed hash on the card's row (or in the first kept revision, covered by its hash — it already is, as `previous_hash`) and anchor the row's value with one record per card per period, or with AI1's heads digest.

### AI14 (Low; confirmed by reading). AH10: three ways a module of the tools tree escapes the scan

`corlith-kernel/src/tools/scan.rs:236`–`:270` (`unreached_modules`), `:272`–`:293` (`sources_in`).

- `module.attrs.iter().any(|attr| attr.path().is_ident("path"))` does not see `#[cfg_attr(all(), path = "…")] mod hidden;`. With a harmless `hidden.rs` beside it as a decoy the file check passes too, and the real body is elsewhere.
- Only top-level items are examined: `mod outer { #[path = "/elsewhere.rs"] mod hidden; }` is skipped at `module.content.is_some()` without descending.
- `include!("body.inc")` brings in a file the walk never reads (it takes `.rs` files only). Whether `offences` flags an `include!` was not established; the macro visitor was not re-read.

A second line of defence against a careless or hostile contribution, so Low. Expected fix: parse nested inline modules; treat any attribute whose tokens contain `path` on a `mod` as a path; fail any `include!`/`include_str!` in a body.

### AI15 (Low; first part plausible, second confirmed by reading). The content check reports "tampered" for honest races, and cannot run at all after an audit break

`corlith-kernel/src/revisions.rs:234`–`:283`; `corlith-cli/src/audit.rs:14`–`:19`, `:35`–`:37`.

- `verify` reads an item's row, then its revisions, without a snapshot. An item deleted between the two reads gives `CurrentMissing`; a card trimmed whose record is not yet written (AI3) gives `NotLinked`. Either makes the command exit with "the content history was tampered with" on a busy site.
- `audit verify --content` returns at the audit chain's problem before it looks at content. Since an audit break is permanent (AH7) the content check is then unreachable for good.

Expected fix: read each item's row and revisions in one read transaction (or re-check a break once before reporting it); run and report the content check even when the audit chain has a problem, saying that anchors after the break were not trusted.

### AI16 (Info; plausible). AH2: the stored overlays of a partial import are checked as the importer's own, and the check's repairs are thrown away

`corlith-kernel/src/governance/mod.rs:4304`–`:4316`; `corlith-kernel/src/language/configuration.rs:326`–`:376`.

For `ImportScope::Only`, stored overlays whose original is named are passed to `configuration::check_import` with the importer's `authority` and a throwaway map. That function (a) applies the importer's format permissions to the overlay's texts, so a limited importer may be refused a change to an original because of a translation someone else stored, and (b) *changes* `incoming` (texts whose recorded original no longer matches are left out) — in a full import the changed overlay is stored, here the change is discarded and the stored overlay keeps texts made for another original. The function's own doc says overlays the archive does not bring "are kept as they are (a key their original no longer has is ignored when read)", so "refused as a full import would refuse them" overstates it either way. Not followed to what a reader of the overlay then shows.

### AI17 (Info; confirmed by reading). What the record does not say

- The hash covers every column of `entity_revisions` and nothing of the item's row: its type, language, owner, creation time and which item it translates can be changed without a break. `Hashed`'s doc ("every column of the revision") is accurate; ARCHITECTURE's "its content and attribution" should say the item's own columns are outside it.
- Revisions the entity service writes itself when a deletion removes references (`corlith-entity/src/service.rs:700`) are attributed `system`, with nothing linking them to the caller whose deletion caused them.
- `"only": null` is the full, deleting import (`Option` with `default`); only `[]` is refused. Acceptable if said.
- A release from before `0005` writing after this one leaves `Unhashed` breaks for good, as AH7's audit case; the upgrade note in `self-hosting.md` names the audit log only.
- Each `look_after_stop` is a task outside `MAX_DETACHED_DELETIONS`; bounded in time by the limit, not in number.

### AI18 (Info; confirmed by reading). The new audit actions: readers and what they tell

All four are `Auditors` (`governance/audit/actions.rs:155`–`:165`). The summaries hold an item id, a count, a revision id and a hash; the tests assert no title. Two small disclosures to a holder of `audit.view` who may not view the item: (a) a revision's hash is a check value for a guess at an unpublished item's whole content (the other inputs are ids and two timestamps close to the record's own time; microseconds make it a search of some millions, not a secret) — a keyed hash, or leaving the hash of an unpublished revision out of `content.unpublish`, would close it; (b) the trim records show which accounts edit their own cards and when, which no record showed before.

---

## The admin revision page (item 7)

`corlith-admin/src/content.rs:764`–`:826`, `frontend/src/pages/Admin/Content/Revisions.tsx`. Redaction is on the server: `RevisionBy::of` drops the token's id unless `principal.can(AUDIT_VIEW)`; kind, front and tool go to whoever may see the item's history (those who may edit it), which tells them nothing the author column did not. The web API's revision operations build their own shapes and were not changed; the hook payload for `RevisionCreated` sets attribution, time and hashes to `None` explicitly (`corlith-entity/src/service.rs:1681`–`:1686`). No finding.

## Attribution (item 1)

`revisions::meta` is the only constructor used by kernel saves besides the plugin host's fixed `Actor::plugin(…)` attribution and the entity service's own `system` default; `tool` is a `&'static str` from the definition; the token id comes from the origin. `RevisionMeta` derives `Deserialize` but no code path was found that decodes one from a request, a plugin call or a job payload; the web API refuses an `attribution` member (tested). No path was found where input, a plugin, a hook payload or an import chooses any attribution column. Residuals are AI6 (who the scope hands back) and the `visitor` default for an account-less principal.

## The migration (item 5)

`entity/0005_revision_record`: eight nullable `AddColumn` steps, no backfill, no index; the same step kind on every backend, so nothing backend-specific to diverge, and an existing site's revisions simply carry NULLs (the first save after it starts each item's chain with `previous_hash` NULL, which the verifier accepts after unhashed revisions). Column widths fit every value the code writes today (`actor_tool` 64 will bound package tool names later). Not run on any backend here. The absence of a backfill is AI7.

## Product vocabulary and rules (item 8)

Every added line of the diff was searched for the prohibited words (`node`, `bundle`, `taxonomy`, `vocabulary`, `machine name`, `weight`, `langcode`), other systems' names, and AI or vendor attribution: none. No `unsafe`, `todo!`, `dbg!`, TODO or FIXME added; every added `expect` is in a `#[cfg(test)]` module or test file. One `as` cast (`float as i64`, `chain.rs:151`) is guarded by the range check before it. The three commits' messages carry a DCO sign-off and no AI attribution or session trailer.

---

## AH1–AH12

| Finding | Status | Reason |
|---|---|---|
| AH1 | **Closed** | `change_grants` refuses an administrator role and returns the grants read back after the write; test goes through the gate and both tools and would fail without the refusal. |
| AH2 | **Closed**, with a residual | Presentations, entry forms and search settings are given `after`; the test fails if they are given the named documents again. Stored overlays: AI16. |
| AH3 | **Closed** | Authority read and refused before the role is looked up; `GRANTS_KEEP` is one constant the page re-exports. The keep test revokes `admin.access` only (`role.administer` is held by another rule, as the test says). |
| AH4 | **Closed** | Refused in the tool's plan and in `config_transfer::only`; tested real and dry, and at the gate. `null` is still "everything" (AI17). |
| AH5 | **Partly** | The witness exists and `with_password` refuses a narrowed actor (tested). The executor's `admit` refuses the caller the witness is for, so no call reaches it; the end-to-end test the review asked for was not written and could not pass (AI5). |
| AH6 | **Partly** | No-account matches nothing and the match is on the principal (tested, and each mutation would fail). `for_record` does not remove authority from an operator's, the system's or an unattended actor's copy (AI6). |
| AH7 | **Closed** (documents) | The guide says a break is permanent and what causes one; the ROADMAP carries the acknowledged break. The same permanence now applies to content breaks (AI3, AI4, AI15) and is not said. |
| AH8 | **Partly** | Restored originals clear; a deletion is stopped when its look cannot be recorded; a lost key is looked at again. Residuals: starvation and ordering (AI11), the finding hidden by a new look (AI12), the retry loop untested. |
| AH9 | **Partly** | Parentage follows the narrowing; `revoked_by` on descendants; a revoked parent is swept again. The sweep stops at a revoked descendant (AI10). |
| AH10 | **Partly** | The walk reads the tree and the test would fail on the old listing. Three bypasses of the declared-module check (AI14). |
| AH11 | **Closed**, with new inaccuracies | The corrections asked for were made. New text overstates: "A proof admits one tool call" (AI5), "what is handed out can only record" (AI6), "The audit chain anchors the item chains" (AI1), "Whatever destroys revisions writes one audit record" (AI2). |
| AH12 | **Closed** | `role.revoke` has its own input without `confirm_restricted`. |

**The changed test.** `ae2_a_narrowed_actor_mints_nothing_wider_than_itself` now gives its narrowed actor a token. Both refusals it asserts are decided at `api_tokens.rs:332`–`:346` (no scopes for a narrowed actor; a scope outside the ceiling), before the new parentage rule at `:359`–`:362`, so they are still the ceiling's and would still fail if the ceiling check were removed. Only the closing positive case needed the token. The one changed assertion (`total` 0 → 1) counts the token the actor acts with. It is the only assertion removed or changed in the diff. Not weakened.

---

## Verdict

**Go with conditions** for adding this tree to the public `main` branch.

Nothing here gives a web or agent caller authority it should not have, the AH fixes that matter for authority (AH1, AH3, AH4) are closed at the invariant, and the revision record is strictly more than the tree had. What is wrong is that the record is described as stronger than it is, and one of its invariants is left to callers.

Must be fixed before `main`:

1. **AI2** — `cards::delete_translation` records its destruction, and `destroying` no longer returns silently outside a recorder (refuse, or record unconditionally).
2. **AI8** — the canonical form's number/string collision, before any site has revisions hashed under `corlith.content-revision.1`.
3. **AI1, as far as the documents** — ARCHITECTURE, the ROADMAP entry, `command-line.md` and `self-hosting.md` say what `audit verify --content` does not detect (a history rewritten with recomputed hashes, a truncated tail, a deleted item with no record, AI7's downgrade) and that the publish/unpublish records are not checked by it. The verifier change itself may follow.
4. **AI5, AI6, as far as the records** — the status table, ARCHITECTURE and the doc comments stop claiming that a password proof admits a tool call (no caller can obtain it) and that the handed-out actor "records and does not act"; AH5 and AH6 stay open in the ROADMAP.
5. **AI3, as far as the records** — the open item and the guides say that a client disconnect or a crash, not only a failed write, leaves a destruction unrecorded, and that a lost trim record leaves a permanent false break.

Before any content write or delete tool is built, and before a token or agent may write or delete content through a tool:

6. **AI1** (the verifier checks the audit anchors; a heads digest), **AI3** (the outbox in the change's transaction; no unbounded gate wait in a request), **AI9** (publication recorded at the sink).
7. **AI4** and **AI7** (order and chain start as properties of the chain), **AI6** (a type that can only record), **AI5** (the proof and `admit`).

Before the first release: AI10–AI15, and an acknowledgement mechanism for content breaks alongside AH7's.

---

## Not examined

- No test, build or migration was run on any backend; every "would fail if the guard were removed" above is from reading the test against the code.
- Whether the HTTP stack drops a handler's future on client disconnect (AI3's cancellation), and whether any layer shields handlers from it.
- How each backend returns JSON numbers at the edges (integers above 2^53, large floats) and whether `recorded_at` round-trips to the microsecond on each (AI8's last sentence); the hash's stability across backends rests on the builder's statement that the suites pass on four.
- `corlith-http` (CSRF layer placement, as the forty-first review also left it); `corlith-auth`'s `Principal` equality and whether a handler's principal can differ from the layer's within one request (which would attribute a session's save as `unattended`).
- The hold protocol of `corlith-media` beyond the functions changed (`claim_removal`, `examine`, `Claim::Kept`), and the storage backends' `delete`/`exists`.
- `display::check_import`, `search::check_import` and `ImportScope::after` bodies (AH2's fix was read at the call site and in its test only).
- `tools/scan.rs` beyond the changed functions (the `offences` visitor, the `READS` table).
- `Plan::current`, `authority` and `apply_grants` bodies (unchanged); `step_up_coverage.rs` beyond the added rows.
- The Fluent catalogues beyond the vocabulary search; `frontend/src/test/catalogues`; Playwright; `docs/PAGES.md`; `Cargo.lock`.
- `stages/items.rs` beyond the changed lines, `editorial/schedule.rs` beyond the changed line, and whether stage-move audit records could serve as chain anchors.
- Every caller of `EntityAccess` in `corlith-admin` (assumed to pass the request's own principal).
- The commit messages were searched for attribution lines only; their descriptions were not checked against the code.

**This is an agent review; human review of the security-critical kernel changes it covers remains outstanding.**

---

## Status of the findings after the fix pass (2026-12-27)

Written by the builder; **every row is written, awaiting independent verification** — a finding
is fixed only once a reviewer who did not write the fix confirms it. Tests are in
`crates/corlith-kernel/tests/forty_second_review.rs` unless named otherwise. "Mutation" is the
guard reverted alone, one build each, and what the test then did.

| Finding | Fix | Test | Mutation (guard reverted alone) |
|---|---|---|---|
| AI1 | The check reads every `content.publish`/`content.unpublish` record and a daily record of every item's chain head (`content.heads`: a digest over the rows of the new table `content_heads`, taken at the first start and daily by the job `content.anchor_heads`): each revision they name must be there with that hash unless a recorded trim took it, an item they name that is gone needs a recorded deletion, the rows must give their record's digest (`revisions::verify`, `anchor_heads`). What it still cannot see is in ARCHITECTURE, `command-line.md` and `self-hosting.md`: a rewrite or a cut after the last record naming the item | `ai1_a_rewritten_or_cut_history_breaks_at_what_the_log_recorded`: a published revision rewritten with recomputed hashes, an anchored history rewritten, a cut tail, an item removed with no record — each breaks; an intact site verifies | the two checks of what the log names turned off: failed (the published revision rewritten, not reported) |
| AI2 | Recording a destruction is unconditional: `revisions::destroying` writes its record in the destroying transaction whoever calls (no early return outside a scope); `revisions::ContentRecords` is the before-commit step of both entity storages; who acted is the caller's actor (`recording`, now taking no gate), a tool's author, else "unknown" (the system, source `unattended`). `cards::delete_translation` and the plugin host's deletion (with or without the access layer) name their actor | `ai2_every_deletion_is_recorded_whoever_calls`: a deletion through the entity service directly is recorded (as unknown); through the access layer, as its account | the old early return outside a recorder put back: failed (no record of the direct deletion) |
| AI3 | The records are rows of the new table `content_records`, written in the change's own transaction, carried into the audit log under the gate held for records only by the follow-up runner (woken by the step), at every start and every minute by the scheduled job; the request never waits for the gate. `revisions::carry_out` for the check and tests; the check counts a waiting record as recorded | `ai3_a_dropped_request_loses_no_record`: with the gate held, a deletion completes without it and its record reaches the log after | the record in the deleting transaction removed: failed (nothing reached the log) |
| AI4 | Each revision has a place in its item's chain (`entity_revisions.seq`, entity migration `0006_revision_place`), assigned under the item's row lock from the chain head, covered by the hash; the writer finds the head by place, the check orders by place | `ai4_a_clock_that_went_back_does_not_break_the_chain` (a revision given an id smaller than its predecessor's: `corlith_entity::with_next_revision_id`, testing only) | the writer's head taken by id again: failed (the save after linked to the wrong revision) |
| AI5 | Not closable without a front that carries a proof: the records corrected (ARCHITECTURE's threat model row, `step_up.rs`, the forty-first review's status table, ROADMAP: **AH5 open**). The witness now expires with the proof's lifetime from the moment the call was admitted | `ai5_a_password_proof_alone_is_refused_by_the_executor` (end to end through `tools::run`: refused on `step_up`, real and dry, nothing imported; the operator imports); `ai5_a_calls_witness_expires_with_the_proofs_lifetime` | the deadline check removed: failed (a late commit admitted) |
| AI6 | `Actor::for_record` binds the copy never to change authority, so every step-up gate refuses what `request_actor` and `author_of` hand out, whoever it is | kernel lib `governance::tests::ai6_what_is_handed_out_to_record_passes_no_gate` (the operator, the system and a schedule's unattended account; failed before: "the operator: the author handed out passes no gate") | `no_authority` on the copy removed: failed |
| AI7 | The first `content.heads` record is the baseline: an item may have no more revisions without a hash than it counted (none for one made after it); new problem `Downgraded` | `ai7_a_history_downgraded_to_unhashed_breaks`; `content_record.rs` `tampering_with_a_history_breaks_its_chain` now expects `Downgraded` beside `Unhashed` | the baseline comparison turned off: failed |
| AI8 | The canonical form tags every string (`s…`) as numbers were tagged, and covers the place: form `corlith.content-revision.2`. The first form was never released; a revision hashed in it on a development database verifies as changed | `corlith-entity` `chain::tests::the_hash_is_canonical_and_covers_every_column` (5/"n5", 1.5/"f1.5e0", in a list; the place) | the string tag removed: failed (5 and "n5" hashed alike) |
| AI9 | Publication and unpublication are recorded at the sink: the before-commit step compares each written revision's published state with its parent's (a new item: unpublished), skips a stage move (recorded by the move), and records the revision's own attribution as the actor. The access layer's own calls are gone | `ai9_every_publication_is_recorded_whoever_saves` (a direct entity-service save publishes: one record; a save that keeps it published: none) | the publication record turned off: failed |
| AI10 | The sweep walks the whole tree by `parent_id` whatever each entry's state, each entry once (a hand-written cycle ends), and revokes what is unrevoked | `ai10_the_sweep_reaches_a_grandchild_under_a_revoked_child` (failed before: "the grandchild under a revoked child is swept"); a token outside the tree is left alone | the walk stopped at revoked entries again: failed |
| AI11 | Not fixed (media): recorded in ROADMAP open items | — | — |
| AI12 | Not fixed (media): recorded in ROADMAP open items | — | — |
| AI13 | Partly: the trim's record no longer waits for the gate in the request (AI3); it is still one audit record per sixth-and-later card save. Open item | — | — |
| AI14 | The module check looks into inline modules and treats any attribute of a declaration that mentions `path` (`cfg_attr` included) as a path of its own; `include!`, `include_str!` and `include_bytes!` in a body are offences | kernel lib `tools::scan::tests::ai14_no_module_escapes_the_scan_by_attribute_nesting_or_include` (failed before: "a path through cfg_attr") | `include!` detection removed: failed |
| AI15 | An item that breaks is read again once before it is reported; a record waiting to be carried out counts as recorded; `audit verify --content` runs the content check after an audit break and says the records after it cannot be trusted | covered by the suites; no test makes the race happen | — |
| AI16 | Owner decision: recorded in ROADMAP open items | — | — |
| AI17 | Recorded in ROADMAP open items; ARCHITECTURE says the item's row is outside the hash | — | — |
| AI18 | Owner decision: recorded in ROADMAP open items | — | — |
