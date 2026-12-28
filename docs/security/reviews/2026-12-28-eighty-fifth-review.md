# Eighty-fifth review: the fixes of the eighty-fourth

Reviewed at `11ee2c4a` (batch13). Nothing in the product was changed.

**Result: one thing blocks the push.** The CA1 fix breaks 9 of the 11 tests in `crates/corlith-admin/tests/share_links.rs` (CB1). Otherwise I found no High or Medium problem: three Low and four Info. I found no request that passes now and was refused before, no half commit and no silently lost change.

## New findings

### CB1 (Low for a site, but blocks the push): with sessions kept in memory, no preview link can be made in a session
- **Where:** `corlith-http/src/session.rs:650` (`ended_among`), called from `governance/credentials.rs:206`.
- **How:** making or judging a link with a session now reads the table of stored sessions. An app built with `AppBuilder::memory_sessions()` does not have that table. `AppBuilder::testing` uses this by default, and the method is public for embedders. The request answers 500 with `no such table: tower_sessions`.
- **Shown (SQLite):**
  - `share_links` at `cbbe0f69`, before the fixes: 11 of 11 pass.
  - At batch13: 2 pass, 9 fail.
  - At batch13 with `.database_sessions()` added to that file's setup: 10 of 11 pass. The last failure is CB5.
- **Reach:** a normal site keeps sessions in the database and is not affected.
- **Smallest fix:** record no session on a link (`made_in`) when sessions are kept in memory, since nobody can end one of those singly. Or use `.database_sessions()` in the test file and document that links need stored sessions. The first is sounder, because `memory_sessions` is public.
- **Process:** the authors' `review84.rs` uses database sessions, so it did not show this. The older suite of the same feature evidently was not run after the fix.

### CB2 (Low): a link revives when the right is given back before the job runs (remainder of CA2)
- **Where:** `editorial/share.rs:884–899` (`LeftOver`).
- **How:** when the links cannot be read, or the 2 seconds run out before all are looked at, the record holds only the links found so far and the sessions. It does not hold whom the change was about. The job then asks who stands *now*. A permission or an agent's pause that was taken and given back within that minute leaves the link alive.
- **Contradicts:** the module's text ("nothing given back later revives one") and `docs/guide/agents.md:193` ("ends for good … when the agent is paused").
- **Shown on SQLite, PostgreSQL, MySQL and MariaDB**, with the table of links renamed away during the change:
  - `cb_a_right_given_back_before_the_job_revives_no_link`
  - `cb_an_agent_paused_and_resumed_before_the_job_has_no_link`
- **Smallest fix:** also store the named accounts, tokens and agents in `LeftOver`, and have the job end their links made before `left_at` without asking whether they stand. For a change that concerns everybody, either do the same (good links end too) or state the remainder in the text.

### CB3 (Low): the web API's answer for one translation names hidden items (remainder of BZ4)
- **Where:** `api/translations.rs:96` (`shown`), which never calls `items::withhold_references`.
- **How:** for a reference field with a value per language, `GET /api/v1/types/{type}/items/{id}/translations/{lang}` gives the raw ids of items the caller may not view. The item itself, `?language=fr` and the list of translations do not. By reading, the answers to adding and changing a translation use the same function. `docs/guide/web-api.md:301` promises "here and in every other answer".
- **Shown on all four databases:** `cb_a_translation_names_no_hidden_item`.
- **Smallest fix:** call `withhold_references` in `shown` after the fields are cut to the per-language ones.

### CB4 (Info): a full field tells that a hidden item is in it
- **Where:** `items.rs:231–266` (`keep_unseen`).
- **How:** a field takes at most two items and holds one visible and one hidden. A caller who sees one writes two and gets 422 "allows at most 2 values". The same write succeeds when nothing is hidden. The caller learns that a hidden item exists, not which.
- **Shown on all four databases:** `cb_a_full_field_does_not_tell_of_a_hidden_item`.
- **Smallest fix:** probably accept and document it. Dropping the hidden item would lose data, which is worse.

### CB5 (Info): expired links stay stored when their maker is deleted
- **Where:** `find_ended` in `editorial/share.rs` looks only at links with `until > now`. The older code deleted all of the account's links.
- **Effect:** the row, with the deleted account's id, stays until the hourly job. The link shows nothing meanwhile. I confirmed that the leftover row is the expired one and that `share::prune` removes it.
- **Test affected:** `attack_an_ended_link_shows_nothing_and_never_says_why` expects 0 rows, so it still fails once CB1 is fixed.
- **Smallest fix:** drop the time condition for accounts that are named, or run the prune in the test before it counts, if the hour is accepted.

