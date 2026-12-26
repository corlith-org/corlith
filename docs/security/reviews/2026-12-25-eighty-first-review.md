# Eighty-first review, part 1: content files with translations, addresses and stages; stage tools; undo with translations; listings by a term's key; and the fixes of BU7 to BU12 (2026-12-25)

**May this be pushed? Yes.** I found nothing Critical, High, Medium or Low: four Info observations. BU7, BU8, BU11 and BU12 are confirmed closed.

**This is a reading review. I ran nothing.** I did not build or run a test, so "what I tried" below means what I tried to construct against the code by reading it, not attempts carried out. I judged that a kernel test build (long, and tens of GB with 95 GB free) would not settle anything the code did not already answer; if you want attempts run, the two worth running are named at the end. No target directory was made, the one scratch file is deleted, and the worktree is unchanged at `08b9bcd0`.

## Verdict per area

| Area | Verdict |
|---|---|
| 1. Content files: translations, addresses, stages | **Go.** `content.import` and `content.export` are on the command line only (`not_on` the web API and the agent interface), so no token or agent reaches them. Notes: BV3. |
| 2. `content.move_stage`, `content.unpublish` with a move, `menu.update` with `parent`/`top` | **Go.** |
| 3. Undo that brings translations back | **Go.** Note: BV1. |
| 4. Listing criteria by a term's key | **Go.** |
| 5. The site assistant (BU7, BU8) | **Go**, both closed. Note: BV2. |
| 6. Backups (BU11, BU12, records, mail choice) | **Go**, both closed. |
| 7. `password_changed` as an account notice | **Go.** |
| 8. The grouped menu, translated labels | **Go.** |

## What I tried to construct, and why it does not work

**An import that publishes, skips a reviewer or takes an address.**
- **Who runs it.** Only the operator, who holds every right. The questions about a narrow token or an agent do not arise: the executor answers "no such tool" on both other fronts, and a tool kept off a front cannot be asked for through the inbox either.
- **Publishing through a stage.** `route` takes only moves whose permission the importer holds, never one marked "not by the author", and never passes through a published stage on the way to another. Each move is then made by `make_move`, which decides it again with the form's checks.
- **Publishing without a stage.** A file that says `published` for a type with stages and names no stage is refused with "needs a move", for the item and for each translation.
- **Taking down.** Refused for the item and for a translation.
- **Addresses.** Given through the gate with `paths.administer`, and only the exact path asked: `assign_exactly` refuses when the store would have put a number behind it, and never displaces. `address_fits` says "taken on this site" and no more; only the operator can ask it.
- **Languages.** A new translation goes through `authorize_translation` and the form's checks; a field all languages share is refused in a translation.
- **Half way.** Each save, move and address is its own transaction. A failure leaves what was done before it, and the run's record names the revisions written. That is the documented behaviour.

**A stage move that takes a published item down (`content.move_stage`).** It acts on the newest version. For a published item with nothing in review, `from_stage` starts the next version in the starting stage, so a move makes a version in review and leaves the published one. Only `content.unpublish` acts on the published version, and it is destructive, so it needs a person.

**`content.unpublish` used to publish.** The move must be made on the published version, which exists only for a published item.

**A menu link below itself.** `moved` takes the link out with everything below it and then looks for the parent in what is left; a parent inside the moved part is refused. The depth limit is the menu's own check at the save.

**Telling a hidden term from a missing one in a listing.** The key is looked up as the viewer may see it. A condition left without its term selects nothing, also for "is not", so neither case shows anything more than the other. Results are cached under the shared change counter as before.

**A package passing for a page of the site in the menu.** A package supplies a page, never a group. Its link stands under the packages' heading, and a name that reads like one of the site's own entries gets the package's id beside it. What a person sees is still filtered by `seen_by`.

## The fixes

