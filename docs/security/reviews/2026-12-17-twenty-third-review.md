# Twenty-third security review — 2026-12-17

**Nothing was executed.** No cargo, npm, docker, test or migration command was run, and no branch or commit was checked out. Every statement below comes from reading `foundation` at `7378d06` with `git show`, `git diff 8371750 0df4c3e`, `git diff 0df4c3e 7378d06`, `git grep` and file reads. The reviewer wrote none of this code.

**Scope.**

- **Pass A — translations** (merge `0df4c3e`: `a41892e`, `d8e3fcf`), which says it fixes the twenty-first review's M1–M8.
- **Pass B — term addresses** (merge `7378d06`: `3e3c23c`, `c079715`, `a3b78e3`, `99652a9`), which says it fixes the twenty-second review's N1–N13.

The status tables, mutation records, ROADMAP lines, code comments and commit messages were read as claims to test, not as evidence. Line numbers are at `7378d06`. Paths are relative to `crates/` unless they start with `docs/`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** the finding depends on timing, concurrency, rendering or backend behaviour that I did not observe.

---

## Summary

**Pass A holds where it matters most.** A caller who may not view a translation now gets the same status, headers and body whether that translation exists or not:

- for `PUT`, `GET` and `DELETE` on `…/translations/{language}`;
- for `source_language`;
- for the admin's add routes.

The batched visibility decision, `EntityAccess::viewable_translations`, makes the same decision as `allows(View)` for every input I could construct (details under "What holds"). `Content-Language` is built only from versions that were shown. Two things in Pass A remain:

- The API's "decide first" ordering claim is false. `put` looks up the slot, and runs a full view decision on a hidden translation, *before* it authorises the add. The answers are the same, but the work, and what the plugin hooks see, are not (P1).
- The admin translation **overview** route still tells a hidden item from a missing id by its 404 message. This is the same root as M2, through a door the fix did not cover (P2).

**Pass B closes the read-side write (N1).** Answering an address no longer writes anything. Stale redirects are no longer deleted, the store keeps sources on a same-path manual save, and sources fail closed. The remaining issues are at the edges:

- Cap evictions are audited only by the follow job. The ROADMAP says renames of the item itself are audited too, and they are not (P3).
- The N7 revision check is sound under the lock, but two decisions are still made outside it. The "already in line" early return can lose an update, and `holds_back` reads the original without adding it to `Read`, so N3 can reappear in a race (P4).
- An editor of an ancestor can make descendants' follow writes give up without any follow-up job (P5).
- `Governance::on_change` runs after the commit, is not durable, and is awaited inline in every gate `release` (P6).
- Redirects marked `unknown`, and stale ones, hold their paths with no expiry (P7).
- The startup regeneration re-queues full-set jobs on every start for aliases that can never leave `unknown` (P8).

**Counts:** 0 High, 0 Medium, 0 Low-Medium, 5 Low (P1–P5), 8 Info (P6–P13).

---

## What was checked and holds