### CB6 (Info): signing in again in the same browser separates the session from its earlier links
- **How:** signing in again as the same account while signed in gives the session a new stored key. Links made before keep the old key in `made_in`. When the owner then ends that session, those links still show.
- **Shown on all four databases:** `cb_a_session_signed_in_anew_ends_with_its_links`.
- **Weight:** it takes the password, and the links can be seen and withdrawn on the security page.
- **Smallest fix:** move `made_in` to the new key when the same account signs in again, or document it beside "signing out ends no link".

### CB7 (Info, by reading only): loans that ran out are not always followed at once
- **Where:** `governance/loans.rs:170` (`end`).
- **How:** `settle` names the account of an expired loan. `take_back` and `forget` also delete expired loans, but neither record nor name them. Links of that borrower are then not looked at with that change. Opening a link still asks the whole rule, so this matters only if the role is given again before the hourly job.
- **Smallest fix:** call `concerns` for every loan inside `end`.

## Part A: the fixes CA1–CA5

| Finding | Verdict |
|---|---|
| CA1 | Closed on a site with stored sessions. Remainders: CB1 (regression), CB6 |
| CA2 | Closed with a remainder: CB2 |
| CA3 | Closed (CB5 is a side effect; CB7 beside it) |
| CA4 | Closed |
| CA5 | Closed |

**The set-based way (`principals`, `holders`)**
- I found no difference from the single way.
- My test made 700 random accounts: active, blocked and waiting, with administrator roles, and with loans in force and expired. It also asked for an unknown id, a duplicate id, an empty set, and a site without the role every signed-in account has. Every answer and epoch matched on all four databases. 435 accounts resolved to a principal; the rest were nobody both ways.
- Agents, token scopes and caches I compared by reading only.
- **One way would still be safer.** The rule is now written twice and only tests hold the two together. Let the single way for a user call `principals` with one id.

**`token_stands_for`:** by reading, nothing passes that was refused before.

**`commit_now`, `Taken`, `apart`**
- By reading, a deadlock on MySQL or MariaDB undoes the whole transaction and poisons the scope. The change is then refused with an error, never half committed.
- With another connection waiting to alter the table of links, blocking an account went through in about 2.05 s on MySQL and MariaDB, and within the test's 10 s limit on PostgreSQL. The job then ended the links.
- By reading, the worst case is above 2 s: a statement started just before the limit can wait its own 2 s, and writing the record of what is left can wait again.
- 2,000 links took under 0.1 s on MySQL and MariaDB, 24 ms on SQLite. Revoking a token with 1,300 below it took under 0.1 s there too.

**`TAKES`:** by reading, I found no action that takes something and is classified as taking nothing, apart from the unrecorded loans of CB7.

**`made_in`:** it holds the digest a session is stored under, not the cookie's value. By reading, it is not serialised.

## Part B: the fixes BZ1–BZ10

| Finding | Verdict |
|---|---|
| BZ1, BZ5, BZ6, BZ7, BZ8, BZ9, BZ10 | Closed |
| BZ2 | Closed; remainder already in the ROADMAP (a plugin's change) |
| BZ3 | Closed; remainder already in the ROADMAP (sitemap page count, term pages) |
| BZ4 | Closed with a remainder: CB3, CB4, and the conditions on hidden ids already in the ROADMAP |

- **Writing back:** by reading, `keep_unseen` puts back only ids that were already stored in that field, so it cannot be used to forge a reference. The authors' test that nothing is lost passes (SQLite).
- **Not run, for the owner of the plugin area:** by reading, `plugin_content/person.rs:163` (`shown`) does not withhold references either. A plugin acting for a person would get the raw ids.

## What was run

- **My tests** on SQLite, PostgreSQL, MySQL and MariaDB: 9 tests. The 5 that show CB2, CB3, CB4 and CB6 fail on all four, as intended. The other 4 pass, but the table-lock test returns at once on SQLite.
- **Existing suites:**
  - `review84` (42), `access` (6): pass on all four databases.
  - corlith-db `connection` (18): passes on the three servers.
  - admin `review84_listings` (20), kernel `review84_listings` (6), `interface` (8): pass on SQLite.
  - `share_links`: fails on SQLite, see CB1.

## Not run or not read

- Not run: `cargo xtask ci`, clippy, and the rest of the workspace's tests, including `corlith-cli/tests/tools.rs`, which also uses preview links. **Run the full admin and CLI suites before the push**, since CB1 was missed that way.
- I took out no guard to see whether the authors' tests then fail.
- Part B's verdicts rest on reading plus the authors' tests, on SQLite only.
- Not read: the frontend, the plugin crates, the diffs of `tools/renditions.rs` and `paths/store.rs`, search and change feeds. Content export was only skimmed. I cannot say that no hidden id gets out through those.
