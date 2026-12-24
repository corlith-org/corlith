# Seventy-fifth security review: the approval inbox and undo (2026-12-24)

## Scope and method

**Scope.** `git diff 10fadee 3d070d3`: the approval inbox (`governance::approvals`, the `approval.*` tools, `Registry::propose` and `run_approved`, the admin pages) and undo from the audit log (`governance::undo`, `log.undo`, the audit record page). Findings are numbered BP1 to BP13.

**Read in full.**
- `docs/AGENTS.md`; the changed and new sections of `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, `docs/PAGES.md`, `docs/guide/approvals.md`, `docs/guide/agents.md`.
- `crates/corlith-kernel/src/governance/approvals.rs` and `governance/undo.rs`.
- `crates/corlith-kernel/src/tools/approvals.rs` and `tools/undo.rs`.
- The whole diff of `crates/corlith-tools/src/lib.rs` (`propose`, `run_approved`, `admit_asking`, `Proposal`, their tests).
- `crates/corlith-admin/src/approvals.rs` and the diff of `audit.rs` and `lib.rs`.
- `frontend/src/pages/Admin/Approvals/Show.tsx`, `Asker.tsx` and `frontend/src/pages/Admin/Audit/Show.tsx`.
- `crates/corlith-kernel/tests/approvals.rs` in full.

**Read in part.**
- `crates/corlith-kernel/tests/undo.rs` and `crates/corlith-admin/tests/approvals.rs`: test names, assertions and the rights test.
- The gate: `require_step_up`, `require_now`, `Actor::within`, `bound_to`, `Recorded`, the lock's commit and change hooks, `change_grants_held`, `change_user_status`.
- `tools/mod.rs` (the invoker, `within_both`, `person_present`), `tools/site.rs` (`prepare`, `acting`, `remove_item`, `remove_listed`), `tools/content.rs` and `tools/menus.rs` (plans, previews, bases).
- `corlith-entity` `service.rs` (`plan_delete`, the cascade), `api/auth.rs`, `corlith-api` `token.rs` (`effective_principal`), `config_transfer.rs` (`EditChange::Restore`, secrets), `corlith-backup` `tables.rs`, `events.rs` (`invisible`).
- The sites that write each record the undo table calls a document.

**Run.** Nothing. Every finding is by reading; none was confirmed by a test. No build folder was made, so there is none to delete.

**Not done.**
- No exploit tests were written (the review changes no code).
- No browser tests, no load, no containers, no outside host.
- The CSRF layer of the admin was not re-read; it is taken as earlier reviews left it.
- Whether the HTTP server drops a handler when the client goes away was not checked (BP10).
- Whether each of the roughly eighteen document kinds is stored in exactly the form its record holds was not checked one by one (BP6).

## Verdict per area

| Area | Verdict |
|---|---|
| A token or agent deciding, turning requests on, undoing; step-up covering more than shown; other-site page, replayed form, old tab | **Go.** Three independent refusals for deciding; enabling takes step-up, a person and full authority; an approved call is bound `no_authority`; one condition, BP4 (the list). |
| What runs is exactly what was shown | **No go** for `content.delete` and `term.delete` until BP1 is fixed. **Go with conditions** for the other four (BP3). |
| Rights: asker and approver as they stand now | **Go with conditions**: BP2. The intersection itself is right for all six tools. |
| Once only; crash; expiry; retries | **Go with conditions**: BP5 (untested guards), BP10. |
| The asker's text as an attack | **Go with conditions**: BP3, BP9. |
| Bounds, cleaning up, backups, copies, erasing an account | **Go with conditions**: BP8, BP12. |
| Attribution in the log and in revisions; the hash chain | **Go with conditions**: BP7. |
| Undo | **Go with conditions**: BP5 (the person check), BP6 (one document kind of about eighteen is proven). |
| Tests and documents | **Go with conditions**: BP5, BP6, BP13. |

**Release:** the inbox should not be turned on for a site with `cascade` references or translations before BP1 is fixed, and BP2 should be fixed with it.

## What is right (one line each)

- No token decides: `approval.approve` and `approval.refuse` are destructive tools (refused by credential in `admit`), and `approvals::person` refuses tokens, agents and unattended actors again.
- Turning requests on: `require_step_up`, `person`, `Authority::Full` under the lock; the switch's key is refused to `state.set`.
- Nothing runs as the asker: `run_approved` calls `admit(…, CONFIRMED)` with the approver's invoker, so a token passed there is refused (tested in `corlith-tools`).
- The intersection: `effective_principal` never returns an administrator and lists every permission explicitly, so `within_both` narrows rightly; the actor's ceiling is narrowed with it, so gate checks (`menus.administer`) see the intersection too.
- Own-only rights are judged for the approver's account with the intersected permissions; the asker's plan must succeed first, so neither side gains.
- An authority-changing or secret-taking tool cannot be proposed, whatever the list says (`admit_asking`).
- A stepped-up approver lends no step-up: the approved call is bound to `authority: false`.
- One conditional `UPDATE` under the gate's lock, which is a database lock too, decides; the same on all four backends by construction.
- Keys: a key is never given to another item except by the operator's release, and the basis (a revision id) changes if it were.
- Changes to the item itself between showing, approving and running: compared three times, and again inside the deletion's transaction.
- The reason and the input are shown as React text, never as markup or links; the frame says who wrote them.
- Requests are never text in the audit log; unbounded text columns are `LONGTEXT` on MySQL.
- Undo of grants and status goes through `change_grants_held` and `change_user_status`: step-up, the granter's own authority, `guard_account`, and `confirmed = false` fails closed.
- Undo of a document cannot store a secret document (`Edit` refuses), and no secret-holding kind is in the table.
- Undo's "changed since" is compared under the lock for all four ways (unit test in `undo.rs`).
- An undo's record is of the kind it made, so undo of an undo needs the same rights and step-up again.
- A redacted record is not undone and shows neither `now` nor `then`.
- The undo `POST` carries no statement of what was shown, and needs none: the record is immutable and the comparison is under the lock.

## Findings

### BP1. High. An approved deletion removes translations and cascaded items that were neither shown nor bound

**Where.**
- `crates/corlith-kernel/src/tools/content.rs` 1059–1127: `DeletePlan`, `deleted`, `basis`.
- `crates/corlith-kernel/src/tools/site.rs` 1556–1572: `remove_item`.
- `crates/corlith-entity/src/service.rs` 974–1030: `plan_delete`.
- `crates/corlith-entity/src/references.rs` 20: `MAX_REFERENCE_CASCADE = 1000`.

**What happens.**
- The plan of `content.delete` and `term.delete` is one line: the root item's title and type.
- Its basis is the root's latest revision only.
- The commit deletes the root, every translation (each is an entity of its own with its own revisions), and every item that refers to any of them through a `cascade` reference, recursively, up to 1000 entities.
- It also rewrites every `set_null` referrer as a new revision in the approver's name.
- None of this is in the plan, and none of it changes the root's revision. Adding a translation, or pointing other items at the root, after the person looked leaves the plan and its digest unchanged.

**Why it matters.**
- "What was shown is what runs" is the inbox's central promise, and deletion is the one thing the log cannot undo.
- An asker with ordinary edit rights can arrange it: point the items it wants gone at a harmless-looking item through a cascade field, then ask to delete "Old test page".
- The cascade is held to what approver and asker may both delete, so no right is gained. What is lost is the person's knowledge of what they approve.
- The forty-seventh review's AN4 found the same for `content.prune`. Its fix (`remove_listed`, `DeletionHold`) exists but is the operator's only.

**How sure.** Sure of the mechanism, by reading. Not run. It needs a `cascade` field for the cascade part; translations and `set_null` rewrites need nothing.

**Fix.**
- For a proposal, plan with `deletion_effects`: list what is removed and rewritten (titles the planner may see, counts for the rest).
- Make the basis a digest of every id and revision in that set.
- Commit with `delete_exactly` held to that set, opened to an approved call.
- For `term.delete`, also show and bind the terms below it, which move to the top.
- Exploit test first: add a translation and a cascading referrer between asking and approving; the approval must be a conflict.

### BP2. Medium. Whoever refuses a request may then read all of it

**Where.** `crates/corlith-kernel/src/governance/approvals.rs` 971–978 (`show`) and 1215–1259 (`refuse`).

**What happens.**
- `show` gives the input, the reason and the plan to "whoever decided it": `decided_by == actor.user_id()`.
- `refuse` sets `decided_by` and asks only for `approvals.decide`, not for the tool's rights.
- So a holder of `approvals.decide` who may not make the call (shown `readable: false`) refuses the request, opens its page again, and reads everything.
- The tool's own answer blanks the plan for this reason (`tools/approvals.rs` 629–633); the page does not.

**Why it matters.**
- The plan can hold the title of an unpublished item the viewer may not see, and the reason is free text.
- ARCHITECTURE and the guide both say such a person is shown none of it.
- It costs the attacker a visible, recorded refusal, so it is not silent.

**How sure.** Sure, by reading. No test covers it: the kernel and admin tests check `readable: false` only before a decision.

**Fix.** Make "decided" count only for an approval (an approver passed the tool's checks), or drop the clause and re-judge with the viewer's rights. Add the test: a decider without the tool's rights refuses, then `show` is still unreadable.

### BP3. Medium. Five of the six plans name the thing by an id only

**Where.**
- `tools/content.rs` 195–210 (`change_text`), 802–814 (`preview_change`), 1016 and 1483 (the bases).
- `tools/menus.rs` 430–440 and 589–599.
- `frontend/src/pages/Admin/Approvals/Show.tsx`, the "would" list.

**What happens.** What the approver is shown as the site's own account of the call:
- `content.unpublish`: "Dry run: would be unpublished; nothing was changed. <uuid>" and "Changes: published".
- `content.rekey`, `term.rekey`: the same with "key". Not the title, not the old key, not that the old key is retired for ever.
- `menu.remove`: "main: link <key> removed (N links)". Not the link's title or target, nor what becomes of links below it.
- `content.delete`, `term.delete`: the title, which is BP1's one line. Whoever may edit the item, the asker included, writes that title, and it is not cleaned of direction characters.
- Nowhere: whether the item is published, its public address, its languages, who owns it.

**Why it matters.** The guide tells the person to decide by what the call would do and not by the asker's words. For five tools the only words on the page that say what the thing is are the asker's reason and input. That turns the reason into the deciding text, which is the attack the frame is there to stop.

**How sure.** Sure, by reading the previews and the page.

**Fix.** Give a proposal its own description, made by the site as the planner may see it: type, title, published or not, public path, languages, owner, and for a link its title, target and children. Clean titles as the reason is cleaned. Drop "Dry run: … nothing was changed" on an approval page. Put the site's lines outside the "written by whoever asks" frame, or say which is which.

### BP4. Low. An agent's token can list everybody's requests on the web front

**Where.**
- `crates/corlith-kernel/src/tools/approvals.rs` 308–323: `LIST_TOOL`, `not_on: Agent`.
- `governance/approvals.rs` 948–962: `list` has no `person` check.
- `crates/corlith-kernel/src/api/tools.rs` 84 and 130: every token gets `Front::Api` on the web API.

**What happens.**
- `approval.list` is kept from agents by route, not by credential.
- An agent's token that has `approvals.decide` in its scope calls `/api/v1/tools/approval.list` and gets, for the whole site: which agents and accounts ask, for which tools, when, and who decided. No text.
- The test fixture's own agent token has that scope.
- `show`, `approve` and `refuse` do call `person`; `list` is the one that does not.

**Why it matters.**
- It is the pattern AE1 named (the boundary is the credential, not the URL).
- It is against the seventy-second review's BM6: who else works here is for people.
- It needs an owner who holds the restricted permission and puts it in the agent's scope, hence Low.

**How sure.** Sure, by reading. Not run.

**Fix.** `person(actor)` in `list`, as in `show`; or `agents::may_read`. Test with an agent token on the web front.

### BP5. Low. The builder's four notes: what covers each

| Guard | Does another check cover it? | Judgement |
|---|---|---|
| The expiry check in the deciding statement (`approvals.rs` 1014) | Mostly. `find` maps a waiting request past its time to `Expired` (334), and `approve` and `refuse` stop there. Not covered: a request that runs out between `find` and the statement, a window as long as three plans and a wait for the gate. | Keep it. Test `decide` directly on a row past its time (a unit test in the module can). The module reads `Utc::now()` and not the kernel's clock, which is why no integration test can reach the window. |
| The revoked-token check at approval (`standing`, 601) | Yes, for a revocation through the gate: `follow_askers` ends the request in the revocation's transaction. But that branch is untested too: no test revokes a token. Pause, block and agent deletion are tested; the last revokes and deletes at once. The two guards cover each other and neither is proven. | Two tests. Revoke through the gate and assert `Ended` before any approval. Set `revoked_at` in the table directly, as the expiry test does, and assert the approval ends it. |
| Undo's check that a person is present (`undo.rs` 674–678) | For a token: yes, twice (`require_step_up` refuses it; `log.undo` declares authority, so `admit` refuses it). For an unattended actor, the system or a plugin: **no**. `require_step_up` exempts an actor without an account and `Bearer::Unattended` (`governance/mod.rs` 2305–2315). Only the executor's `admit` stands before them, and only on the tool route. | No such caller exists today. The check is the only one inside `undo::undo`, so it needs its test: an unattended actor of an administrator's account must be refused. |
| 64 KiB of plan (`approvals.rs` 705–710) | No check; only the smallness of today's six outputs. `replan` (1022–1043) stores a new plan without the bound. | Apply the bound in `replan` too, and test it with a fake tool in the registry's tests or by a helper taken out of `consider`. |

**How sure.** By reading; `require_step_up`'s exemptions read directly.

### BP6. Low. Tests that prove less than their names or the documents say

**Where.** `crates/corlith-kernel/tests/undo.rs`, `crates/corlith-kernel/tests/approvals.rs`.

- **Undo of documents.** ARCHITECTURE lists about eighteen kinds (placements, listings, presentations, entry forms, stage sets, patterns, six settings documents, wording, translations). The tests undo a menu. For the others the table is a claim: whether the record's `after` equals the stored document, and whether `before` goes back through the import's checks, is unproven per kind. Failure is on the safe side (never ready), but the guide promises them. Fix: one table-driven test per document action: change by hand, undo, compare with the original, undo the undo.
- **`a_request_ends_with_its_asker`**: no token revocation, no deleted account, no changed credentials.
- **`an_approval_adds_nobodys_rights_to_anybody`**: declared permissions only. Nothing for own-only rights, nor for an administrator approving a narrow asker end to end (only the unit test of `within_both`).
- **`two_approvals_at_once_run_one_call`**: both calls run on one task and usually meet at the lock, but nothing forces the second past its first read. Hold the gate (`hold_local`) to make it certain.
- **`an_approval_is_of_the_plan_that_was_shown`**: changes the item itself; nothing for BP1's case.
- **`only_the_listed_tools_can_be_asked_for`** says "or holds a secret"; `user.create` is refused by the list. The secret rule is proven only in `corlith-tools`.

**How sure.** By reading the tests.

### BP7. Low. Who asked is not durably tied to what was done

**Where.** `approvals.rs` 1122–1133, 1196–1208; `tools/mod.rs` 157–170.

**What happens.**
- The tool's own record and the revision name the approver and the tool. Neither names the request, the agent or the token.
- `approval.approve` and `approval.outcome` name the request and the asker, but not the item (the input is never logged, by design).
- The request row is deleted thirty days after it ended. After that the log holds "agent X asked for `content.delete`, plan digest D" and "account A deleted item Y" in the same second. Only the clock joins them, and D can no longer be checked.
- For a refused or expired request, what the agent tried to delete is gone for good.
- Requests that end by themselves (asker gone, expired, plan replaced) leave no record; `approval.disable` records a count.

**Why it matters.** "Which agent got which item deleted, through whom" is the question this log is for.

**How sure.** By reading.

**Fix.** Carry the request id on the approver's actor for the one call, so the tool's record and revision name it. Put the target's id (not text) in `approval.ask`. Record an ending by itself, or at least the replaced digest.

### BP8. Low. The stored asker holds an address nobody reads; a restore revives decided requests

**Where.** `approvals.rs` 793 and 818 (`actor.recorded()` stored whole), 344–346 (only `source` read back); `corlith-backup/src/tables.rs` (`Emptied`).

**What happens.**
- The `asker` column keeps the caller's IP address and session digest for up to 37 days. The code reads only the front.
- The table is in a full backup, and so are tokens. A restore brings back, as waiting, requests that were refused or ended after the backup, if still within seven days.
- The copy without personal data empties the table: right.
- A deleted account's requests end in the deletion's transaction (the token join fails) and go within thirty days; `decided_by` of a deleted approver likewise.

**How sure.** By reading.

**Fix.** Store the front alone. End every waiting request on restore, as a restore already treats what may have been used since.

### BP9. Low. `plain` leaves invisible characters, and one direction mark

**Where.** `approvals.rs` 373–387; `events.rs` 296–299.

**What happens.**
- Removed: controls, U+200B–200F, U+202A–202E, U+2060–2069, U+FEFF, U+00AD.
- Left in: U+061C (Arabic letter mark, a direction character), tag characters U+E0000–E007F, variation selectors, U+034F, U+180E, the Hangul fillers.
- Tag characters are invisible to a person and readable by a model.

**Why it matters.**
- The command line's operator may be a coding agent (the agents guide says so). `corlith approval show` prints the reason to it unmarked.
- A refusal's note goes the other way through `approval.mine`, cleaned by the same function.
- Item titles inside the plan are not cleaned at all (BP3).

**How sure.** By reading the ranges.

**Fix.** Refuse or strip every character of category Cf and the default-ignorable code points, not a list. Mark the reason as data in the command line's output.

### BP10. Low. Between deciding and running there is more than a crash

**Where.** `approvals.rs` 1137–1152.

**What happens.**
- After the request is `approved`, the run and the outcome record follow in the same request.
- A server stop is documented. Not said:
  - if the request's future is dropped (the browser goes away), the same state results, and far more often — not checked whether the server drops handlers;
  - if writing the outcome fails, the call ran and the request stays `approved`, with a log line only;
  - nothing ever reconciles an `approved` request, and the asker is told "approved" for thirty days.
- It is never run twice, which is the property that matters.

**How sure.** The code paths by reading; the dropped future is an assumption about the server.

**Fix.** Run everything after the decision in a task of its own. Let the hourly sweep mark an `approved` request older than some minutes as "unknown, look in the log", with a record.

### BP11. Info. What the plan's digest leaves out

`approvals.rs` 361–369. It covers the tool, the input and the plan with its basis. It does not cover the request's id, the asker, or the reason. Two requests for the same call share a digest. Nothing follows today: the id is in the address, the reason cannot change once stored, and the session and CSRF token authorise, not the digest. ARCHITECTURE should say so. If the digest is ever used as proof of "this person saw this request", the id and asker belong in it.

### BP12. Info. The asker's hook runs in every account change

`approvals.rs` 517–562.
- After any `user.*`, `agent.*` or `api.token.*` record (sign-ups and mail confirmations included), an `UPDATE` with two `NOT IN` subqueries over all living tokens and agents runs under the gate's lock.
- With no waiting request the state index makes it cheap. With hundreds waiting and many tokens it need not be.
- A hook over its deadline fails the change it follows, which may be the blocking of an account.
- Fix: narrow by the accounts, agents or tokens the change names, or use correlated `NOT EXISTS`.

Also: `standing` (566–636) is a second copy of the web API's token rules and of `agents::standing` / `admit_call`. One function for both would stop them drifting (`docs/AGENTS.md` rule 5).

### BP13. Info. Documents that say what is not so

- ARCHITECTURE and guide: one who may not make the call is shown none of its text — not after refusing it (BP2).
- ARCHITECTURE: the list is "not offered on the agent front" — true of the route, not of the agent (BP4).
- ARCHITECTURE: "what was shown is what runs", and the threat row "the thing is changed between the look and the approval" — not for what a deletion takes with it (BP1).
- ARCHITECTURE, undo rules: "through the service that makes the change by hand". For a document it is the one-document import, as the table above it says rightly. The rule should say "or the import of that one document".
- ARCHITECTURE, undo rules: "It always takes the step-up" — an operator and an unattended actor are exempt from it; the person check is what holds there (BP5).
- Guide: does not say the asking token needs `admin.access` in its scope.
- `approval.disable` takes the step-up as a tool (it inherits `authority: true`) and none on the admin page. Any decider can turn the inbox off; only a full administrator can turn it on. Probably meant; not written down.
- ROADMAP's two entries say "awaiting independent verification" and list what is left out: accurate. Add BP1 to the inbox's list until fixed.

## What a person should read before release, in order

1. `crates/corlith-kernel/src/governance/approvals.rs` 1060–1153: `approve`, the five steps, and what is read before and under the lock.
2. `crates/corlith-tools/src/lib.rs` 592–616, 882–892, 1005–1042: `proposed`, `admit_asking`, `propose`, `run_approved`.
3. `crates/corlith-kernel/src/tools/content.rs` 1059–1127 with `crates/corlith-entity/src/service.rs` 974–1030: what a deletion shows against what it removes (BP1).
4. `crates/corlith-kernel/src/tools/site.rs` 1556–1594: `remove_item` beside `remove_listed`, the fix that exists for the operator.
5. `crates/corlith-kernel/src/governance/approvals.rs` 948–980 and 1215–1259: `list`, `show`, `refuse`, who reads what (BP2, BP4).
6. `crates/corlith-kernel/src/tools/mod.rs` 157–170 and 202–214: `within_both`, `person_present`.
7. `crates/corlith-kernel/src/governance/approvals.rs` 517–636: `follow_askers` and `standing`, the two guards that cover each other (BP5).
8. `crates/corlith-kernel/src/tools/content.rs` 195–210 and 802–814, `tools/menus.rs` 430–440 and 589–613: what each plan says to a person (BP3).
9. `crates/corlith-kernel/src/governance/undo.rs` 381–464 and 670–733: `how` (what a record is believed to say) and `undo`.
10. `crates/corlith-kernel/src/governance/mod.rs` 2305–2315: `require_step_up` and whom it exempts.
11. `crates/corlith-kernel/src/config_transfer.rs`, `EditChange::Restore` in `Edit`'s application, and `governance/mod.rs` `import_config_in` where `scope.restores()` is recorded.
12. `crates/corlith-kernel/src/governance/approvals.rs` 373–387 with `crates/corlith-kernel/src/events.rs` 296–299: what counts as plain text (BP9).
13. `frontend/src/pages/Admin/Approvals/Show.tsx` and `frontend/src/pages/Admin/Audit/Show.tsx`: what a person sees when deciding.
14. `crates/corlith-kernel/tests/approvals.rs` and `tests/undo.rs`, against BP5 and BP6.

## Status of the findings (added by the author of the fixes)

"Fix written" means fix written, awaiting independent verification. Each finding was checked
against the code first; none was wrong. Tests without a file are in
`crates/corlith-kernel/tests/approvals.rs`; "unit" is the test module of `governance/approvals.rs`.

| Finding | Status | Where | Test |
|---|---|---|---|
| BP1 | Fix written. The exploits were run on the unfixed code first: each deletion went through with what had joined since. The plan of a deletion stands on the id and the revision of every item it removes or changes, and the deletion is held to exactly that set inside its transaction. All of it is listed for the approver. What they may not see is counted by kind and **refuses the approval**; the request goes on waiting for somebody who sees it. More than 100 things cannot be asked for, and a request that grows past that ends. An asker who may not delete all that goes cannot ask. The other tools: taking down hides the translations too, and a new key retires the old one; both are said now. A menu link with links below it was refused already | `told.rs`, `items.rs` (`delete_set`), `tools/content.rs`, `corlith-entity/src/service.rs` (`DeletionHold::of`) | `a_translation_added_…`, `a_cascading_referrer_added_…`, `a_referrer_added_…`, `a_term_put_below_…` (all `…_after_asking_…`), `what_the_approver_may_not_see_is_counted_and_refuses_the_approval`, `what_nobody_could_look_through_is_not_asked_for`, `a_deletion_is_held_to_the_set_that_was_planned` (unit) |
| BP2 | Fix written. After the decision a full administrator reads on, and whoever approved, while they could make such a call still | `governance/approvals.rs` (`show`, `still_may`) | `refusing_a_request_does_not_open_it`, `an_approver_reads_on_with_the_rights_they_have_now` |
| BP3 | Fix written. Every tool that can be asked for describes its call, for the reader, in their language, with titles cleaned. The page and `approval.show` keep the site's words and the asker's apart, in parts with names of their own | `corlith-tools/src/lib.rs` (`Preview::describe`), `told.rs`, `tools/approvals.rs`, `frontend/src/pages/Admin/Approvals/Show.tsx` | `every_askable_tool_is_described_by_the_site`, `the_site_says_what_a_request_is_about`, `approvals.test.tsx`, `corlith-admin/tests/approvals.rs` |
| BP4 | Fix written | `governance/approvals.rs` (`list`) | `no_token_lists_the_requests` |
| BP5 | Fix written: the four tests, and one bound for the first plan and for a new one | `governance/approvals.rs` (`beyond`) | unit `a_request_past_its_time_is_not_decided`, `a_new_plan_is_bounded_like_the_first`; `a_request_ends_with_its_token_and_its_account`; `nobody_unattended_undoes_anything` (`tests/undo.rs`) |
| BP6 | Fix written. Every kind of document is changed by hand, undone, compared with all configuration and all claimed addresses, and the undo undone. Two kinds were taken out of the table. The interface's own wording does **not hold**: no import takes it, so its undo was always refused. `config.translation.unclassified` could not be tried: no document is recorded under it. A deleted menu or listing comes back without its translations, which is written down now | `governance/undo.rs` | `every_kind_of_document_is_put_back_exactly` (`tests/undo.rs`), the theme's settings in `corlith-admin/tests/themes.rs`; unit `two_approvals_held_at_the_gate_run_one_call`; `an_administrators_approval_stays_within_a_narrow_asker` |
| BP7 | Fix written. The request's id is on the actor of the one call: in the audit record's summary, and on the revision in a column of its own, hashed under a new form used only when there is one. `approval.ask` names what the call is about by its id. An ending by itself is recorded once (`approval.end`), at the latest by the hourly job | `governance/mod.rs` (`Actor::for_approval`), `governance/audit.rs`, `corlith-entity/src/chain.rs`, migration `0010_revision_approval` | `what_an_approved_call_records_names_its_request`, `the_hash_covers_the_approval_and_is_the_old_one_without` (`chain.rs`), `a_request_ends_with_its_token_and_its_account` |
| BP8 | Fix written. Only the front is stored. A restore ends every request that waited | migration `0012_approvals`, `corlith-backup/src/tables.rs` (`RequestColumns`) | `a_site_is_backed_up_and_put_back_by_the_operator` (`corlith-cli/tests/backup.rs`) |
| BP9 | Fix written, in one function others can use. It takes the list the interface's catalogues use already; the test compares it with Unicode's own data | `events.rs` (`plain`) | `nothing_unseen_is_left_in_a_plain_text` (`events.rs`), `a_reason_holds_nothing_unseen` |
| BP10 | Fix written. From the decision on it runs in a task of its own. After fifteen minutes without an end the hourly job marks a request `unknown` and records that | `governance/approvals.rs` (`decided`, `mark_unknown`) | unit `an_approver_who_goes_away_stops_nothing_half_way`; `what_stayed_approved_is_marked_unknown` |
| BP11 | Written down in ARCHITECTURE | | |
| BP12 | Fix written. The hook looks up the token, account and agent of the requests that wait by their keys. Whom a token stands for is decided by one function for the web API and the inbox | `governance/approvals.rs` (`follow_askers`), `api/auth.rs` (`token_caller`) | `a_request_ends_with_its_asker`, `a_request_ends_with_its_token_and_its_account`, unit `the_asker_as_the_inbox_sees_them_writes_nothing` |
| BP13 | Corrected in ARCHITECTURE, the guide and the ROADMAP | | |

The seventy-sixth review left two questions for this part.

- *As whom does an approved call run, and does its result go back to the agent?* As the approver,
  held to what the asker may do as well. The result goes to the approver alone; the asker reads the
  state, its own plan and the note of a refusal (`approval.mine`). `import.status` and
  `import.messages` cannot be asked for: only the six tools of `ASKABLE` can.
- *Has the person seen what is saved, when a schedule follows the save?* Not the whole item, so it
  was not right: a save made by an approved call no longer moves a publish schedule
  (`editorial/schedule.rs`, `made_by_the_person`; unit test
  `a_schedule_follows_a_person_at_two_fronts`).

Each guard was removed once and the tests run (rule 11), several guards to a build:

| Removed | Fails |
|---|---|
| The plan's basis names the item only, not what goes or changes with it | the four `…_after_asking_…` tests |
| A deletion is held to the planned set | `a_deletion_is_held_to_the_set_that_was_planned` |
| An asker must be allowed to delete all that goes | `a_cascading_referrer_added_after_asking_is_not_deleted_unseen` |
| What the approver may not see refuses the approval | `what_the_approver_may_not_see_is_counted_and_refuses_the_approval`; on the page, `approvals.test.tsx` |
| The bound on what is touched, and on the length of a plan | `what_nobody_could_look_through_is_not_asked_for`, `a_new_plan_is_bounded_like_the_first` |
| A new plan beyond the bound ends the request | `a_new_plan_is_bounded_like_the_first` |
| Reading on only after an approval | `refusing_a_request_does_not_open_it` |
| Reading on only with the rights as they are | `an_approver_reads_on_with_the_rights_they_have_now` |
| Only a person lists requests | `no_token_lists_the_requests` |
| The time limit, in the decision | `a_request_past_its_time_is_not_decided` |
| `state = waiting`, in the decision | `two_approvals_at_once_run_one_call` |
| Only a person undoes | `nobody_unattended_undoes_anything` |
| The request's id on the actor | `what_an_approved_call_records_names_its_request` |
| The request's id in the revision's hash | `the_hash_covers_the_approval_and_is_the_old_one_without` |
| The target's id in the asking record | `the_site_says_what_a_request_is_about` |
| The hourly job records an ending | `a_request_ends_with_its_token_and_its_account` |
| The hourly job marks a request `unknown` | `what_stayed_approved_is_marked_unknown` |
| The list of characters nobody sees | `nothing_unseen_is_left_in_a_plain_text`, `a_reason_holds_nothing_unseen` |
| Titles are cleaned | `the_site_says_what_a_request_is_about` |
| The invoker that plans for an asker is bound to reading | `the_asker_as_the_inbox_sees_them_writes_nothing` |
| The call runs in a task of its own | `an_approver_who_goes_away_stops_nothing_half_way` |
| The hook ends the requests of a revoked token | `a_request_ends_with_its_asker`, `a_request_ends_with_its_token_and_its_account` |
| A revoked token stands for nobody | `a_request_ends_with_its_token_and_its_account` |
| A restore ends the requests that waited | `a_site_is_backed_up_and_put_back_by_the_operator` |
| An approved call moves no publish schedule | `a_schedule_follows_a_person_at_two_fronts` |