| Area | Verdict | Evidence (`7378d06`) |
|---|---|---|
| Batched visibility equals per-item `allows(View)` | **Holds** | `access.rs:1182-1278` against `allows`/`allows_version`/`allows_item` (`:1070-1146`). **Original:** `permitted(View)`, then `restricted_visible_ids` (the same `every_row` restricted query with `query_context`, using `items` instead of `total`), then `hooks_allow(View, original, None)`. **Translation:** `owner` = the original's owner, `permitted(View)`, the restricted query, then `hooks_allow(View, translation, Some(original))`. Every caller passes **stored** rows: `present` (`get_many_raw`, `handlers.rs:665`), `localize_in` (`get_many_raw`), `shown` (raw from `listings.rs:1301`, `placements.rs:278`). Cards are refused by `Grants::permitted`. Review stages and field access are not part of `allows(View)` on either side (field cuts happen later, in `completed`/`restrict`). **Divergences found:** (a) a page is truncated at `MAX_LIMIT` translations per chunk, which can only happen if more than `MAX_LANGUAGES` distinct codes are stored for one original, and fails closed; (b) a `restrict_query` plugin that behaves differently for a multi-id `Ids` restriction than for a single id would diverge. That is a plugin contract assumption, not a kernel bug. There is no differential test (see Missing tests). |
| Hidden slot as an empty slot | **Holds for answers** | `api/translations.rs:262` uses `visible_translation_in`. `add` authorises before `If-Match`, the title check, `offered_fields`, the idempotency claim and the kernel's slot check (`:288-293`). The kernel's `add` authorises before the source and the slot (`language/translation.rs:879-901`). **Hidden slot, caller who may add:** the request passes the same validations as for an empty slot, then gets 422 `language` (taken), and the idempotency claim is settled with `None`. **Overwrite:** a `PUT` cannot overwrite a hidden translation, because the change path is entered only with a *visible* row (`:266`). **Duplicate:** a second translation cannot be inserted, because of the `(translation_of, language)` unique index. A race between the `translation_in` check and the insert maps to `Conflict("<constraint> already exists")`, normalised to the same constraint name on every backend (`corlith-db/src/error.rs:23-38`), so the answer does not differ by backend (P10). |
| `source_language` | **Holds** | Checked after authorisation and only against visible translations (`translation.rs:885-893`). |
| Admin add routes | **Holds** | `admin/src/translations.rs:133-164`: a missing id and a hidden item both give `not_found("page")`, before `content_paths::check`, the form and the add. The overview route is P2. |
| `Content-Language` / `served_in` | **Holds** | `handlers.rs:136-161`. The languages come only from the `language` members of item JSON built by `present`, which shows viewable versions only, and from expansions, a visible translation (`respond`), a visible card, or a resolved path that passed `load(View)`. Errors keep the request's language (`api/mod.rs:412-420`), the same for hidden and missing. No new information. |
| `cards::version_in` | **Holds** | `break` at the card's own language (`cards.rs:885-887`). |
| N1: reads write nothing | **Holds** | `paths/sources.rs:85-97`: `shown` only decides. `refresh_later` and `drop_stale` are gone. A `nil` source is refused by `decide` (`stored` → `None` → `false`). |
| N2: same-path manual save | **Holds** | `corlith-paths/src/store.rs` `assign_alias` same-path branch: an empty-sources manual request keeps `current.sources`. Both writers pass `manual_sources`. |
| N6 | **Holds** | `sources_text` refuses more than 10 sources. `parse_sources` maps an unparsable entry to `Uuid::nil()`. The compile-time assertion (`sources.rs:27`) and the `1..MAX_DEPTH` loop in `term_parents` (`generated.rs:147`) bound the count at 7. |
| N7 under the lock | **Holds** | `paths/mod.rs:803-836`: `begin_write`, then `lock_writes`, then `current_in` (`:1182`). MySQL and MariaDB sessions are `READ COMMITTED` (`corlith-db/src/db.rs:105`), Postgres defaults to `READ COMMITTED`, and SQLite uses `BEGIN IMMEDIATE`. So the re-read after the lock sees the latest committed revision on all four backends. The residuals outside the lock are P4. |
| N9, N10 | **Hold** | `save_redirect` asks `language_prefix` from the settings (`changes.rs:190-198`); it is the only redirect writer besides the store's automatic ones. `displace` deletes other items' automatic redirects in every reaching slot (`in_reaching`), and only with `displace`. |
| N8 | **Holds** (no test) | `layout.rs:357-367`. |
| Migration `0005_unknown_sources` | **Correct by reading on all four backends** | These are plain `UPDATE`s with literals. `NOT manual` and `automatic` are valid on Postgres `BOOLEAN`, MySQL/MariaDB `TINYINT(1)` and SQLite `INTEGER`. `'unknown'` fits `VARCHAR(370)`. On a fresh database it is a no-op. Residuals are P7 and P8. |
| Lock order: path write lock and gate transaction | **No inversion found by reading** | Gate transactions may take the path lock (`set_alias`, `save_redirect`). `write_alias_from` takes the path lock, then only non-locking reads of `entities`. `follow_term` takes the gate after its writes, holding nothing. `enqueue_regenerate` takes the gate, then the job producer row inside it. `on_change` runs after the gate commit, with `_local` dropped (`governance/mod.rs:1466`). **Cannot tell without running:** MySQL/MariaDB gap-lock behaviour across instances, and SQLite busy behaviour if any caller ever releases the gate while holding another write transaction in the same task (I found none). |
| Rules | **Clean** | No `unsafe`, `todo!`, `dbg!`, `TODO` or `FIXME` added. The only added `expect` in `src/` is in the `#[cfg(test)]` module of `corlith-paths/src/schema.rs`. Distinctive terms (`bundle`, `langcode`) appear only as quoted legacy hook names in `docs/ROADMAP.md` and `docs/plugins/interface-stability.md`. No AI attribution or session trailer in any commit of `8371750..7378d06`. |

---

## Findings

### P1 (Low; ordering confirmed by reading, timing suspected). The API looks at the slot before it decides who may add

**What.**

1. `put` (`api/translations.rs:249-268`) decodes the body, checks `known_fields`, and calls `visible_translation` (`:262`) **before** `add` runs `authorize_translation` (`:288-293`).
2. For a hidden translation, `visible_translation_in` runs a full `allows(View)` on it. That means `get_raw` of the original, the original's restricted query and hooks, the translation's restricted query, and the access hooks dispatched with the hidden translation and its original as payload.
3. For an empty slot, it runs one `translation_in` query.
4. `GET` and `DELETE` have the same shape.

The status table says the add is "authorised first … before `If-Match`, the body, the idempotency claim or the slot". That is true of `add`, but not of `put`.

**Attack.** A French translator who may not add German sends many `PUT …/translations/de` to an item and to a control item without a German translation:

1. Both answer with byte-identical 403s.
2. The hidden case costs several extra statements and one or more plugin hook dispatches.
3. Averaged over many requests, the latency difference can show which items have a German translation under embargo. This is the M1 oracle by timing.
4. Separately, any access-hook plugin that logs or rate-limits by decision sees the prober's requests as view decisions on the hidden translation. On a site whose plugin budgets are per principal class, these probes also consume the hook budget.

**Fix at the invariant.** Decide "may add into `code`" on the original alone before reading the slot. Only if that is allowed, or if the caller holds a grant that could let it change an existing translation, look at the slot. Apply the same rule to `GET` and `DELETE`: decide the caller's right on the original (view and, for `DELETE`, delete in that language) before touching the row. Add a test that registers an access hook which counts calls, and asserts that a non-adder's `PUT` to a hidden slot dispatches no hook on the translation.

### P2 (Low; messages confirmed by reading, rendering suspected). The admin translation overview tells a hidden item from a missing id

**What.**