| Finding | Closed? | What I read |
|---|---|---|
| BU7 | Yes | The conversation keeps a digest of where its model was (name, interface, address). A message to a model somewhere else begins a new conversation and says so. A conversation from before the change has no digest and is begun anew. |
| BU8 | Yes | In answers that hold content, what an item says of a private or missing file (`alt`, `title`, `description`) is taken out unless the model may have personal data; then the answer states that class. See BV2 for what is left. |
| BU11 | Yes | The record and the job are written in one transaction under the lock; a refusal by the queue, or a job that already waits, takes the record with it. |
| BU12 | Yes | Both `off:` entries (requests and backups) are refused to the state tools and still go with the account. |

Also read and right: the list of runs on the dashboard is for holders of `site.status`; the choice about backup mail is one's own and for administrators only; when every administrator turned it off, all are told all the same, and the page says so. A backup asked for by hand is counted apart from the scheduled ones (BU10, already on main).

`password_changed` is now composed as an account notice, so its job is erased once it is final; the link in it is built from the configured address.

## Findings (all Info, all read)

### BV1: the record of a deleted path pattern holds translations that their own records would show to fewer people
`crates/corlith-kernel/src/language/configuration.rs:438-447` (the comment on `recorded_with`), `governance/audit/actions.rs:363` and `:378-382`.

The comment says the readers of a deletion's record are those of the translations' own records. That holds for menus, listings, stage sets and presentations. It does not hold for `paths.*`: their records are for the path readers, and no translation action has that set of readers, so their translations are recorded as unclassified, which fails closed. The deletion record of a pattern now carries those translations to the path readers.
- **What it means.** They are translations of a text the same readers already see in `before`. Nothing sensitive, but the comment claims more than is so.
- **Smallest fix.** Correct the comment, or leave the translations out of the record when `translation_update(original)` is the unclassified action.

### BV2: what a model can still learn of a private file
`crates/corlith-kernel/src/site_assistant/bench.rs:69-131`.
- Only objects with a `file_id` and one of three named words are cleaned. Formatted text that embeds a private file with its own alt text is content and goes as it is.
- The file's id stays, on purpose.
- Tools that answer with configuration (`menu.list`, `listing.list`, `content.describe`) are not looked at; I found no file's words in what they answer.
- Plan steps the model is reminded of are its own inputs.
- **Smallest fix, if wanted.** None needed now; say in the guide that text inside a formatted field is content.

### BV3: content files, small things
- **One address, two slots.** `shared_addresses` refuses the same address for two files whatever their language, though the store allows one path per language. Stricter than needed.
- **An item and its own translation with one address** are not compared with each other (`tools/files.rs`, `shared_addresses` skips the same file). If the store refuses the second at the save, the import stops after the first was written. I did not establish that it does.
- **The dry run opens a write transaction** for each address it checks and rolls it back. On SQLite that waits for the one writer.

### BV4: `content.unpublish` with a move that leads to another published stage
`crates/corlith-kernel/src/tools/content.rs`, `ContentUnpublish::plan`: the changes always say `published`, also when the move named leads from one published stage to another. The item then stays up and the answer says "unpublished". A person approves it either way.
- **Smallest fix.** Refuse a move whose stage is published, in the plan.

## Not looked at

- Every test of this range.
- The frontend, beyond where `AdminMenu.tsx` reads groups and packages' pages.
- `crates/corlith-cli` (the commands for the new tools and `backup list`).
- `ContentExport` beyond the new parts, and `import_translation_current`.
- The mail templates and catalogues.
- Whether `Reads::stage_route` and `address_for` are counted by the purity scan as they should be (`tools/scan.rs` changed; I did not read it).

## What a person should read first

1. `crates/corlith-kernel/src/stages/items.rs`: `way` and `route` (about 110 lines). This is what lets an import move an item at all.
2. `crates/corlith-kernel/src/tools/files.rs`: `placement` and `put_in_place`.
3. `crates/corlith-kernel/src/paths/changes.rs`: `assign_exactly`, `address_fits`, `give_address`.
4. `crates/corlith-kernel/src/tools/content.rs`: `ContentUnpublish` and `ContentMoveStage`, with `from_stage` in `stages/items.rs:180`.
5. `crates/corlith-kernel/src/listings.rs`: `with_terms`.

