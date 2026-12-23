# Sixty-fifth review

2026-12-22. Account cards: the last open line of Phase 2, "Users as fieldable entities".

This is an agent review. It does not replace the required human review of these security-critical changes.

Scope: the feature as it stands at `becd0fb` (the tip of the working branch when the review began; the branch has moved since). Read: kernel `cards.rs` and its two test files, the card parts of the admin crate and its `tests/cards.rs`, the closed-type guards in `corlith-core`, `corlith-entity`, `corlith-plugin` and the kernel, the frontend card pages, `frontend/e2e/cards.spec.ts`, ARCHITECTURE "Account cards", every card line of ROADMAP, the eighteenth review from J1 and what later reviews say of it. I did not write the feature. Nothing was fixed, committed or pushed. The worktree is clean; installed packages, client build, target directory, the plugin build the tests made and all scratch files are deleted. The one server I started is stopped, by its process id. I started no container and changed nothing on the shared database servers.

How it was tried:
- **Existing tests, unmodified tree.** Kernel `cards` (21) and `card_translations` (6), admin `cards` (6) and the eight card tests of the cache harness: all pass on SQLite, PostgreSQL, MySQL and MariaDB. Entity `a_fixed_type_allows_one_subtype_and_no_reserved_field`: passes. Frontend unit tests of the people and site pages: 83 pass.
- **Browser.** `cards.spec.ts` in Chromium against a server built from this tree before anything was changed, production mode, SQLite, a port of its own: 2 of 2 pass on a fresh site. A second run on the same database: 1 of 2 (BF6).
- **Probes of my own** (five tests in the admin crate's harness, since deleted), run on the unmodified tree on all four databases with the same observations on each: 57 addresses of pages and the web API asked with a card's id and its account's id by a visitor, a plain account, an editor without `user.view` and an administrator, before and after the card is public and after a block; portraits; three-way first saves, two edits from one revision, a first save against a deletion, a save against a block; deletion; French pages; display names; error answers. A sixth probe (the audit log) ran on SQLite only.
- **Guards removed one at a time.** 66 in the server crates, each behind a switch so that one build served all, run on SQLite; 9 in the card form, edited one by one. Then the sources were restored and the probes built and run again.

## Verdict: go with conditions

The feature does what the Phase 2 line says, with one exception that concerns privacy (BF1, the portrait's file) and three gaps in what an account can actually do with a portrait or an `administrators` field (BF3, BF4, BF5). Nothing found is above Low-Medium. No generic path read or changed a card in any run, no page or API answer named a username, an address or a private field to somebody outside its audience, and every exploit test the eighteenth review's fixes name fails when its guard is taken out.

The reason the line gives for not being ticked, "the browser spec was written but not run", no longer holds: it ran and passes.

**The Phase 2 line can be ticked** (in the project's sense: written and verified by an agent, the human review still due) once:

1. BF1 is fixed, or accepted by the owner and written down as a limit, with the form's "Seen by" sentence no longer promising what the file does not keep.
2. BF3, BF4 and BF5 are entered as open items (or fixed), since the line and ARCHITECTURE name the portrait and the `administrators` audience as working parts.
3. BF6: the browser test made repeatable, and its "written, not run" comment and the two ROADMAP sentences that say the same corrected.
4. BF2: tests for the guards that carry weight alone (the consent narrowing, the three page guards). This may follow the tick; it should not be forgotten.

## What the line and ARCHITECTURE promise

| Promise | Judgement | Basis |
|---|---|---|
| A type `card` with one subtype, one card per account, fields, presentations and entry forms as for any subtype | Holds | Ran: second subtype, rename, delete and import without the subtype each refused, each by a guard whose removal fails a test. Read: structure pages take `card` like any type. |
| No authority data in the entity layer; reserved field names | Holds | Ran: the spy test; removing the reserved names fails `no_card_field_may_carry_an_authority_name`. Read: a save writes `entities`, `entity_revisions` and `account_cards` only; `link` reads `users.status` under a shared lock and writes nothing there (`cards.rs:1515-1549`). |
| No generic path reaches a card | Holds | Ran: sweep of 57 addresses; each of nine closed-type guards removed alone fails a test (one second-line guard does not: BF2). |
| Per-field audiences, no wider than the account agreed | Holds for values; not for a portrait's file (BF1); `administrators` has no way in (BF5) | Ran. |
| Nothing public by default; only the account turns its card on; never for blocked, pending or deleted accounts | Holds for pages, bylines and the API; not for a portrait's file (BF1) | Ran, four databases. |
| Bylines instead of usernames on every public page and in the API | Holds | Ran: front page, item page, search page, API item and list, sitemap: no username to a visitor or a plain account. Editors without `user.view` still see usernames in the admin lists (J13, recorded). |
| Someone else's card: `user.administer`, takeover rule, step-up, audited | Holds; J8's residue stands | Ran: each of the three checks removed fails a test; the step-up also fails the static coverage check. |
| Deletion removes the link in the same commit, then the card; hourly sweep | Holds | Ran: after a deletion no card row, translation row, revision or link is left, on four databases. |
| Translations inside the module | Holds | Ran: kernel tests; French pages follow the card (name and per-language field shown; the field gone at once when made `own`; 404 in both languages when the card is turned off). |
| "A portrait upload needs `media.upload`" | Incomplete: it also needs `admin.access` (BF3) | Ran. |

## The eighteenth review and its follow-ups

| Id | Judgement now | Basis |
|---|---|---|
| J1 | Closed | Ran. Host guard, capability parsing, hook policy, `permitted`, `view_restriction`, the entity service's refusal, the listing rule and the link's owner check: each removed alone fails `attack_a_plugin_cannot_read_or_write_cards`, `generic_entry_points_refuse_cards`, `a_card_carries_nothing…` or `attack_a_forged_card_is_not_any_accounts`. |
| J2 | Closed | Ran. Removing "never on" or only "a rename turns it off" fails `attack_an_administrator_cannot_turn_on_someone_elses_card`. K11 remains an owner decision. |
| J3 | Closed for audiences and pages; one guard untested | Ran. Ignoring consent for fields or for the pages mode fails `widening_…` and `authors_mode_…`. Taking the client's terms without narrowing them to what the form offers now fails nothing (BF2). Rest (notice to accounts, step-up for widening) open as recorded. |
| J4 | Closed | Ran. No limit, a counter moved by private saves, no trimming: each fails `own_card_saves_are_rate_limited_and_private_saves_flush_nothing`. |
| J5 | Closed for publication; names open | Ran. Without the permission check the self-registration test fails; without the header or the `noindex` mark the admin test fails. Display names: BF7. |
| J6 | Closed | Ran. `kept` removed fails `an_import_without_the_card_subtype_keeps_it`. |
| J7 | Closed; one race guard untested | Ran. Without `unlink`, without the delete after it, without the grace period: each fails a test. The status check where the link is written (`cards.rs:1531`) can go without a failure (BF2); in my race runs a first save against a deletion left no row without a link on any database. |
| J8 | Partly, as recorded | Ran. Step-up, takeover rule and a save that goes round the gate each fail tests. The write after the lock and the missing interleaving test stand. |
| J9 | Closed | Ran. Removing the permission from the own reach fails the scoped-token test. `may_see_email` keeps the pattern (`api/handlers.rs:417`), as recorded. |
| J10 | Open, unchanged | Read. `SettingsSchema::validate` sees no subtype (`cards.rs:407-419`); nothing prunes an audience when its field goes. |
| J11 | Closed | Ran. The forced default form removed on the form or on the save fails the entry-form test. |
| J12 | Open, unchanged | Read (`cards.rs:935-972`). |
| J13 | Recorded; two points done | Read: the "private" sentence now names the people-list viewers; a lost first save is told by the link, not by a key's name (`cards.rs:1272-1281`). Seen: editors without `user.view` still get usernames in the admin content list and dashboard. |
| K3 (nineteenth) | Closed; second line untested | Ran. Reference settings, reference values and the generic service's refusal each fail a test when removed. The skip of closed types among rendered references (`display.rs:974`) fails none. |
| K4 | Closed | Ran in part: `a_narrowing_is_written_before_the_counter_moves` fails when the counter is not moved. The step itself (`cards.rs:1058-1083`) by reading. |
| K5, AJ14 | Closed by reading | `cards.rs:1556-1592`: never the shown revision, by place in the chain. The tests ran and pass; I did not take these two lines out. |
| K7, K11 | Owner decisions, unchanged | Read; the pre-ticked box is there (BF2, last line). |
| M7 (twenty-first) | Closed | Ran. `break` to `continue` fails `a_cards_fallback_stops_at_its_own_language`. |
| V4, V6 (twenty-ninth) | Closed for cards | Ran: the cache harness's card page, deleted account's card page, French card page and card settings tests, both intervals, four databases. |
| AI2 (forty-second) | Closed by reading | `delete_translation` records its destruction (`cards.rs:1485-1489`). Not run. |
| AI13, AI18 | Open, unchanged; see BF8 | Read and seen. |
| Y1 (thirty-second), card trim and files | Closed by reading; one case seen | The deleted account's portrait was collected at the first collection past the grace period (ran). `y1_…` itself not run. |

**The K10 remark** ("their authors report each seen failing with its guard reverted, which a reader cannot verify") is answered for J1 to J9, J11, K3 and M7: I saw each fail.

## Findings

### BF1 — A portrait's file is public whatever the card is (Low-Medium; demonstrated on four databases)

**Place:** `frontend/src/components/FileInput.tsx:94` (the card form uploads without a visibility), `crates/corlith-admin/src/media.rs:190` (the default is public), `crates/corlith-kernel/src/media.rs:946` (a public file is served to anyone).

**Evidence.** An account uploads a portrait from its own card form while the site's cards are hidden. The form says of the field "Seen by: the account and people administrators". A visitor's `GET /files/<id>` answers 200 with `Cache-Control: public, max-age=300`. The same 200 after: the portrait's audience set to `own` (the card page drops the field at once), the card turned off (page 404), the account blocked, the account deleted. It ends only when the collection job removes the unused file after the grace period (seen: 404 after the first collection).

**Consequence.** The file's id is random and nothing lists it for a card that was never shown, so a stranger cannot find a portrait that was always private. But a portrait that was public once cannot be withdrawn by any of the means the feature offers: whoever kept the address keeps the picture, for as long as the card holds it. That is the one place where "shown no wider than the account agreed" and "never for blocked, pending or deleted accounts" do not hold. Unpublished content has the same property for its images; for a person's picture it weighs more.

**Suggested fix:** keep card files private and let `may_view` ask `cards::seen` for a file a card field shows (see BF4, the same branch), or sign short-lived addresses when the card is shown. At the least: say so in the form and in ARCHITECTURE, and enter an open item.

### BF2 — Guards that can be removed without a test failing (Low; demonstrated)

Of 66 server guards removed one at a time, 47 failed a test (kernel `cards`, `card_translations`, admin `cards`). The other 19 passed those and also kernel `nineteenth_review`, `entity_access`, `display`, `translations`, the kernel and admin unit tests, admin `people`, `structure`, `translations` and the card tests of the cache harness. The whole workspace suite was not run against them.

Carrying weight alone, and shown to matter:
- **`cards.rs:1195`**, the terms an account sends narrowed to what the form offers now. Removed: an own save claiming `biography: public, links: public` while the settings offer `administrators` was recorded as sent (seen). It only binds the account itself, in advance; it is still the invariant J3's fix states.
- **`admin/cards.rs:506`**, `user.administer` on someone's card form. Weakened to any admin-area permission: an account with `admin.access` alone opened another account's form (200, every field and the username) and could tell unknown ids apart (404). Every test uses an account without `admin.access`, which the 403 for that reason hides. Unmodified, the same request is 403 for known and unknown ids (seen).
- **`admin/cards.rs:562`**, `cards.administer` on the settings page: same pattern.
- **`admin/cards.rs:456`** with **`cards.rs:1113`**: no test has an account without `cards.edit_own`.

Second lines, each covered by another check (seen or read), so nothing gets through today:
- `cards.rs:1383` (a shared field in a translation: the entity layer refuses it with the same key), `:1391` (a translation's published state), `:1113`/`:1494` with the handlers' own checks, `:484` with the settings handler's, `governance/mod.rs:770` with `admin/cards.rs:521` (each alone still answers 403).
- `cards.rs:1109` and `:1531` (the active check before a save and where the link is written): the test's comment says "decided where the link is written", but the earlier check answers first.
- `display.rs:974` (closed types among rendered references).
- `admin/cards.rs:304` (the `agreed` member read only for one's own save): with it never read, no Rust test notices that a card saved through the form can no longer become public. Only the browser test would; I did not run it against that build.

No test at all: `cards.rs:801` (the account's own reach while it is not active), `:818` (field access on a card), `:889` (a translation in a disabled language is skipped), `:1326` (translation saves share the save budget).

Card form, 9 guards: 7 fail a unit test. Not noticed: `disabled={!own && !form.data.published}` (someone else may tick the box; the server refuses) and the pre-tick rule widened to every mode (`Card.tsx:53`).

### BF3 — A portrait cannot be uploaded from one's own card form without `admin.access` (Low; demonstrated)

**Place:** `crates/corlith-admin/src/media.rs:182` (`admin.access` before anything), `:73` (`allowed` asks `media.upload` only).

**Evidence.** An account with `cards.edit_own` and `media.upload` and without `admin.access`: its card form opens (200) and its `upload` prop says `allowed: true`; the upload answers 403 "missing permission `admin.access`". An account without `media.upload` has no portrait at all, as documented.

**Consequence.** The card form is deliberately open to accounts outside the admin area; the portrait is not, and the form offers it all the same.

**Suggested fix:** say `allowed` only when both hold, and decide whether card uploads need the admin area. Correct ARCHITECTURE either way.

### BF4 — A portrait stored as a private file is shown to nobody the card is shown to (Low; demonstrated)

**Place:** `crates/corlith-kernel/src/media.rs:867-872`: a private file is viewable through an item only if the viewer may view the item by the generic access, which refuses every card.

**Evidence.** A private file as portrait, the card public and the portrait `public`: the page lists the file as `private`, and a visitor's `GET /files/<id>` is 404. With no renditions configured (the default) nothing is shown.

**Consequence.** The only way to keep a portrait from BF1 today breaks it for the people it is meant for.

**Suggested fix:** the branch BF1 proposes.

### BF5 — The `administrators` audience has no way in (Low; read, and seen in the sweep)

`cards::seen` gives a holder of `user.view` the display name and the `administrators` fields. But nothing tells such a person a card's id: the people list has no card column (open item), the person's card form needs `user.administer` (`admin/cards.rs:506`), `GET /api/v1/users/{id}` names no card, and the account itself learns its card's address only while the card is public. So the audience works for a card that is public anyway, and otherwise for somebody who was given the id.

**Suggested fix:** the card column of the open item, shown to `user.view`, and the card's id in `/api/v1/me`.

### BF6 — The browser test cannot be run twice on one database (Low; demonstrated)

**Place:** `frontend/e2e/cards.spec.ts:9` expects "Cards are private on this site"; the same test sets the pages to `chosen` at `:17-21` and leaves them so. `frontend/playwright.config.ts:13` retries once in CI.

**Evidence.** Fresh site: 2 of 2. Same site again: the first test fails at line 9, 1 of 2. A retry after any failure past line 21 therefore cannot pass, and the specs that run after it get a site with bylines on and links public. The sixty-third review's unexplained failure of one card test is probably this.

Also: `:55` still says "Written, not run here"; it runs and passes.

**Suggested fix:** put the settings back at the end, and do not assert the hidden state without setting it first.

### BF7 — Display names take control characters, line breaks and other accounts' usernames (Low; demonstrated; part of J5's open rest)

Accepted as a public card's name: another account's username, "Site Administrator", a name with a right-to-left override (U+202E), with a zero-width joiner, with a line break, and the name another public card already has. Refused: empty, spaces only, more than 255 characters. Markup is stored and shown as text. Uniqueness and reserved names need the owner's decision, as recorded; refusing control and bidirectional formatting characters and line breaks in a byline needs none.

### BF8 — Turning a card on or off is written to the audit log as a content publication (Info; demonstrated on SQLite, seen on MariaDB)

An account's own save that turns its card on wrote `content.publish`, and the one that turned it off `content.unpublish`: `actor_name` the username, `target` the card's id, `target_kind` `content`, a revision hash. It happens while the site's cards are hidden too. The records reach the log when the follow-up runner next carries them, so a page of the log shows them or not by timing.

**Consequence.** Every holder of `audit.view` can pair card ids with usernames and see who switched a card and when, for cards nobody else may see; and the log calls a card content. It extends AI18 (the trim records), which is with the owner.

**Suggested fix:** decide with AI18. If kept, give the records a kind of their own.

### BF9 — What an account takes out of its card stays in up to four earlier revisions (Info; demonstrated)

A link removed from a card was still held by one kept revision after one, two, three and four further saves, and gone after the fifth. No page shows card revisions, and none says this. An account that wants a value gone must save four more times, within its save budget. The deletion of the account removes all of them (seen).

### BF10 — Withdrawing `cards.publish_own` leaves cards on (Info; read)

`write` asks the permission only when a card goes from off to on (`cards.rs:1188`); `would_be_public` does not ask it (`:728-743`). A site that takes the permission from a role keeps that role's cards public until somebody turns each off.

### BF11 — Documents and smaller points (Info; read against what was seen)

- ROADMAP, the Phase 2 line and the "Account cards" open item: "the browser spec … was written but not run" is out of date.
- ARCHITECTURE, "a portrait upload needs `media.upload`": and `admin.access` (BF3). "A blocked, pending or deleted account's card is public to nobody": true of the page, the byline and the API, not of a public portrait file (BF1).
- ROADMAP has J8's residue twice (the "J8 (rest)" line and the nineteenth review's "J8 (still open)").
- `/admin/content/card` answers 200 with an empty list to anyone with the admin area, where the other card addresses under `/admin/content` answer 404. Nothing is shown.
- The other sentences I compared match what I saw: the audiences, consent waiting for the account's next save, only the account turning its card on, a rename by someone else turning it off, the same 404 for unknown ids, other things' ids and hidden cards (same length to a visitor), `noindex` twice.

## The open items in ROADMAP

| Line | Judgement |
|---|---|
| Phase 2, "Users as fieldable entities" | Can be ticked under the conditions above. Replace the last sentence by the open items for BF1 and BF3 to BF5. |
| "Account cards … written, awaiting independent verification" | Verified here; close it, with BF1 to BF6 entered in its place. |
| "Account cards in other languages" | Verification done and the browser test run. Keep the three limits it names (no outdated state, the audit names the language only, no uniqueness per language). |
| No card column, no list of public cards | Stays. Add BF5. |
| `authors` mode cost, J12 | Stays. |
| Existing sites: owners no longer named by username | Stays until the release notes carry it. |
| Eighteenth review, the fixes J1 to J9 and J11 | Done and tested; each guard seen to fail its test. Can be closed. |
| J8 (rest), and the nineteenth review's J8 line | Stay; merge into one. |
| J3 (rest), J5 (rest) | Stay. Owner: notice or step-up when settings widen; uniqueness and reserved names; a separate `owner_name`. Add BF7. |
| J10 | Stays; not fixed. |
| J13 | Stays. Owner: usernames to editors, notice to the account, the "subtype" word. Add BF8. |
| Nineteenth review, the card parts (K3, K4, K5) | Done and tested; K5 by reading. The rest of that line is outside this review. |
| K7 and K11 | Owner decisions, unchanged. |
| Twenty-first review, test quality | Stays. For cards: the translation test does fail without the step-up, and the entry-point test fails for each of four outer guards removed; the audit record is still not read. |
| The card trim's audit record (AI13), AI18 | Stay. Owner for AI18, with BF8. |
| Cache harness lines | Not card-specific; not judged. |

## Checked and found sound

- **Generic paths.** As an administrator, an editor, a plain account and a visitor, no address under `/content`, `/term`, `/admin/content` (show, edit, revisions, references, preview, translations, new), no API address under `/types`, `/search`, `/paths/resolve`, `/users`, `/files` returned a card, its name or a field. The card's own page and API address, and the person's card form for `user.administer`, were the only readers. The web API has no card write. Content files and the content tools name `content`, `term` and menus only (read).
- **Privacy of pages.** Hidden site, card turned on by its account: 404 for a visitor and a plain account, the same body length as an unknown id and as the account's id. Public: the display name and the public field only; a field kept `own` absent on the page and in the API. Search (page and API) finds no card by name or by text. The sitemap names none. After a block: page and API 404 and no byline, at once, for the visitor who had just read them.
- **Usernames.** None to a visitor or a plain account on any address. `GET /api/v1/users/{id}` is 401 to a visitor and 404 to a plain account for any id.
- **Error answers.** Anonymous: sign-in redirect for every card address, known or unknown. No permission: 403 before the id is looked at. No CSRF token: 403.
- **Authority.** A card save touches no auth table (read; spy test ran). Someone else's card: 403 without `user.administer`, the step-up asked, the takeover rule held, never turned on (ran).
- **Other languages.** A translation is as visible as its card, in pages, bylines and the API (ran, kernel tests on four databases and my French pages).
- **Deletion.** Card, translation, all revisions and the link gone; page and API 404; no byline; the audit log holds no display name, biography or link of the card (it holds the username and address of the deleted account in `user.delete`, as for every account).
- **Concurrent saves** (four databases). Three first saves at once: one card, two "created meanwhile", rows equal to links every time. Two edits from one revision: one saved, one conflict. A first save against the account's deletion: either refused, or saved and then removed with the account; never a link left, never a row without a link. A save against a block: never public afterwards.
- **Consent.** A forged wider claim is recorded as what the form offers and no more (seen).
- **The static step-up check** noticed a step-up placed under a condition in `run_account_action`, by itself.

## Not checked

- The whole workspace suite, `clippy`, `fmt`, the frontend lint and type check, the full browser suite, the container stacks, Linux.
- The browser test against a build with a guard removed; other browser engines.
- Timing differences between an unknown id and a hidden card (J13 names them).
- Several server instances, and the write after the gate's lock interleaved with a role change (J8).
- A reverse proxy's or a browser's cache of a public portrait beyond the header it is given.
- The hourly sweep as a scheduled job (its function ran in the kernel tests), and the collection job as scheduled (I called it).
- The plugin host with a real package (the kernel test drives the host as wired).
- The configuration import of `card.settings` by a limited holder; J10 was read, not run.
- Removing a guard was tried on SQLite only.

Findings by reading only: BF5 (with the sweep as support), BF10, and in BF2 the lines marked as read. In the tables: J10, J12, K5 and AJ14, AI2, Y1's own test.

## Status of the fixes (2026-12-23)

Written by the author of the fixes, awaiting independent verification. The tests are in `crates/corlith-admin/tests/sixty_fifth_review.rs` (admin), `crates/corlith-kernel/tests/cards.rs` and `card_translations.rs` (kernel) and the frontend's unit tests. The guard table was made on SQLite.

| Finding | Status | What was done |
|---|---|---|
| BF1, BF4 | Fix written | What a card form uploads is private, and a private file asks the card on every request (`MediaService::view_right`, `cards::shows_file`): it is seen by exactly those who may see that field of that card now, through the same decision as the card's page (`cards::reached`), translations included, earlier revisions never. Nothing signed is given out through a card: its renditions have plain addresses, checked like the file's; every answer is `private, no-store`. A card newly takes no public file. Content that shows the same file decides for itself. Not converted: public portraits uploaded before; the form names them and asks for a new upload, and the guide says how to remove the old file (ROADMAP). The uploader and holders of `media.administer` see the file as before. |
| BF2 | Fix written | A test for each guard named that carries weight alone or had none (table below). The remaining second lines say so in the code. |
| BF3 | Fix written | Decided with least authority: one's own portrait is uploaded without `admin.access` through an address of its own, `POST /admin/account/card/files`, with `cards.edit_own` and `media.upload`, always private, the same pipeline and limits, and nothing else of the library. The form offers an upload only when it would be taken. |
| BF5 | Fix written | The people list has a card column (its readers hold `user.view`, which reaches every card); `GET /api/v1/me` names the caller's own card to a credential that reaches it. |
| BF6 | Fix written | Each browser test sets the card settings it needs, uses an account of its own and puts the settings back; one uploads a portrait and follows it as a visitor. |
| BF7 | Fix written | Display names are refused with control characters, line breaks, direction-changing and other unseen characters on every way in (own save, someone else's, a translation); joiners and emoji selectors stay possible. An older name does not keep a card from being turned off. Uniqueness and reserved names stay with the owner (J5). |
| BF8, BF10 | Owner decision | Described in the ROADMAP with a recommendation. Nothing built. |
| BF9 | Said, and proposed | The form and the guide say what earlier versions keep and for how long; removing them at once is proposed in the ROADMAP. |
| BF11 | Done | The sentences are corrected, J8's double line is merged, and `/admin/content/card` answers 404 like the other card addresses there. |

### Each guard removed once

| Guard removed | Test that failed |
|---|---|
| the terms an account sends narrowed to what the form offers | kernel `bf2_a_save_agrees_to_no_more_than_the_form_offers` |
| the account active: before a save; where the link is written; in its own reach (three guards) | kernel `bf2_only_an_active_account_reads_and_changes_its_card` (each) |
| field access on a card | kernel `bf1_a_file_seen_through_a_card_is_seen_there_only` |
| a disabled language is skipped | kernel `bf1_a_translations_picture_is_seen_as_far_as_its_card` |
| translation saves share the save budget; a translation is not published by itself; `cards.edit_own` to save and to delete a translation (four guards) | kernel `bf2_a_translation_is_changed_under_its_cards_rules` (each) |
| in the kernel: `cards.edit_own` for one's own card, `user.administer` before someone else's is written, `cards.administer` for the settings | kernel `bf2_the_module_asks_for_each_permission_itself` (each) |
| `user.administer` on someone's card (form, save, delete); `cards.administer` on the settings page | admin `bf2_the_card_pages_hold_their_own_permission_checks` (each) |
| `cards.edit_own` on one's own form and on removing a translation | admin `bf3_a_card_upload_opens_nothing_else` (each) |
| the terms read from one's own save | admin `bf1_a_portrait_is_seen_exactly_as_far_as_its_card` and two more |
| the card asked for its files at all | admin `bf1_a_portrait_is_seen_exactly_as_far_as_its_card` and four more |
| who may see the card; the field among those seen | the same test, kernel `bf1_a_translations_picture_is_seen_as_far_as_its_card` and one more (each) |
| a translation's file: the field per language; the language enabled | kernel `bf1_a_translations_picture_is_seen_as_far_as_its_card` (each) |
| a right through a card counts as the file's own; `getFile` signs for it; the card page signs | admin `bf1_a_portrait_is_seen_exactly_as_far_as_its_card` (each) |
| a card page with a private file stays cacheable | kernel `bf1_a_file_seen_through_a_card_is_seen_there_only` |
| an unsigned rendition asks who may see the file; it is refused for a public file | admin `bf1_a_portrait_is_seen_exactly_as_far_as_its_card`; `bf1_a_card_takes_no_public_file` |
| no new public file: on a card; on a translation; one already held is kept | admin `bf1_a_card_takes_no_public_file`; kernel `bf1_a_translations_picture_is_seen_as_far_as_its_card`; kernel `bf1_a_file_seen_through_a_card_is_seen_there_only` |
| one's own upload: `cards.edit_own`; always private; nothing signed in the answer | admin `bf3_a_card_upload_opens_nothing_else` (each) |
| the form asks for a private upload | admin `bf1_a_portrait_is_seen_exactly_as_far_as_its_card` and others; frontend `asks for the visibility its form's rules name` |
| display names: control characters; unseen characters; joiners allowed; nothing but joiners; an old name turned off | kernel `bf7_display_names_hold_only_what_can_be_seen` (each) |
| display names in a translation | kernel `bf2_a_translation_is_changed_under_its_cards_rules` |
| `getMe` names the card only to a credential that reaches it | admin `bf5_readers_of_a_card_find_it` |
| the form: someone else ticks the box; the first tick under `authors` only; the notice about public files; what earlier versions keep | frontend `cards.test.tsx` (each) |
| second lines, removed without a failure and marked in the code: `media.upload` in the own upload's handler, `cards.edit_own` and `cards.administer` in the two saving handlers | none; the kernel asks the same and is tested |

Second lines marked in the code and not removed again: a shared field in a translation, closed types among rendered references.

### What was run

- SQLite, PostgreSQL, MySQL and MariaDB: admin `cards`, `media`, `people`, `sixty_fifth_review`, kernel `cards`, `card_translations`, `media`, `file_uses`: 158 tests on each, all pass.
- SQLite, the kernel, admin, media, api and i18n crates whole: 1837 pass, 17 failed. One was a test that attached a public portrait (`y1_a_portrait_no_kept_card_revision_names_is_collected`; it uses a private one now and passes). The other 16 were not repeated, and not run on the tree without these fixes: ten in `assistant_checks` (the two read say that the local build image is out of date), five in `plugin_packages` and `seventh_review_plugins` ("access denied" on the compile cache's folder), and `administrators_revoke_a_publisher_key_and_its_plugins_keep_denying` (it expects one publisher key and finds the official one, too).
- Chromium against a server built from this tree, SQLite: `cards.spec.ts` twice on one site (2 of 2 each time), then `media.spec.ts` and `people.spec.ts` (9 of 9).
- Frontend lint and type check; 1221 of 1222 unit tests (`written.test.ts` compares paths with `/` and fails on Windows).
- Not run: `clippy`, the workspace's other crates, the full browser suite, Linux.