- `GET /admin/content/{type}/{id}/translations` (`admin/src/translations.rs:72-83`) calls `translation::overview` (`language/translation.rs:770-781`).
- For an id that does not exist, `get_raw` fails with `Error::not_found("entity {id}")` (`corlith-entity/src/service.rs:1763`).
- For an item the caller may not view, `authorize(View)` fails with `Error::not_found("{type} entity")` (`access.rs:1316`).

The fix pass's own evidence for M2 ("different 404 messages, one naming the id") shows that the admin renders these messages. The fix made `target` uniform, but this route keeps the divergence. The same `get_raw`-versus-`authorize` split exists in `EntityAccess::load` (`access.rs:1345-1359`), so any admin route that surfaces `load`'s `NotFound` message has the same property. The API is unaffected because it maps every `NotFound` to one body.

**Attack.** A holder of `admin.access` with an item id (from an audit view, a menu, an export or a log) opens its translation overview. "entity …" means the id is unknown; "content entity" means the item exists and is hidden from them, for example an unpublished embargoed item.

**Fix at the invariant.** Make "not visible" and "not there" one error. Either `authorize(View)` returns exactly the error `get_raw` returns, or `get_raw`'s message stops naming the id and the type is never named. Prefer also rendering every admin `NotFound` as the one "page" message. Extend `attack_the_add_form_tells_no_hidden_item_from_a_missing_one` to cover the overview.

### P3 (Low; confirmed by reading). Cap evictions are audited only by the follow job, and the ROADMAP says otherwise

**What.**

- `AliasChange::evicted` reaches an audit record only in `follow_term` (`generated.rs:652-699`).
- `refresh_generated` drops `follow_pattern`'s `Refreshed` (`generated.rs:422`). That covers the after-save handler, so the item's own renames.
- The item form's manual branch (`write_alias`), the alias editor (`set_alias`) and `regenerate` (`changes.rs:1267`, which counts `moved` only) record no evictions either.

The ROADMAP open item "Twenty-second review N4 (rest …)" says an evicted address "(by renames of the item or, through the follow job, of an ancestor) is audited". The first half is false.

**Attack.** An editor of term A renames it `redirects_per_item` + 1 times. A's original public address is pushed out with no audit record and is free. A second account with `term.<set>.create` types in a tag that takes it, so inbound links to A's old address now land on the other term. This is the L3 hijack through the item's own history, and it leaves no trace.

**Fix.** Record evictions wherever an alias write can cause them: return them to the caller and audit them in the after-save handler, the item form, the alias editor and regeneration. Alternatively, do not free an evicted path while another writer could take it (the owner decision already in the ROADMAP). Correct the ROADMAP line.

### P4 (Low; code path confirmed by reading, race suspected). Two decisions are still made outside the N7 lock

**(a) The "already in line" return.** `follow_pattern` reads `current` without the lock and returns early when `current.path == wanted.path` (`generated.rs:345-348`). That return is never validated against `Read`.

Interleaving, with titles A → B → A:

1. Writer W2 (computed `/b` from revision 2) passes `current_in` under the lock.
2. Revision 3 (title A) commits. Entity saves do not take the path lock.
3. W3 (after-save of revision 3) reads `current` = `/a`, because W2 has not committed yet. It computes `/a` and returns early.
4. W2 commits `/b`.

The final alias is `/b` for a term titled A, with no further job.

**(b) `holds_back` reads the original outside `Read`.** For a content translation, `Read` holds only the translation (`generate` → `read.saw(entity)`). `term_parents`, which adds the item, runs for terms only.

1. A translation save computes and writes a new alias.
2. Concurrently, the original is unpublished.
3. The original's after-save handler finds `holds_back` true and leaves the alias alone (`generated.rs:332-344`).
4. The translation's write passes `current_in` and claims a path from the translation's new title while its item is unpublished.

This reopens the N3 suffix oracle in a race.

**Impact.** In (a) the stale alias names a title that was public, and the answer-time check still hides a hidden parent: integrity only. (b) is the N3 disclosure, narrowed to a race.

**Fix at the invariant.** Make the "nothing to do" decision, and `holds_back`'s read of the original, part of what is validated under the lock:

- add the original to `Read` in `holds_back`;
- compare the stored alias with `wanted` inside `write_alias_from`, after `current_in`, and treat equality as success.

### P5 (Low; suspected). An ancestor's editor can make descendants' follow writes give up for good

**What.**