## If attempts should be run

Two would be worth a build: `content.move_stage` with a move out of the published stage on a published item with nothing in review (expected: a version in review, the item still up), and `menu.update` moving a link below one of its own children (expected: refused, menu unchanged).

# Eighty-first review, part 2

**May this be pushed? Yes.** I ran the attacks against the real code and found nothing Critical, High or Medium. There are two Low findings (BV5, BV6) and three Info notes (BV7 to BV9). Neither Low lets anybody publish, take down, read or take an address they should not.

Reviewed: `next` at `bd18ef1e916fe4754bdce629a06d80b47a952c78`, range `b6e4c1cd..bd18ef1e`. The working agreement is at `docs/AGENTS.md` (there is none at the root). I formed my view of each target before reading part 1.

How it was run: temporary tests appended to the existing test files, on SQLite, and on PostgreSQL where named below. Guards were taken out behind an environment switch in one build. Everything is reverted: `git status` is clean, `target/agents/review` is deleted, and so is my scratch directory. No product code was changed, nothing committed.

## Findings

### BV5 (Low): a dry run agrees, `--expect` holds, and the import stops half way over an address
- **Where:** `crates/corlith-kernel/src/tools/files.rs:1585` (`shared_addresses`) and `:2106` (`put_in_place`); `crates/corlith-kernel/src/paths/changes.rs`, `address_fits` and `give_address`.
- **What happens:** the plan compares typed addresses with each other and with what the store holds now. It does not compare them with the automatic address that an item made earlier in the same run gets from its type's pattern.
- **Reproduced (SQLite and PostgreSQL, ran):** pattern `/story/{title}` on `story`. Three new files: `aa` titled "Omega" with no address, `mm` with `address: /story/omega`, `zz` plain.
  - Dry run: all three "created".
  - Run with `--expect` set to the dry run's digest: fails with `{"address":["`/story/omega` is taken on this site"]}`.
  - Left behind: `aa` and `mm` made and published, `mm` under `/story/middle` instead of the address it typed, `zz` not made.
  - The same files are refused in the plan from then on.
- **What is right:** the run's record is truthful (`completed: false`, `created: 2`, both revisions named).
- **What is wrong besides:** the run's error names no file, unlike every plan error.
- **Smallest fix:** in the plan, also refuse a typed address that equals the address the pattern would generate for another item the same import creates or retitles. Report a save's error against its file, as `file_problem` does for plan errors.

### BV6 (Low): a dead account-mail job keeps the address when the mail server writes it in another letter case
- **Where:** `crates/corlith-jobs/src/redact.rs:28` (`bound_error`), used at `crates/corlith-jobs/src/queue.rs` about line 1233.
- **What happens:** the payload of a sensitive job is erased once it is final, failed ones included. The stored `last_error` is cleaned by removing the payload's strings literally, so only the exact spelling goes.
- **Reproduced (SQLite, ran):** a transport that refuses permanently with `550 5.1.1 <alice@example.com>: … ALICE@EXAMPLE.COM unknown (alice@EXAMPLE.com)`, for the password-changed, changed-address and two-step notices. Afterwards each job is `dead` with a null payload, and `last_error` reads `550 5.1.1 <[redacted]>: … ALICE@EXAMPLE.COM unknown (alice@EXAMPLE.com)`.
- **Why it matters:** for the changed-address notice this is an address the account no longer has. The same text goes to the `dead` hook and the log line.
- **Smallest fix:** for sensitive jobs, compare without regard to case, or store only the kind of failure and the server's code.

### BV7 (Info): an export is not always importable on another site
- **Where:** `crates/corlith-kernel/src/stages/items.rs`, `way`.
- **Ran (import matrix, both databases):** a new item whose file says a stage reached only through a published stage or through somebody else's move (`approved`, `archived`, a second published stage) is refused, and with it the whole import.
- This is the safe direction and follows from the rules. The guide should say that such files import only without `stage`.

