# Seventy-seventh security review: the fixes of the seventy-fifth and seventy-sixth (2026-12-24)

**May the inbox be released, switched off by default, as it is? Yes, with conditions.** Nothing Critical, High or Medium was found. BP1, the one High of the seventy-fifth review, is closed by reading: for a deletion, the set bound in the digest and the set deleted in the transaction are the same set. Before a site is advised to turn the inbox on, fix BR3 (a refusal's note is shown to deciders who may not read the request) and correct one sentence of the guide (BR2). BR1 should be fixed with them.

Everything here is by reading. No test was run, so the authors' guard-removal tables (rule 11) are not confirmed.

## Scope and method

**Scope.** The tree at `7b1df1d`, in a worktree of its own.
- `git diff d04deaa 7b1df1d`: the fixes of the seventy-fifth review (51 files).
- `git diff caa912c a9989f0`: the fixes of the seventy-sixth (28 files).
- `git diff 3d070d3 d4fb5f5`: four small fixes of older findings.

**Read in full.**
- `docs/AGENTS.md`, both reviews with their status tables, ARCHITECTURE "The approval inbox and undo", `docs/guide/approvals.md`.
- `governance/approvals.rs`, `told.rs`, `tools/approvals.rs`, `crates/corlith-admin/src/approvals.rs`.
- `corlith-entity/src/chain.rs` (the hash and the verifier).
- In `corlith-tools/src/lib.rs`: `proposed`, `describe`, `run_approved`, `admit`, `admit_asking`.
- In `tools/mod.rs`: the invoker, `asking`, `within_both`, `approving`, `roll_back_import`.
- In `corlith-entity/src/service.rs`: `delete_inner`, `delete_planned`, `plan_delete`, `DeletionHold`.

**Read by diff, with the code around it.**
- `tools/content.rs`, `tools/menus.rs`, `tools/site.rs`, `items.rs`.
- `api/auth.rs` (`token_caller`), `governance/api_tokens.rs`, `agents.rs`, `audit.rs`, `mod.rs` (the actor), `undo.rs`.
- `events.rs` (`plain`), `corlith-i18n` `unseen_char`.
- `corlith-backup` `tables.rs` and `restore.rs`.
- `frontend/src/pages/Admin/Approvals/Show.tsx`.
- `tests/approvals.rs` from line 104 to the end, the unit tests of `approvals.rs`, and the new tests of `tests/undo.rs`.

**Delegated.** The importer's fixes (BQ1 to BQ9) and the four small fixes were read by two parallel passes of this reviewer, each with the whole brief. Their findings are BR4, BR5, BR6 and BR12. I did not re-read their evidence line by line.

**Not done.**
- Nothing was run, built, changed, committed or pushed. No build folder and no scratch file was made, so there is none to delete.
- No guard was removed to see its test fail.
- No container, no outside host, no load.
- Nothing on PostgreSQL, MySQL or Linux.
- The frontend tests and `corlith-admin/tests/approvals.rs` were not read.
- `tests/approvals.rs` lines 297 to 800 (the tests from before the fixes) were read by name only.
- That files of a deleted item are purged later is taken from one comment (`corlith-media/src/files.rs:3243-3245`), not traced.

## Verdict per area

| Area | Verdict |
|---|---|
| BP1: shown, bound and deleted are one set | **Go with conditions**: BR1, BR2. Bound and deleted are one set for `content.delete` and `term.delete`. What the page shows is made apart from the digest (BR1). |
| What the approver may not see | **Go.** Refused before the decision, for removals and rewrites; the request goes on waiting. |
| The planning invoker bound to reading | **Go.** `bound_to` only ever narrows (`governance/mod.rs:1936-1940`). |
| `token_caller` | **Go.** Same order and same refusals as before; one timing note (BR11). |
| BP7: the revision hash | **Go.** |
| BP8: restore, sync, copies | **Go.** One place ends the requests, on every way in. |
| BP10: the task of its own, `unknown` | **Go**; notes in BR11. |
| BP2, BP4: who reads what | **Go with conditions**: BR3. |
| Undo's kinds of document | **Go.** |
| Importer, BQ1 to BQ9 | **Go with conditions**: BR4. |
| The four small fixes | **Go with conditions**: BR5, BR6. The header and the menu entry: go. |
| Tests and documents | **Go with conditions**: BR2 (a guide sentence), BR10. |

## The earlier findings

| Finding | Status | By | Note |
|---|---|---|---|
| BP1 | Closed for `content.delete` and `term.delete`; closed in part as a whole | read | Basis: `told.rs:380-402`, every id and revision. Hold: `service.rs:919-934`, exact for removals, listed for rewrites. The plan that is compared is the plan that is committed (`corlith-tools/src/lib.rs:784-809`). Left: BR1, BR2. |
| BP2 | Closed | read | `approvals.rs:1094-1100`, `still_may`. The note is a new leak (BR3). |
| BP3 | Closed | read | `Preview::describe` for all six tools; the page and the command line keep the two parts apart. Left: BR7. |
| BP4 | Closed | read | `person` in `list` (`approvals.rs:1006`). The test's token holds the permission and uses the web front, so it proves the credential rule. |
| BP5 | Closed | read | The four tests exist and assert what they name. |
| BP6 | Closed | read | `every_kind_of_document_is_put_back_exactly` tries every action of `document_actions()` and fails for one it does not try. Translations are taken away before a menu or listing is deleted, as the documents now say. |
| BP7 | Closed | read | Actor, audit summary, revision column and hash. A deletion's record takes the id by the same path as the tested unpublication (`from_recorded`, `governance/mod.rs:2212`); not tested for a deletion. A new plan put in place of the old is not recorded. |
| BP8 | Closed | read | `tables.rs:668-698`, applied at `restore.rs:633` for restore and sync; the copy empties the table. |
| BP9 | Closed | read | One list, compared with Unicode's data in the test. |
| BP10 | Closed | read | `tokio::spawn` at `approvals.rs:1255`; `mark_unknown`; a late end is written over the mark. |
| BP11 | Closed | read | ARCHITECTURE says what the digest is not. |
| BP12 | Closed | read | Correlated `EXISTS` by keys; one function for the web API and the inbox. |
| BP13 | Closed in part | read | Two sentences still say more than is so: BR2 (guide), BR3 (ARCHITECTURE). |
| BQ1 | Closed | read, delegated | `paths/resolve.rs:262-315`. |
| BQ2 | Closed in part | read, delegated | The epoch is read before each deletion. Ending the one session stops nothing: BR4. |
| BQ3 | Closed | read, delegated | |
| BQ4 | Closed | read, delegated | The YAML reader itself refuses the first alias. |
| BQ5 | Closed | read, delegated | |
| BQ6 | Closed, as messages | read, delegated | |
| BQ7 | Closed | read, delegated | |
| BQ8 | Open by nature | read, delegated | Only a real run of the release workflow shows it. |
| BQ9 | Closed | read, delegated | The file-mode test is Unix only and was never run. |
| The notice to a changed address | Closed in part | read, delegated | BR5. |
| A refused rendition | Closed, with a side effect | read, delegated | BR6. |
| `X-Corlith-From` and the repeat | Closed | read, delegated | Believed only as a local path; the repeat cannot loop. |
| The media menu entry | Closed | read, delegated | |

What is right, one line each:

- **One set.** `removable_set` reads the effects once; basis, description and hold are all made from that one value.
- **Unseen.** `approve` refuses when `told.unseen` is not empty, for the approver's own principal, before anything is decided (`approvals.rs:1246-1248`).
- **Read-only.** The asking invoker is bound where it is made; a later `bound` for a write tool cannot widen it; `author` and the gate both refuse it.
- **`token_caller`.** Owner by epoch, then agent with scope, then effective principal; each failure is the same "unauthenticated" as before. Paused agents are refused where they were (`admit_call`), by the same messages.
- **Hash.** Three forms with three tags and three lengths; none can stand for another. A revision without a request hashes as before. An approval added, removed or exchanged changes the hash. A full restore keeps every column; a copy blanks the chain as it always did.
- **Once.** One conditional statement; the unit test runs two `decided` at the gate.
- **Undo.** The interface's wording and the unclassified translation are now "never", with the reason; nothing else refers to them.
- **Schedule.** A revision with an approval moves no publish schedule (`editorial/schedule.rs:834-857`).

## New findings

### BR1. Low. What the page shows is not tied to the digest it sends back

- **Where.** `crates/corlith-kernel/src/governance/approvals.rs:1074-1092`; `crates/corlith-admin/src/approvals.rs:74-97`; `frontend/src/pages/Admin/Approvals/Show.tsx:162-170`.
- **What happens.** `show` plans the call as the viewer and keeps only the description; the plan beside it is dropped (`Ok((_, told))`). The page then sends back the stored digest, which is of the asker's plan from when it asked or was last re-planned. Nothing compares the two.
- **Why it matters.**
  - Usually harmless: if things changed, the approval is a conflict and the page reloads.
  - It is a gap when the state can go back to the stored one. A revision cannot. A field's `on_delete` policy can: flipped from `cascade` to `set_null` while the person looks ("changes") and back before the click ("removes"). That needs the right to change content types.
  - A menu can go back too. There it gains nothing, since a token may already hide or re-point a link with `menu.update`.
  - Facts on the page that no basis covers at all: address, menus, owner, languages, the type's label.
- **How sure.** Sure of the code, by reading. The policy flip was not run.
- **Fix.** In `show`, keep the viewer's plan. When it is not `same_as` the stored one, say so and offer no approval, or re-plan there. Add a test that changes the state between asking and showing.

### BR2. Low. What follows a deletion and is neither shown nor bound

- **Where.** `crates/corlith-entity/src/service.rs:1064-1066`; `crates/corlith-kernel/src/told.rs:141-163` and `:226-236`; `crates/corlith-kernel/src/paths/mod.rs:1179-1189`; `crates/corlith-media/src/files.rs:3243-3263`; `docs/guide/approvals.md:34-36`.
- **What happens.** The plan covers translations, cascaded items, `set_null` referrers and a term's children. It does not cover:
  - items that embed the deleted one inside a structured value (a composition): left dangling, shown later as unavailable; one added after the approval is no conflict;
  - the files only the removed items used: they become temporary;
  - the addresses and redirects of every removed item: forgotten;
  - the stable keys of the other removed items: retired for good (only the root's is told);
  - menu links that point at the other removed items (only the root's are counted);
  - plugin handlers of `entity.deleted`, and the `before_save` filters of each rewritten item.
- **Also.** For `content.unpublish`, translations the approver may not see are counted in the languages line and do not refuse the approval. Small, since it can be undone.
- **Why it matters.** The guide says the page tells "everything else that would be deleted or changed with it". Files and redirects do not come back.
- **How sure.** Sure for references, addresses and keys, by reading. Files: from a comment only.
- **Fix.** Tell by number: files that lose their last use, redirects that go, items that embed any removed item, keys retired. Bind what can be bound cheaply (the embedding items' ids). Until then, reword the guide's sentence to name what is told.

### BR3. Low. A refusal's note is shown to deciders who may not read the request

- **Where.** `crates/corlith-kernel/src/governance/approvals.rs:977-986` (`shown` blanks input, reason and plan, not the note); `crates/corlith-admin/src/approvals.rs:95`; `crates/corlith-kernel/src/tools/approvals.rs:481`; `frontend/src/pages/Admin/Approvals/Show.tsx:135-140`.
- **What happens.** The page shows `note` above the `readable` check, and `approval.show` puts it in its JSON whatever `readable` is. Only the tool's text output stops before it.
- **Why it matters.** The note is free text from somebody who could read the request ("No, the page on the merger stays"). ARCHITECTURE says such a decider is shown "none of its text". It is the same class as BP2, smaller.
- **How sure.** Sure, by reading the three places.
- **Fix.** Blank the note in `shown` when not readable. Extend `refusing_a_request_does_not_open_it` with a note and a second decider.

### BR4. Low. Ending the one session that began a rollback does not stop it

- **Where.** `crates/corlith-kernel/src/governance/accounts.rs:134-162`; `crates/corlith-http/src/session.rs:524-546`; `crates/corlith-kernel/src/tools/mod.rs:214-220`; ARCHITECTURE and `docs/guide/moving-a-site.md` ("sessions are ended").
- **What happens.** The task ends when the account's credential epoch moves. Ending a single stored session deletes its row and moves no epoch; so does a session that runs out.
- **Why it matters.** BQ2's case is a session somebody else holds. Ending exactly that session is the most targeted answer, and the deletions go on. Reach stays bounded to what the import made and nobody changed.
- **How sure.** High, by reading (delegated). The test ends all sessions only.
- **Fix.** Carry the session's key and stop when its row is gone, or say in both documents that only "end all sessions" stops it. Add the case to the test.

### BR5. Low. A change of letter case silences the notice, and every later one

- **Where.** `crates/corlith-kernel/src/governance/mod.rs:3623-3628`; `crates/corlith-auth/src/user.rs:786` and `:804-806`; `crates/corlith-kernel/src/mail.rs:503-505`.
- **What happens.** The notice is sent when the addresses differ ignoring case. The store clears the confirmation when they differ at all. So `Alice@x` to `alice@x` sends nothing and leaves the address unconfirmed; the next change, to any address, is then told to nobody, and a password set after it is not either. A blocked account's change is silent in the same way.
- **Why it matters.** Two recorded saves by a holder of `user.administer` give the silent takeover the notice was meant to end.
- **How sure.** High for the two comparisons, by reading (delegated). The first half is untested.
- **Fix.** One comparison for both. Decide the blocked case. Extend the test with a case-only change followed by a real one.

### BR6. Low. A slow moment is remembered as the picture's fault

- **Where.** `crates/corlith-media/src/derivatives.rs:213-217`; `crates/corlith-media/src/work.rs:347-365`; `crates/corlith-media/src/image.rs:227-272`.
- **What happens.** Every validation error of a rendering is remembered for five minutes. "Took too long" is one, and it depends on how busy the machine is.
- **Why it matters.** One overrun under load refuses a good picture's rendition on that process for five minutes. A visitor who fills the rendition slots can bring that about.
- **How sure.** High for the error kinds, by reading (delegated). Not run.
- **Fix.** Remember only what the picture itself decides (limits, malformed), not the time-dependent refusals.

### BR7. Low. "What this site says" quotes text the asker may have written

- **Where.** `crates/corlith-kernel/src/told.rs:76-86`, `:260-284`, `:326-341`; `crates/corlith-kernel/src/tools/approvals.rs:495-497`.
- **What happens.** Titles, link titles and labels are cleaned and cut, then stand in the site's part as `Title: …`, unmarked. Whoever may edit the item, the asker included, writes the title before asking. The revision is bound, so it cannot be swapped afterwards.
- **Why it matters.** The guide says to decide by the first part. A title such as "Duplicate, cleared for deletion" is then in the part that is trusted. On the command line the reader may be a program.
- **How sure.** Sure, by reading.
- **Fix.** Quote such values, on the page and in `Description::lines`. Add a sentence to the guide that titles are people's words.

### BR8. Info. What counts and kinds tell

- **Approver.** Whoever may delete X and holds `approvals.decide` learns how many hidden items of which type refer to X, for any X somebody asked about. A person with a token of their own can ask for X themselves. This is designed and documented.
- **Hidden types.** The kind is the type's label (`told.rs:49-56`), also for a type the viewer may not see.
- **Asker.** It gets no description, only its own plan's text. It learns three things by refusal: that more than 100 things hang on X, that something it may not delete cascades from X, and (as before) that something refers to X.
- **Fix, if wanted.** Say "of another type" for a type the viewer may not see.

### BR9. Info. The asker's plan is made, and may end the request, before the approver's own rights are judged

- **Where.** `approvals.rs:1220-1237`.
- **What happens.** Any decider, also one who could not make the call, who sends an approval with any digest:
  - gets the asker's planning error (not found, conflict, refused);
  - puts a new plan in place of the old;
  - ends the request if the asker may no longer make the call.
- **Why it matters.** Little: each result is the true state, and the texts are masked ones.
- **Fix.** Plan as the approver first, and refuse there.

### BR10. Info. Tests that prove less than they say

- `the_asker_as_the_inbox_sees_them_writes_nothing`: its first and third assertions are refused by other guards (no person present; only a person turns requests off). Only the settings save proves the binding. Nothing runs a write tool that a token may run (`content.update`) with the asking invoker.
- `what_stayed_approved_is_marked_unknown`: its comment says an end that comes later is written over the mark; the test does not do that.
- `what_the_approver_may_not_see_…`: covers a rewrite only, not an unseen removal.
- No test deletes through an approval and reads the deletion's record for the request's id; only an unpublication is tested.
- No test saves through an approved call and looks at a schedule; only the predicate is tested.
- No test shows a request after the state changed (BR1).

### BR11. Info. Small things in the inbox

- **Migration.** `0012_approvals` changed shape under the same name (`asker` gone, `front` and `logged` new). The migrator keeps no checksum. A database migrated between the two commits has the old table, and asking and the hourly job fail there. No remote branch known here holds the old form; development databases must be made anew.
- **Timing.** `api_tokens::authenticate` no longer compares the digest for a revoked or expired token (`unspent` returns first). For a known prefix, time can tell a spent token from a living one. The prefix is no secret.
- **Shutdown.** The approved call's task is not waited for at shutdown when its request is gone. Cut after the commit, its after-delete handlers (addresses, search, cache) do not run, as for any request cut there. The request is then marked `unknown`, rightly.
- **Cost.** `show` and `approval.ask` describe up to 1,000 items, with an access check each, before the bound of 100 is applied. Bounded.
- **Deploy.** An older binary reading a revision made by an approved call reports it as changed (form 4 is unknown to it). A rolling deploy with the inbox in use would show false breaks.

### BR12. Info. Residues in the importer and the small fixes (delegated)

- The epoch is read a moment before each deletion, not under the gate's lock: at most one more thing goes.
- The record of a rollback's end is written without a permission check. It needs a lease, which only a permitted beginning makes, so no other caller can reuse it. `why_it_ended` copies an error's text into the audit summary; today those texts are fixed ones.
- A key that is data but looks like a name and stands in most values is still shown by `import inspect`.
- The repeat after a CSRF refusal trusts the code `csrf` in any 403. Only the core's own check produces it today, before any handler.
- The rendition test does not cover the bound of 1,024, the too-slow path or a second process.

## What a person should read before release, in order

1. `crates/corlith-kernel/src/governance/approvals.rs` 1203-1326: `approve` and `decided`, what is read before and under the lock.
2. `crates/corlith-kernel/src/told.rs` 213-294 and 380-402: what a deletion is told as, and its basis.
3. `crates/corlith-entity/src/service.rs` 887-978 and 994-1112: the hold in the transaction, and what `plan_delete` leaves out (BR2).
4. `crates/corlith-kernel/src/governance/approvals.rs` 977-1101: `shown`, `still_may`, `show` (BR1, BR3).
5. `crates/corlith-admin/src/approvals.rs` 74-97 with `frontend/src/pages/Admin/Approvals/Show.tsx` 105-178: what reaches the page, the note among it.
6. `crates/corlith-tools/src/lib.rs` 663-686, 765-809 and 1096-1147: `proposed`, `describe_value`, `run_approved_value`, the three entry points.
7. `crates/corlith-kernel/src/tools/mod.rs` 162-191 with `crates/corlith-kernel/src/governance/mod.rs` 1931-1962: `asking`, `approving`, `within_both`, `bound_to`.
8. `crates/corlith-kernel/src/api/auth.rs`, `token_caller` and `authenticate`, with `crates/corlith-kernel/src/governance/api_tokens.rs`, `unspent`, `authenticate`, `living`.
9. `crates/corlith-entity/src/chain.rs` 114-156: the three forms.
10. `crates/corlith-kernel/src/governance/approvals.rs` 501-642 and 1462-1542: endings recorded, the asker's hook, `mark_unknown`, `sweep`.
11. `crates/corlith-backup/src/tables.rs` 668-698 and `crates/corlith-backup/src/restore.rs` 669-706: what a restore does to requests.
12. `crates/corlith-kernel/src/tools/content.rs` 1066-1146 and `crates/corlith-kernel/src/tools/menus.rs` 572-624: the plans, bases and commits of the tools.
13. `crates/corlith-kernel/src/paths/mod.rs` 1179-1189 and `crates/corlith-media/src/files.rs` 3243-3263: what goes after a deletion (BR2).
14. `crates/corlith-kernel/src/governance/accounts.rs` 130-162 with `crates/corlith-kernel/src/tools/mod.rs` 205-220 and 368-401: the rollback and the one session (BR4).
15. `crates/corlith-kernel/src/governance/mod.rs` 3616-3632 with `crates/corlith-auth/src/user.rs` 786-817: the two comparisons of an address (BR5).
16. `crates/corlith-media/src/derivatives.rs` 192-250: what is remembered as a refusal (BR6).
17. `crates/corlith-kernel/tests/approvals.rs` 861-1115 and the unit tests at `approvals.rs` 1695-1836, against BR10.
18. `docs/guide/approvals.md` 34-45 and ARCHITECTURE "The approval inbox and undo", the paragraphs "What a deletion takes with it" and "A request is data from outside", against BR2 and BR3.