- `Read` holds every ancestor, and every ancestor's translation in the version's language. That includes ones the anonymous audience cannot see: `read.saw` runs before the view check (`generated.rs:166, 184-186`).
- Any save of an ancestor moves its `revision_id`, including a save that changes no title, parent or publication.
- The follow job's write for each descendant then retries, up to `WRITE_ATTEMPTS` = 5 (`:292, :310`), and gives up with a warning (`:369-371`).
- A save that changes nothing the pattern names queues **no** follow job (L4's guard). So "left to the change that keeps moving it" never happens.

**Attack.** While the follow job for a rename of "Falcon" runs, an editor of "Falcon", or of any ancestor, saves it repeatedly with no title change. Descendants processed in that window keep their old `/falcon-old/…` aliases until some later relevant change. The window is small per descendant, but a scripted loop covers a 5000-term job.

**Impact.** Integrity only. The old text was public, and a hidden source still 404s.

**Fix.** On exhaustion, re-queue the descendant, or the job's root, through `enqueue_follow` instead of giving up. Alternatively, validate only the revisions whose *title, parent, status or language* the alias used, by comparing those values rather than `revision_id`.

### P6 (Info; confirmed by reading). `Governance::on_change` is best-effort and inline

Answers to the brief's questions:

- **Who can register?** `Governance::on_change` is `pub` (`governance/mod.rs:1601`) and `ctx.governance` is `pub`. Any compiled-in Rust module can register. WASM plugins cannot: the plugin host has no such import. This is not a new boundary for untrusted code. A callback receives action names only, never targets or summaries.
- **Inside the transaction?** No. It runs after `scope.commit()` and after `_local` is dropped (`:1462-1476`). It cannot undo or fail the change.
- **Can it stall a governed change?** Yes. `release()` awaits every callback in sequence before returning. A slow or hung callback delays the response of every gate change that recorded an action. That includes account actions such as `user.two_step.failed` and `user.sign_up`, although the paths callback returns at once for those. A panicking callback unwinds the request after the commit.
- **Durability.** A crash between the commit and the callback, or an `enqueue_follow` failure (only logged, `generated.rs:735-737`), loses the regeneration. Unlike N11's regeneration, this follow is not written in the gate's transaction. Addresses stay hidden (fail closed), but no working generated address replaces them until a save or an administrator's regeneration.
- **Startup.** `entity_access.sync_permissions()` (`app.rs:840`) runs before `paths::register_hooks` (`:1169`). Any grant retirement it records at boot is not followed (suspected; fail closed).
- **Prefix completeness.** I enumerated the gate's audit actions (`git grep` of `lock.record` call sites and action constants). Every action that can change what an **anonymous** visitor may see is covered: `role.*`, `plugin.*`/`plugins.*`, `config.import`, `subtype.*`, `display.*` (field presentation), `stage_set.*`, `language.*`. Not covered, correctly: account role assignment (`user.update`) and per-user permissions do not change the anonymous decision. Module enable/disable has no gate action in this tree. Term-set pattern edits (`paths.pattern.update`) are not visibility changes. Saves, stage moves and scheduled runs (`content.stage.move`, `content.schedule.run`) go through the after-save handler. The list is over-broad, harmlessly: `role.two_step` and `plugin.install_refused` queue full-set walks. Not covered by design, as the ROADMAP says: decisions that change without a gate action (a plugin's own state, an in-process handler, access rules that read other entities).

**Fix.** Write the follow jobs in the gate's transaction, as N11 does: collect actions in the lock and enqueue before the commit. Alternatively, run callbacks detached with a timeout. Assert the prefix table against a list of known gate actions in a unit test, so a new action is classified deliberately.

### P7 (Info; confirmed by reading). Kept and `unknown` redirects hold their paths with no end

- **Stale redirects** (sources hidden) are kept indefinitely and keep their paths (`taken`). The twenty-second review proposed a grace period with an audited deletion. The fix kept them forever, so a hidden parent's old name stays in storage and in path namespaces until the cap evicts it or `redirects.administer` deletes it. As an oracle, a writer's `-2` reveals only that a once-public path is held, which is the class L2 already accepts (`attack_an_ancestors_editor_erases_no_history` demonstrates the `-2`).
- **`unknown` redirects** (migration `0005`) are never recomputed. `follow_unknown_sources` queries aliases only. They 404 for good and block their paths for good. A legitimate new term with that title gets `-2` permanently. On databases that generated aliases before F20, such rows may carry titles that were never public.

**Fix.** Give `unknown` redirects a resolution path: drop them, with an audit record, when their item's current alias no longer starts with their parent segments, or after a grace period. Do the same with a grace period for stale ones whose source stays hidden.

### P8 (Info; confirmed by reading). The startup regeneration repeats for aliases that stay `unknown`

`follow_unknown_sources` (`generated.rs:766-793`, called at `app.rs:1198`) queues a whole-set `FollowTerm` for every set with an `unknown` alias. An alias stays `unknown` when its term is unpublished (`holds_back` → `follow_pattern` leaves it, `generated.rs:332-344`), when its translation's item is unpublished, or when generation fails validation. Every start of every instance therefore re-queues full-set walks (up to 5000 terms each) that cannot fix it.

The unique key bounds concurrency to one waiting and one running job per set, so this is not a stampede. It is repeated work on every deploy. During an upgrade with workers down, every generated term address answers 404 until the jobs run.

**Fix.** Mark held-back aliases with a distinct state (for example `held`), or clear `unknown` when the job has examined the row, so startup only queues rows nobody has looked at.

### P9 (Info; confirmed by reading). The statement counter is in production builds

`tally()` runs on every statement (`corlith-db/src/exec.rs:148-151`, and each `Target` method). `corlith_db::testing` is a public module with no `cfg` or feature gate (`corlith-db/src/lib.rs:38`), so `testing::count` ships too. The cost is one task-local lookup per statement, and nothing outside a `count` scope observes it. There is no security impact. The brief's "compiled out" expectation does not hold. If wanted, gate `tally` and `testing` behind `cfg(any(test, feature = "testing"))`.

### P10 (Info; confirmed by reading). Smaller ordering points in `translation::add`