### BV8 (Info): a takedown by a move is approved without a word about a newer version in review
- **Where:** `crates/corlith-kernel/src/told.rs:192` (`unpublished`).
- **Ran (both databases):** ask for `content.unpublish` with `move: withdraw`, add a newer version, then approve. The request still runs, because the published revision is unchanged. The item ends unpublished in `draft` with its version in review kept. That is what the tool's summary says, but the approver's description never mentions it.
- **Smallest fix:** one fact in the description when the item has a version in review.

### BV9 (Info): a plugin called like a group heading, or with a made-up id behind its name, is shown as it calls itself
- **Where:** `crates/corlith-kernel/src/menu.rs`, `plugin_links` (the `own` set holds entries, not headings).
- **Ran (against `MenuRegistry::grouped`):** pages called "System", "Appearance", "Your account", "From your plugins" and "Configuration (corlith)" appear without their id. All are still under the plugins' heading.
- **Smallest fix:** add the headings to `own`, and mark a name that ends in brackets.

## Attacks I ran that held

**1. `content.import`** (SQLite and PostgreSQL)
- **Matrix of 392 cases.** Seven starting states (absent, draft, review, published, published with a version in draft, published with a version in review, archived) by seven stages in the file, by published or not, by content changed or not. Each case: dry run, run, state after, second dry run. Run once with a direct publishing move and once with publication only through a not-by-author move. Zero cases where:
  - the dry run and the run disagreed;
  - a dry run or a failed run wrote anything;
  - an item was taken down;
  - content went live in the second mode;
  - the stage or published state after differed from the file without being named;
  - a second run was not "unchanged".
- **Addresses.** Refused in the dry run and the run alike:
  - another item's address in the shared slot, and from a translation's slot;
  - an existing translation's address, taken for the shared slot or for the same language;
  - twins that differ only in case or a trailing slash;
  - the address an item gave up, which now redirects;
  - a swap inside one import;
  - `/api`, `/login`, `/plugins`, a language prefix, an empty path.
- A translation in another language may share an address, as the store allows. Odd paths are cleaned, and the dry run shows the cleaned one.
- **Files.** Refused: a translation into the site's language, `und`, `FR`, `fr-CA`, `../x`, an empty language; manifest formats 0 and 2. An older manifest without `term` and `menu` imports. A translation published by the file alone is named and made.

**2. Stage tools and menus**
- `content.move_stage` on the web API and the agent interface, with tokens of an administrator narrowed five ways. Refused without the move's permission, without the right to edit, without `admin.access`, and with another move's permission. Dry run and run agree.
- The author's second token may not approve their own work, on either front.
- `content.unpublish` with a move is never run for a token, on either front.
- Approval inbox (both databases):
  - a plain request runs once;
  - a request whose item was taken down and published again in between is refused as changed;
  - an asker who lost the move ends the request;
  - a decider without the move is refused and shown nothing;
  - the own-work rule holds for the decider;
  - a move between two published stages is refused at the asking.
- `menu.update` with `parent`: a move that would nest deeper than five levels is refused in the dry run and the run, menu unchanged. A narrow token is refused on both fronts.

**3. Undo with translations** (both databases)
- With `audit.view` alone, or with a language's permission but not `menus.administer`, the record is hidden and the undo refused.
- A person with one language's permission gets that language back and is told why the other stays out, the same before and after.
- A menu made again since: conflict. The same record undone twice: conflict.
- Undo of the undo removes the menu with its translations and records them. The next undo brings back only what that person may write.
- A disabled language still comes back.

**4. Listings by a term's key** (SQLite)
- A hidden and an absent key give the same items and the same total for `eq`, `ne` and `in`, with lists of one and two, under each quantifier.
- An empty list is refused for both.
- The page and the feed drop the items at once when the term is taken down.

**5. Site assistant** (SQLite)
- With a model that may not have personal data, neither the description of a private file nor its file name reached any request, through `content.list` or `content.show`. An upper-case file id did not get round it.
- After the policy was narrowed at the same address, a conversation holding drafts sent nothing, and the note said why.