- The "this is the original's language" check (`translation.rs:869-876`) runs on a `get_raw` original before `authorize_translation`. Both current callers checked view first, so nothing leaks today. A future caller (CLI, plugin host) would learn an unviewable item's language. Move it after the authorisation.
- A concurrent insert into a hidden slot after the `translation_in` check gives `409`, not `422`. This is race-only, with the same constraint name on every backend.
- `authorize_translation` runs twice per API add, once in `add` and once in `translation::add`, so access hooks are dispatched twice.

### P11 (Info; cannot tell without running). `two_instances_fire_a_scheduled_job_once`

What the rework changes:

- It adds a stronger assertion: the `schedule.fired` ticks are distinct.
- It loosens the count bound from a fixed 5 to `elapsed + 1` seconds, which grows with build time.
- The `schedule.fired` probe is registered *after* each instance's build returns. A tick the second instance fires while it is still being built is not recorded.

The tick-keyed enqueue deduplicates job runs, so a double *fire* would not appear in `ran` anyway. The new tick check is what would catch it, and it is blind during the second build. The original SQLite failure message was not kept. So the cause ("a slow build gave a sixth tick") is plausible but unproven, and the rework does not prove that no tick fires twice.

**Fix.** Register the probe through the builder, before the scheduler starts, and keep a hard bound based on the elapsed time of the shorter-lived instance.

### P12 (Info; confirmed by reading). `manual_sources` at a different path is a heuristic

It keeps a source only when the source's **current** title, slugged, is exactly one segment of the new path (`generated.rs:394-416`). Two cases lose a source even though the path still names the title:

- the segment was edited around the title, for example `/project-falcon-v2/specs`;
- the source was renamed after the manual alias was made.

The author of a manual path chose its text, so this is not a disclosure by the system. But L1's invariant then depends on how the editor typed it. Document it in the alias editor's help, or keep every source whose title's slug is a substring of any segment.

### P13 (Info; confirmed by reading). Status-table wording

- M1 row: "authorised first … before `If-Match`, the body, the idempotency claim or the slot". In the API, the body is decoded and the slot looked up first (P1).
- M1 row: "422 … also what a second add of a visible one answers". That is true of the kernel's `translation::add`. Through the API, a visible slot is a change (428 or 412), not 422.
- ROADMAP N4 (rest): renames of the item are not audited (P3).

---

## Verdicts

### Twenty-first review

| ID | Verdict | Notes |
|---|---|---|
| M1 | **Partly.** Fixed at the invariant for answer content | Status, headers and body are identical for a non-adder (P1 notes that timing and hook side effects differ, and that the "decided first" ordering claim is false in `put`). The adder's "taken" is an owner decision, recorded in the ROADMAP. |
| M1 (`DELETE`) | **Holds** | Same timing caveat as P1. |
| M2 | **Partly** | API and admin add routes fixed by reading. The same root remains in the admin overview and in `load`'s message split (P2). The kernel's "original language" check precedes authorisation (P10). |
| M3 | **Fixed at the invariant by reading** | The batched decision equals `allows(View)` (see "What holds"). The statement numbers cannot be verified without running. The per-translated-item rest is in the ROADMAP. The counter ships in production (P9). |
| M4 | **Documented; owner decision** | Honest. |
| M5 | **Partly**, as stated | Honest. |
| M6 | **Fixed** by reading | No leak through `served_in`. |
| M7 | **Fixed** by reading | |
| M8 | **Not changed; owner decision** | Honest. |

### Twenty-second review

| ID | Verdict | Notes |
|---|---|---|
| N1 | **Fixed at the invariant** (reads write nothing) | Regeneration after gate changes is best-effort and not transactional (P6). |
| N2 | **Fixed** for the same path; **heuristic** for another path | P12 |
| N3 | **Partly** | Sequential cases fixed. The race reopens it, because `Read` omits the original (P4b). |
| N4 | **Partly** | Deletion fixed. Evictions are audited only through the follow job, and the ROADMAP overstates this (P3). Redirects hold their paths with no end (P7). |
| N5 | **Fixed, failing closed**, with residuals | `unknown` redirects are permanent (P7). Startup repeats work and there is an upgrade-time 404 window (P8). |
| N6 | **Fixed** by reading | |
| N7 | **Partly** | The check under the lock is sound on all four backends (`READ COMMITTED` and `BEGIN IMMEDIATE`). The early return and `holds_back` are outside it (P4). Retry exhaustion has no follow-up (P5). |
| N8 | **Fixed** by reading | No test. |
| N9 | **Fixed** by reading | |
| N10 | **Fixed** by reading | |
| N11 | **Fixed** by reading | The failed-enqueue case is untested. I cannot tell without running whether `lock.db().begin_write()` is a savepoint on every backend. |
| N12 | **Document corrected; decision open** | Honest. |
| N13 | **Cannot tell without running** | P11 |

---

## Do the new `attack_…` tests fail for the reason their names claim?

- `attack_a_write_tells_no_hidden_translation_from_a_missing_one`: yes, for non-adders (whole-response equality, including the real `If-Match`). It cannot see P1's timing or hook calls, and it has no adder case.
- `attack_a_hidden_translation_answers_only_that_the_language_is_taken`: compares published against unpublished hidden translations only. It does not compare a translation in review, a hidden slot with `Idempotency-Key`, or the idempotency record left behind.
- `attack_the_source_language_tells_no_hidden_translation_from_a_missing_one` and `attack_a_delete_of_a_translation_one_may_not_view_is_not_found`: yes.
- `attack_the_add_form_tells_no_hidden_item_from_a_missing_one`: yes for `POST` and `/new`. It does not cover the overview (P2).
- `attack_a_visitor_queues_no_work`, `attack_a_manual_alias_keeps_the_titles_it_names`, `attack_a_translation_of_a_hidden_item_claims_no_address`: yes. None races (P4).
- `attack_an_ancestors_editor_erases_no_history`: yes for deletion and for the follow job's audit. It never renames the term itself past the cap (P3).
- `attack_the_forms_menu_placement_links_only_what_its_author_may_view`: yes, with the access handler.
- The mutation records could not be re-run here.

## Missing tests

1. A differential test: for a mixed page (unpublished originals and translations, a staged item, an access hook and a `restrict_query` handler that each deny a subset, a translation in a disabled language), assert that `viewable_translations` equals the per-item `allows(View)` set.
2. P1: a counting access hook proves that a non-adder's `PUT`, `GET` and `DELETE` to a hidden slot dispatch no hook on the translation.
3. P2: the admin overview, hidden item against a missing id, byte-identical.
4. An adder and a hidden slot with `Idempotency-Key`, with `If-Match`, and with a translation in review. One answer, and no lasting idempotency record.
5. P3: renaming a term past the cap through the form or the after-save handler, and through `regenerate`, writes an audit record of the evicted paths.
6. P4: A → B → A interleaving with a held writer. A translation alias written while its original is concurrently unpublished.
7. P5: an ancestor saved without a title change during a follow job. Every descendant still ends in line.
8. P6: a table test that classifies every gate action constant against `VISIBILITY_CHANGES`. A test that a failing `enqueue_follow` leaves the change committed and is retried or reported.
9. P7 and P8: an `unknown` redirect's lifecycle. A held-back `unknown` alias does not re-queue on every start.
10. Still open from the twenty-second review: two instances on MySQL/MariaDB racing a generated alias against a language-prefix save; N8; N11's failed enqueue.

## Are the status tables and ROADMAP honest?

Mostly. The tables mark every item "awaiting verification", record what was not mutated, and record what did not fail (`a_pending_title_never_reaches_an_alias_writer`). The overstatements are:

- the M1 ordering sentence (P13);
- the ROADMAP's N4 audit sentence (P3);
- N3 and N7, which are presented as fixed when they are partly fixed (P4).

The ROADMAP's L1-rest line correctly states the limits for changes that bypass the gate.

---

## Go / no-go for a public pre-release push

**Go, with conditions. Nothing was executed for this review: no build, test, migration or mutation run.** I found no High, Medium or Low-Medium issue. The conditions:

- Correct the ROADMAP's N4 sentence (P3) and the M1 status wording (P13). Mark M1, M2, N3, N4 and N7 as **partly fixed**, and add P1–P5 as open items.
- Before recommending the web API's translation endpoints for sites with embargoed translations, reorder `put`, `get` and `delete` so the caller's right is decided before the slot is read (P1).
- Before inviting third-party modules, document that `on_change` callbacks run inline after the commit (P6), or detach them.
- Keep the existing condition from the twenty-second review: do not run `{parents}` patterns without job workers. After this pass that also means the upgrade-time 404 window of P8.

---

## Status of the findings (fix pass, 2026-12-17)

Written by the fix pass, **awaiting independent verification** (`docs/AGENTS.md` rule 11): nothing here is "fixed" until a reviewer who did not write it confirms it. "Seen failing" means the exploit test was run against the code before the fix and failed; "mutation" means the guard was removed again, the test failed, and the guard was restored (`git diff` against the saved copies clean). Mutations were run in two batches of independent guards, each test checked against its own guard's removal. Backends: SQLite unless stated.