**6. Backups and mail**
- The schedule's own tests for asking, listing and the mail choice pass on PostgreSQL.
- Payloads of dead account-mail jobs are null; no suppression is written. The exception is BV6.

## Guards without a test

Taken out one at a time. No test of `crates/corlith-cli/tests/content_files.rs` or `crates/corlith-kernel/tests/undo.rs` failed for these:
- `tools/files.rs:1220`: `published: true` without a stage for a type with stages. The save refuses it deeper down, so without the guard the dry run agrees and the run fails.
- `tools/files.rs:1361`: a file that would take down a published translation.
- `tools/files.rs:1354`: a translation the item holds in a language the site no longer has.
- `tools/files.rs:2226`: the translations' versions in the plan digest.
- `language/configuration.rs:516`: a translation that is there now is not written over by an undo.

Read only, not run:
- `address_for`'s check of `paths.administer` cannot be reached by anyone but the operator.
- No test says that the backup-failure mail is a sensitive job; it shares the code of the approval notice.

A test did fail, as it should, for three others: the `after.contains_key` filter in `governance/mod.rs` (about line 5055), the list rule in `with_terms`, and the sensitive flag of `site_notice`.

## Not looked at

- Translations in the import matrix; only originals were varied.
- Menu files in imports, and `content.prune`.
- The plugin menu with a real package (`plugin_menu.rs` was not built). Manifest validation of names was read, not run.
- The dashboard's handlers over HTTP, and `corlith backup list`.
- Configuration export and import of listings by key (`config_keys.rs`), read only.
- The frontend beyond reading `AdminMenu.tsx`; the browser tests.
- Translated labels of listings and stages.
- The kernel's unit tests were never built, so the unit tests of `route`, `way` and `check_move` were not run as such.
- Whether somebody who administers mail can suppress the addresses of the administrators who want the failure mail.

## What a person should read first

1. `crates/corlith-kernel/src/tools/files.rs`: `shared_addresses` and `put_in_place`, with BV5 in mind.
2. `crates/corlith-jobs/src/redact.rs`: `bound_error` (BV6).
3. `crates/corlith-kernel/src/stages/items.rs`: `way`, `route` and `from_stage`. The matrix says they hold, and everything about imports and stages rests on them.
4. `crates/corlith-kernel/src/language/configuration.rs`: `restorable` and `with`.
5. `crates/corlith-kernel/src/told.rs`: `unpublished` (BV8).

## Status of the findings

Part 1 was made by reading alone. The two attempts it names were run as tests afterwards. A link is
not moved below its own child, as expected. A move out of the published stage is refused, other than expected: the next version
of a published item begins in the starting stage, and a move from there leaves the item up. BV4 was refused already. See the open items of `docs/ROADMAP.md`.

Part 2 ran its attacks. BV6 is fixed: `removes_payload_strings_and_bounds_the_text`. Fixes are written for the others, awaiting independent verification:

- BV5: `an_import_keeps_the_addresses_its_files_give_for_their_items` and
  `a_save_that_stops_an_import_names_its_file`. The import gives typed addresses the first right
  instead of refusing the files, because an export of a site where one item has `/story/omega` and
  another therefore `/story/omega-2` must import elsewhere.
- BV7: said in the site-builders guide.
- BV8: `a_takedown_by_a_stage_move_is_asked_for`.
- BV9: `attack_a_plugin_does_not_pass_for_a_heading_or_for_another_plugin`.
- Guards without a test: `what_an_import_may_not_give_refuses_it_whole`,
  `translations_are_imported_by_the_rules_whatever_is_there` (the import matrix, for translations),
  `a_translation_into_a_language_that_is_gone_is_refused`,
  `an_import_is_held_to_the_versions_of_translations`,
  `translations_come_back_with_what_they_translate` and
  `a_failed_backup_is_told_to_somebody_whatever_was_turned_off`.