| ID | Status | What changed | Tests (seen failing first / mutation) |
|---|---|---|---|
| P1 | Fix written | `EntityAccess::authorize_versions` decides on the original alone — view of the item, the grants for a translation of it into that language (`edit_*`/`delete_*` or `translate_*` with `language.<code>.translate`), the original's `update` hooks — whether the caller may change (`Update`) or delete (`Delete`) its versions in a language. The API's `PUT` calls it before the body is decoded and before the slot is read; `DELETE` before the slot is read. `authorize_translation` is that decision plus the hooks for a new item. A caller refused there causes no view decision, no hook call and no statement on the translation. `GET`'s right on the item is its view of the item, already decided first; the view of the translation is the read's own decision. **Behaviour change:** a `DELETE` by one who may not delete versions in that language is now `403` whether or not a translation is there (before: `404` for a hidden or missing one). | `attack_a_refused_write_looks_at_no_hidden_translation` (an access hook counts calls about the German translation, and `corlith_db::testing::count` compares statements, hidden against missing): seen failing (`PUT` asked the hook once). Mutation: the `authorize_versions` call removed from `put` → fails. |
| P2 | Fix written | One answer for "not there" and "not visible": `access::unseen()` (`not found: entity`, naming neither id nor type). `EntityAccess::authorize` gives it for a refused view **and** for any refused operation on an entity the principal may not view (an edit form of a hidden item was `403` against `404` for a missing id); `load` maps a missing row to it; the new `EntityAccess::viewable` (stored row if viewable) is used by the translation overview, whose translation-id case gives it too, as do `load_shown`, `save_moving` and `authorize_versions` — *corrected by the twenty-fourth review (Q3, Q10):* `load_shown` and `save_moving` gave `unseen` only for a hidden item and a translation's id; a missing id kept `get_raw`'s own message at the kernel level (every HTTP door hid it). Fixed in the twenty-fourth review's pass. Every admin and site door renders any `NotFound` as the one message `page not found` (`HttpError::public_message`). Searched for other doors: the admin's other entity routes go through `load` (or `target`, already uniform); the web API maps every `NotFound` to one body; the plugin host decides by the plugin's capability, not by a principal's visibility. | Admin `attack_the_add_form_tells_no_hidden_item_from_a_missing_one`, extended to the overview and the edit form, for the hidden item, its hidden translation's own id and a missing id: seen failing (different 404 messages). Mutation: the refused-operation branch in `authorize` removed → fails on the edit form. The overview is covered twice (kernel `unseen` and the HTTP message): removing one of the two alone does not fail it (layered). http unit test `every_not_found_reads_the_same`. |
| P3 | Fix written | Evictions are audited where they happen. `PathsService` makes every alias write (assign or remove, for the after-save handler, the item form, the follow job, regeneration) under the path write lock; a write that would push addresses out of the item's history is rolled back and made again **inside the authority gate's transaction**, with an audit record `paths.alias.evict` listing them (atomic: no eviction without its record). The alias editor (`paths.alias.update`) and alias deletion (`paths.alias.delete`, now also through `store::remove_alias`, which returns its evictions) list `evicted` in their own records. The follow job's record still lists them too. ROADMAP N4 sentence corrected. | `attack_every_address_the_cap_pushes_out_is_audited` (the item's own renames, the item form, the alias editor, a regeneration): seen failing (rename unaudited). Mutation: evicting writes committed unaudited → fails. |
| P4 | Fix written | (a) The "already in line" decision is made under the lock: `follow_pattern` no longer returns early outside it; `store::assign_alias` finds the alias unchanged and the write is rolled back (no invalidation). Every save of a routed item now takes the path write lock briefly. (b) `holds_back` adds the item it reads to `Read`. | (a) `attack_an_alias_already_in_line_is_decided_under_the_lock` (a writer holding the lock with `/beta` while the term is saved as "Alpha"): seen failing on **PostgreSQL** (`/beta` left); passes on SQLite before and after (the entity save waits for the held write transaction there). Mutation (PostgreSQL): the early return restored → fails. (b) `attack_a_translation_alias_is_not_written_past_its_items_unpublishing` (content item: a term's translation already read its item through `term_parents`): seen failing (`/rachat-secret` claimed). Mutation: `read.named(&original)` removed → fails. |
| P5 | Confirmed and fix written | Confirmed by test: an ancestor saved with no change while the follow job computes a descendant made all five tries give up, and nothing re-queued. `paths::Read` now records the version an address is for by revision, and every other version it read (parents, parents' translations, a translation's item) by what the address uses of it — title, published state, parent, language (`Named`): a save changing none of those no longer invalidates the write; one changing them queues its own follow job (the L4 trigger compares the same values). *Corrected by the twenty-fourth review (Q4, Q10):* those four values are not complete — the decisions the address depends on (access hooks, `restrict_query` handlers, field access of `parent`) may read any field, the owner or the stage; a save changing only those neither invalidated the write nor queued the follow job. `Named` now holds every column of the row but revision and dates (twenty-fourth review's pass). | `attack_an_ancestors_idle_saves_stop_no_follow_write`: seen failing (child left at `/falcon/specs`). Mutation: named entries compared by revision → fails. |
| P6 | Fix written | `Governance::on_change` callbacks now run **inside the change's transaction**, at `release`, with a handle in it, bounded by `CHANGE_HOOK_LIMIT` (10 s); failing or timing out fails the change (fail closed: no change without its follow-up) — *corrected by the twenty-fourth review (Q1, Q10):* the changes include **revocations** (a role's permission removed, a plugin revoked, the start's `revoke_forbidden_grants`), so a full or locked job queue refused or delayed a revocation; the twenty-fourth review's pass records the follow-up with a plain insert instead and queues the jobs after the commit. The paths callback queues the follow jobs with `enqueue_in` in that transaction and reads the patterns through it. Nothing runs after the commit any more, so a slow callback cannot delay responses after the fact, and a crash after the commit loses nothing. `on_change` is `pub(crate)`: only the kernel registers. Actions recorded before any callback exists (permissions synchronised while the application is built) are kept and caught up on once the paths module's callback is registered (`paths::follow_unfollowed`; in memory — replaced by the durable record in the twenty-fourth review's pass). | `a_permission_change_hides_a_stale_address_at_once_and_queues_its_regeneration` (existing). Mutation: the callback queuing nothing → fails. Not written: the table test classifying every gate action against `VISIBILITY_CHANGES`, and a test of the startup catch-up (open items). Residual: the startup catch-up is in memory (a crash between the boot's permission sync and the catch-up loses it; an administrator's regeneration or any save of the parent recovers). |
| P7 | End documented and tested; automatic expiry is an owner decision | Redirects that answer nobody (stale, `unknown`) record no use while they answer like an unknown path, so the audited prune of unused automatic redirects (`redirects.administer`, `redirect.prune`, "unused for N days") removes them and frees their paths: that is their end, administrator-visible and audited. No automatic expiry was added (it would free paths with no administrator's decision, the L3 class): **owner decision** recorded in the ROADMAP. | `redirects_that_answer_nobody_are_pruned` (passes on the code before the fix too: it documents the existing end). |
| P8 | Fix written | An alias with `unknown` sources that a run looked at and could not make again (version held back, pattern gives nothing, or no free form) is marked `held` (`store::hold_unknown`, `HELD_SOURCES`): read as unknown (still answers like an unknown path, fail closed), but no longer listed by `unknown_sources`, so no start queues a whole-set walk for it again. Its next write (when published) replaces it. | `an_unknown_address_held_back_is_not_queued_at_every_start`: seen failing (a third start queued the walk again). Mutation: the `hold_unknown` call removed → fails. |
| P9 | Fix written | The statement counter (`tally`, `counted`, `testing::count`) is compiled only with `corlith-db`'s new `statement-count` feature (or its own tests); the kernel enables it as a dev-dependency only. Production builds have a no-op `tally`. | `the_cost_of_a_list_in_a_language` still runs (kernel dev build). |
| P10 | Fix written | `translation::add` authorises before telling the original's language; a missing original is `unseen`. A unique violation of the translation slot (`TRANSLATION_SLOT`) on the insert answers as the taken language (422), not 409. The double dispatch of the add's hooks through the API is unchanged (`authorize_translation` runs in the API's `add`, in `translation::add` and in `create_translation`). | `attack_the_kernels_add_tells_nothing_before_it_decides`: seen failing (the language check answered first). Mutation: the order restored → fails. Its race half reaches the entity layer's own slot check (already 422 on `language`), not the unique index: the index mapping is **not covered by a test**; its mutation did not fail the test. |
| P11 | Test reworked | Each instance's `schedule.fired` probe is registered through its module, before its scheduler starts, so a tick fired while the second instance is built is seen; the count is bounded by the whole seconds between the first instance's start and the end, for ticks and for jobs, and runs ≤ jobs. | Mutation: a tick reported twice (`notify` doubled) → fails ("a tick fired twice"). Removing only the scheduler's compare-and-swap did not produce a double fire in three runs (the instances rarely read the same `next_at` at once), so that mutation is not caught. Repeated after the fix pass, alone: 30 runs on SQLite, 10 each on PostgreSQL, MySQL and MariaDB, all green (not under the load of the full suite). |
| P12 | Fix written | `manual_sources` fails closed: at another path a source is dropped only when no word of the new path is a word of its current title or of the address being replaced (which named it when it was made); an unreadable source is kept. | `attack_a_manual_alias_keeps_every_source_it_may_still_name` (segment edited around the title; source renamed since; unrelated path drops): seen failing. Mutation: the exact-segment rule restored → fails. |
| P13 | Corrected | The twenty-first review's M1 row (ordering, and the "second add of a visible one" sentence), its M1/M2 status; the twenty-second review's N3, N4, N7 status; the ROADMAP's N4 sentence. | — |

**Missing tests.** 1 (differential): `the_batched_translation_decision_is_the_per_item_one` — anonymous, a reader, a translator and an editor over six originals (published and not, two in review stages), each with three translations (one in a disabled language), an access hook and a `restrict_query` handler each denying their own subset, a field hidden by field access: the batched set equals the per-item `allows(View)` set for each (written with the fix pass; passes, as expected by reading). 2: P1's test. 3: P2's test. 5: P3's test. 6: P4's two tests. 7: P5's test. 9: P7's and P8's tests. **Not written:** 4 (an adder, a hidden slot with `Idempotency-Key`, `If-Match`, a translation in review, and the idempotency record left), 8 (the gate-action classification table; a failing follow enqueue — which now fails the change), 10 (two instances racing on MySQL/MariaDB; N8; N11's failed enqueue). They are in the ROADMAP's open items.

**`deny.toml`.** `cargo xtask audit` passes. The "advisory not encountered" warnings for RUSTSEC-2026-0543 and RUSTSEC-2026-0555 come only from the separate workspaces that share the file (`examples/plugins`, the three fuzz crates), which do not use chrono; the main workspace uses both ignores. They are not stale and were kept.

**Runs after the final change** (crates `corlith-db`, `-paths`, `-http`, `-entity`, `-jobs`, `-kernel`, `-admin`, `-api`, `-cli`): PostgreSQL, MySQL and MariaDB 1462 passed, 0 failed, 4 ignored each. SQLite: the full run before three existing tests were adjusted gave 1459 passed and 3 failed (the three below); the three files were then run alone and passed, so 1462 passed counting them, not one full run. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean; `cargo xtask audit` passes. No user-facing strings changed (no catalogue run); `frontend/` unchanged. Not run: Playwright, fuzz targets, GitHub workflows.

**Existing tests changed, and why.** `api_languages.rs` `attack_a_write_tells_no_hidden_translation_from_a_missing_one`: a French translator's `DELETE` of German is now `403` for both items (refused before the slot is read), was `404`; still asserted alike. `entity_access.rs` `load_handlers_never_grant_access_or_persist`: an update of a draft the writer may not see is now `NotFound` (P2), was `AccessDenied`. Admin `access.rs` `every_admin_page_is_gated`: the staff role may now view unpublished content, so the edit page's `403` for a missing edit grant is asked of someone who sees the item (one who does not now gets `404`). Admin `decision_cache.rs`: `paths/generated.rs` added to the reviewed list of configuration handles (it reads patterns through a change's transaction). Kernel `jobs.rs` `two_instances_fire_a_scheduled_job_once`: reworked for P11. Paths `store.rs`: `remove_alias` returns its evictions.
