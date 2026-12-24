# Seventy-eighth security review: preview environments and dependency updates (2026-12-24)

**May previews be released as they are? Yes, with conditions.** Nothing Critical, High or Medium was found. The separation holds by reading: a preview's settings are built in memory from a closed list, its keys are its own, its mail, schedules and outgoing requests are held in the kernel, and a promotion writes only through the ordinary saves, each held to what the plan read. Before a site is advised to use previews, fix BS1 (a named database that has become the live site's is emptied without a question), BS2 (`--expect` succeeds when nothing was brought) and BS4 (the guide promises an agent's way in that a made preview does not have). BS3, BS5 and BS6 should follow with them. The dependency updates changed no behaviour that I could find in our use of them; what I could not establish is listed.

Everything here is by reading. No test was run and nothing was built, so no author's guard-removal table (rule 11) is confirmed. Part 2 (the fixes of BR1 to BR12) is not in this report.

## Scope and method

**Scope.** The tree at `e385d61` ("Merge preview environments"), in a worktree of its own, reset to `foundation`.
- `git diff 83c73e4 foundation`: preview environments (51 files).
- `c8975d2`: the SVG panic on attribute names outside ASCII.
- The updates merged at `83c73e4`: `09d0e1b` (quick-xml 0.42), `989ad9e` (syn 3), `d8eab09` (croner 5.1.0), `b35bd51` (lock file only), `b80b595` (action pins), `d1c04fa` (Rust 1.100 images), `7001920` (what was held back).

**Read in full.**
- `docs/AGENTS.md`, the seventy-seventh review, ARCHITECTURE "Preview environments", `docs/guide/previews.md`.
- `crates/corlith-cli/src/preview.rs`, `crates/corlith-kernel/src/preview/{mod,compare,promote,state}.rs`, `crates/corlith-kernel/src/tools/preview.rs`.
- `crates/corlith-media/src/svg.rs` (code; tests to line 440), `crates/corlith-import/src/xml.rs` lines 60-264.

**Read by diff, with the code around it.**
- `governance/mod.rs` (`forget_site_keys`, `record_promotion`, `ImportScope::Exactly`, `check_held`), `tools/site.rs`, `items.rs` (`Gone`, `changed_item`, `changed_version`), `access.rs` (`update_moving_logged`), `stages/items.rs` (`stage_save`, `from_stage`), `mail.rs`, `jobs.rs`, `app.rs` (the guard's place, `outbound`), `state.rs` (`ENTRIES`, `SITE_KEYS`), `paths/resolve.rs`, `corlith-backup/src/lib.rs` (`holds_nothing`, `clear`), `sync.rs`, `host.rs` (`KernelHost::outbound`).
- `corlith-core/src/settings.rs` (every section and its default), `corlith-media/src/settings.rs`, `config_transfer.rs` (`NAMESPACES`, `administers`, `export_documents_within`).
- Tests: `crates/corlith-cli/tests/preview.rs` lines 600-1130, `crates/corlith-kernel/tests/preview_site.rs` lines 60-160; the rest by name.

**Not done.**
- Nothing was run, built, changed, committed or pushed. No build folder and no scratch file was made, so there is none to delete.
- No guard was removed to see its test fail.
- No container, no outside host, no load. Nothing on PostgreSQL, MySQL or Linux.
- The sanitiser (`backup sanitise`, `tables.rs`) was not audited again: it is the one `sync` uses and earlier reviews covered it. Only its use here was read.
- quick-xml 0.42 itself: I read where its buffered reader validates UTF-8 and how it checks duplicate attributes, in the copy in the local cargo registry. The rest of that release (a diff of some 70,000 lines against 0.41) was not read.
- syn 3, croner 5.1.0, object_store 0.14.3, aws-lc-rs 1.20: only our diffs were read, not the releases.
- The action commit ids and image digests were not compared with their tags: that needs an outside host.
- `preview_site.rs` lines 160-506 and `tests/preview.rs` lines 1-600 were read by name only. The frontend change was not read.

## Verdict per area

| Area | Verdict |
|---|---|
| A preview reaching the live database, files, secrets, keys | **Go.** Settings derived from defaults plus a closed list (`preview.rs:346-400`); `media.local_root` is always `storage.files_dir`; no S3, mail, model or backup key crosses; `SITE_KEYS` covers every sealing key in `state::ENTRIES`. |
| Sessions and the host check (421) | **Go.** The guard is the outermost layer, around API, assets, theme files and every fallback; only the health check is let through. Notes in BS8. |
| Mail, schedules, outgoing requests | **Go with conditions**: BS5. Mail and schedules: go. Two ways out do not pass the closed door. |
| `preview run NAME COMMAND` | **Go.** Parsed again, global options refused, the commands that go by a settings file refused; the inner command gets the preview's environment only. |
| `delete`, `--expired`, a failed `create` | **Go with conditions**: BS1, BS7. Directories, links and junctions: go. A named database: not in every case. |
| Personal data in the copy and on the way back | **Go.** Two guards, the begun digests and the stand-in suffix; both are tested. Notes in BS9. |
| Promotion does what the plan says | **Go with conditions**: BS2, BS3, BS6. |
| The digest, and between the second plan and the writes | **Go.** Every write is held: `Exactly` under the gate's lock, the expected revision for a change, a taken id for a new item, the hold for a deletion. |
| Half-finished runs, two at once, deletions, conflicts | **Go.** One exclusive lock; a conflict stops its item, also when named; a deletion needs its whole name. |
| `preview.changes` | **Go.** Names only; view access, field access, administered documents; nothing of the live site; a deleted item is left out. |
| Tests and documents | **Go with conditions**: BS4 (a guide paragraph that is not so), BS5, BS10. |
| The SVG fix (`c8975d2`) | **Go.** Refused either way; no other slice at a byte offset can split a character. One older gap found in passing: BS11. |
| The dependency updates | **Go**, with what was not established: BS12. |

What is right, one line each:

- **Derived, not read.** `settings()` starts from `Settings::default()` and copies named values. `database.owner_url`, `[mail]`, `[ai]`, `[backup]`, `media.s3`, `media.temp_dir`, `plugins.ledger_key` and `http.trusted_proxies` are not on the list. The environment is not consulted; the test runs the real program with the live site configured by environment variables.
- **Keys.** `forget_site_keys` resets four named keys and deletes the namespaces `auth`, `api`, `plugins`, `listings`, `shared_preview` and `media/url_signing_key`. I compared the list with `state::ENTRIES`: no other entry holds a key.
- **Deleting.** `Previews::all` takes a directory only when it is a real directory named after an id with a record of that id; `gone` uses `symlink_metadata`, so a link is removed and not followed; the record goes last.
- **Stand-ins.** A part whose begun digests differ between the two sides is refused when the preview changed it, also after the stand-in is gone from it (tested); a value holding `@example.invalid` or the redaction mark is refused wherever it stands.
- **Review stages.** A save without a move never lands in a live stage: a published item's next version begins in the starting stage (`stages/items.rs:180-188`), so on a site with stages a preview's draft arrives as a version in review. The exception is BS6.
- **Accounts and roles.** Roles are not configuration documents; `plugin.*` is filtered out; nothing of the authority tables is in `State`.
- **The second plan.** The values written are those the second plan read; the digest covers values, what they are written over, and the order.

## New findings

### BS1. Low. A named database that became the live site's is emptied by the next `preview create`

- **Where.** `crates/corlith-cli/src/preview.rs:846-864` (`empty`), `:754-771` (`clean`), `:792-800`; `crates/corlith-kernel/src/preview/mod.rs:287-301` (the mark); `docs/guide/previews.md:43`.
- **What happens.** `empty` connects to the URL in the record and clears every table when the database's own entry `kernel/preview` names this preview. It never asks whether that database is the one the live site runs on. Nothing takes the mark away when a database stops being a preview's, and the kernel starts a site that is no preview on a marked database without a word.
- **Scenario.** A preview is made with `--whole --database-url-env PREVIEW_DB` on PostgreSQL. It is good, so the operator points `database.url` at that database and goes live on it. The record still exists. Fourteen days later anybody runs `corlith preview create summer`: `clean` finds `spring` over its age, the mark matches, and the live site's tables are cleared. No backup is made and nothing is asked. `preview delete --expired` does the same.
- **Why Low and not more.** It needs a step no document describes. But no document warns against it either, and for a named database it is the obvious shortcut.
- **How sure.** Sure of the code, by reading. Not run. The test covers a mark that changed, not a database that changed its role.
- **Fix.** In `empty`, refuse when the database is the one `env` opens (compare a value read through both connections, not the URLs). Better: the kernel refuses to start a site without `preview.name` on a database that carries the mark, and names a command that takes the mark off. One sentence in the guide.
- **Test.** Make a preview in a named database, open the live environment on that database, expire the record, run `preview create`: the tables are still there and the command says why.

### BS2. Low. `promote --expect DIGEST` ends well when nothing was brought

- **Where.** `crates/corlith-cli/src/preview.rs:1124-1129`, before the comparison at `:1130-1132`.
- **What happens.** An empty plan returns "There is nothing to bring" with success before the given digest is looked at.
- **Scenario.** A script runs `--dry-run`, gets a digest for five changes, and later runs `--expect` with it. Meanwhile somebody edited those five items on the live site, so all five are conflicts and the plan is empty. The script gets exit status 0, takes the changes as brought and runs `preview delete`. The work is gone.
- **How sure.** Sure, by reading the order of the two checks.
- **Fix.** Compare the digest first; an empty plan with a digest that is not its own is the same conflict as any other change since the dry run.
- **Test.** Dry run, make the one change a conflict, run with `--expect`: a conflict, not success.

### BS3. Low. The plan names a configuration document and nothing of what it decides

- **Where.** `crates/corlith-kernel/src/preview/promote.rs:335-346`; `crates/corlith-kernel/src/config_transfer.rs:112-213`; `docs/guide/previews.md:73-74`.
- **What happens.**
  - A document is brought whole. Its line in the plan has no parts (`parts: Vec::new()`), although `preview diff` names the values that changed.
  - Only a text format gets a note. Other documents decide access just as much: `stage_set.*` (who moves what through review), `listing.*` (pages, feeds and API reads of saved queries), `card.settings` (what of an account's card is public), `subtype.*` (fields and their rules), `system.site`.
  - The guide says public cards are not compared. The cards are not; the document that decides what of them is public is compared and brought.
- **Why it matters.** Whoever holds, say, `listings.administer` in the preview changes a listing there; the operator sees `change config:listing.x` and brings it with full authority. That is the design, and the operator is the check. The check is given less than the diff gives.
- **How sure.** Sure of the code, by reading.
- **Fix.** Put the value names into the plan's line. Note every document of a namespace that governs access, not only text formats. Correct the guide's sentence on cards.
- **Test.** A changed `stage_set.*` and `card.settings` each carry a note and their value names in the dry run's JSON.

### BS4. Low. A made preview never answers the web API, so the agent's way in that the guide describes is not there

- **Where.** `crates/corlith-cli/src/preview.rs:346-400` (nothing of `[api]` is on the list); `crates/corlith-core/src/settings.rs:1496-1506` (`enabled: false`); `crates/corlith-kernel/src/api/mod.rs:307-310`; `docs/guide/previews.md:55-58`; ARCHITECTURE, the paragraph "Agents".
- **What happens.** The guide says to make an agent in the preview with a token and give it the preview's address. `/api/v1/agent` answers "disabled" in every preview that `preview create` makes, and there is no setting to turn it on, since a preview has no settings file. `preview.changes` is reachable only by the operator through `preview run`.
- **Why it matters.** It fails closed, so nothing is exposed. But the documents describe a guard ("view and field access for `preview.changes`") for a path that does not exist in a made preview, and the test named for it (`an_agent_reads_the_changes_it_may_see_and_brings_nothing`) builds a kernel context by hand, not a preview made by the command. Whoever needs the agent will open it by hand, outside what was reviewed.
- **How sure.** Sure of the three places, by reading. Not run.
- **Fix.** Decide it: an option of `preview create` that turns the API on (then `api.enabled` and the rate limits go on the list, never `cors_origins`), or the guide says that agents work through `preview run` only. Then a test that calls the agent interface of a made preview with a token made there.

### BS5. Low. Two ways out of a preview do not pass the closed door

- **Where.** `crates/corlith-kernel/src/host.rs:326-331`; `docs/ROADMAP.md:788`; `crates/corlith-cli/src/preview.rs:375-376`; `crates/corlith-kernel/src/ssr.rs:45-65`; ARCHITECTURE "every request to another server is refused at the one way out"; `docs/guide/previews.md:31`.
- **What happens.**
  - `KernelHost::outbound` answers with the open network when the site's context is not there. A plugin call that outlives its application, or runs before the host is attached, leaves through it. The authors found this and wrote it into the ROADMAP instead of closing it.
  - `[ssr]` is copied from the live site. With `ssr.enabled`, a preview posts its pages to the live site's render service, by a client of its own that `Outbound` does not see. `assets.dev_server_url` is copied too.
- **Why it matters.** The first is a narrow window, and a held plugin does not run. The second is the operator's own service, but it receives the preview's pages, unpublished ones among them, and the sentence "asks no other server for anything" is not so.
- **How sure.** Sure of the code. Whether a plugin call can in fact run in that window was not traced; the ROADMAP line says the authors did not try it either.
- **Fix.** Refuse in the fallback (a `Closed` there is right for every site whose context is gone). Say in both documents that the render service is used, or leave `ssr.enabled` off in a preview.
- **Test.** A `KernelHost` whose context was dropped refuses `http_fetch`. A preview built from live settings with `ssr.enabled` either has it off or the document says so.

### BS6. Low. A draft in review comes as the published version when the live type has no stages

- **Where.** `crates/corlith-kernel/src/preview/state.rs:101-116` (parts are of the latest version); `crates/corlith-kernel/src/preview/promote.rs:387-417` (`STAGE` is passed over at `:411`); `crates/corlith-kernel/src/items.rs:534-549`; `crates/corlith-kernel/src/access.rs:2026-2050`.
- **What happens.** The values brought are those of the preview's latest version, also when it waits in review. On a live type with stages that is safe (see above). On a live type without stages the save writes the current version.
- **Scenario.** In the preview somebody gives `article` review stages, and authors without the right to publish write drafts there. The operator runs `promote --only content`, leaving configuration for later. Each draft is saved over the published item on the live site and is public at once. The plan says `change content/article/x (fields.body)`; the changed stage is skipped without a word, because `published` did not change.
- **How sure.** By reading the two save paths. Not run, and no test in either file has a type with stages.
- **Fix.** In `Planning::item`, when the preview's item has a waiting version (`latest != current`) and the live type has no stage set, leave the item and say why. In every case say in the plan that what is brought is a version in review.
- **Test.** A staged type in the preview only, a draft there, `--only content`: the item is in `left`, and the live item is as it was.

### BS7. Low. A `create` that is killed leaves a copy in a named database that nothing knows of

- **Where.** `crates/corlith-cli/src/preview.rs:736-745` (the restore, then `mark`, then `forget_site_keys`), `:792-800`, `:805-817`.
- **What happens.** The mark is written after the restore. A `create` killed in between leaves the named database full and unmarked. The next `create` finds the unfinished record, says the database "was left as it is", and removes the directory and the record. The copy stays: with `--whole` every account and password, and in either case the live site's own sealing keys, which `forget_site_keys` had not yet taken out. No command lists it afterwards.
- **How sure.** Sure of the order, by reading. Not run.
- **Fix.** Write the mark first, into the empty database, and have the restore keep it; or keep the record of a preview whose database could not be emptied, so that `preview list` goes on showing it.
- **Test.** Stop `fill` after the restore (as the half-way test stops a promotion), run `create` again: the database is empty, or the preview is still listed.

### BS8. Info. The host check, and what "a host of its own" does not cover

- **Complete.** The guard wraps the last router, so API, static files, theme files, catalogues and streams are inside. A request with no host is refused. `X-Forwarded-Host` is not believed, so a proxy that does not pass `Host` on gets 421.
- **A sibling host.** The check at `preview.rs:620-630` is equality of host names. With the live site at `www.example.org` and the preview at `try.example.org`, a script running in the preview can set a `corlith_session` cookie for `example.org`: the cookie has no `__Host-` prefix and both sites use one name (`corlith-http/src/headers.rs:52`). Whoever may write raw markup in the preview can then give a visitor of the live site a session of their choosing. I did not trace whether the session id is renewed at sign-in. A sentence in the guide ("not under the same registered domain as your site") is the cheap part.
- **A default port.** `--address http://x.example:80` is kept with its port, and a browser sends the host without it, so every request is 421. It fails closed.
- **Expiry.** `open` looks at the age once. A server that is running goes on past it until it is stopped.

### BS9. Info. Small things in previews

- **The record.** `preview.json` holds the database URL with its password. On Windows `private` does nothing (`sync.rs:1039-1044`), so the file has the permissions of its directory.
- **Digests.** `begun.json` holds unsalted 128-bit digests of every part of the live site. A short value (a phone number, a yes or no) can be confirmed by a guess. The file is the owner's alone and stands beside the database itself.
- **`--whole`.** Accounts keep their passwords and lose two-step sign-in, as the guide says. `preview create` is weighed `Light`, so at a remote target it asks nothing, also with `--whole`.
- **Who wrote it.** A brought revision names the operator and the preview. Who wrote it in the preview is lost when the preview is deleted. A new item has no owner on the live site.
- **Text formats in the notes.** `formats` (`promote.rs:223-229`) looks at the top of a field's value only. A formatted text inside a list or a structured value is not named. I did not establish which field types nest one.
- **A plan that stops.** `published` is not checked when the plan is made. Where the live type has stages and the preview's has not, the run stops at that item with a conflict, after the configuration and the earlier items were brought.
- **Names.** An item is named by the key it has in the preview. Whoever may set keys there chooses the name the operator reads; the plan never shows a title.
- **`deletes`.** A selector that ends in an id also matches an item whose key is that text (`promote.rs:51-56`). Both would have to be deleted in the preview.
- **Old backups.** `keep_the_newest("promotions")` removes earlier backups that promotions made. The guide's "nothing but what `preview create` made is ever deleted" does not mention them; the command says which went.

### BS10. Info. Tests that prove less than they say

- `a_preview_is_not_opened_by_the_live_sites_environment` sets three variables (database, files, bind). The mechanism covers the rest; no test sets `CORLITH_MAIL__…`, `CORLITH_MEDIA__S3__…` or `CORLITH_AI__…` and looks.
- `a_preview_has_secrets_of_its_own` plants a backup key, a ledger key and a model key. A mail password and an S3 secret are not planted.
- `nothing_leaves_a_preview` asks `ctx.outbound`. It does not cover the render service or the host's fallback (BS5).
- `an_agent_reads_the_changes_it_may_see_and_brings_nothing` does not use a preview that the command made (BS4).
- `a_named_database_is_taken_empty_and_left_empty` changes the mark; it never makes the database the live site's (BS1).
- No test has a type with review stages (BS6), an `--expect` on an empty plan (BS2), or a `create` stopped after the restore (BS7).
- `only_what_create_made_is_deleted` is good: a directory without a record, a record under another name, a record of another id, and a link or junction in place of the directory.

### BS11. Low. SVG: the fix is right; one older way to load from outside, found in passing

- **The fix (`c8975d2`).** Go. A name outside the allow-list is refused whatever its bytes; `get(..2)` only chooses which of two refusals is given. The other slices in the file (`rest[at + 3..]` in `safe_value`, twice) start after the ASCII text `url` in a string lowered by ASCII only, so they stand on a character boundary. The fix came one commit before the quick-xml update; from 0.42 names are text already, and the check is the same.
- **In passing, older than this batch.** `safe_value` (`svg.rs:365-394`) looks for `url(`, `@import`, `expression(`, a backslash and three schemes. `style="background-image:image-set('https://other.example/p.png' 1x)"` on the root element has none of them and is accepted. A browser that opens the file as a document asks the other server. As an image nothing is loaded, and Corlith serves SVG as a download under a sandboxing policy, so this reaches only a deployment that serves the storage directly, the case the module's own comment keeps the check for.
- **How sure.** Sure of what the code accepts, by reading. Not run, and not tried in a browser.
- **Fix.** Refuse `image-set(` and `image(` beside `url(`, or allow in `style` only a list of properties. Add the document to `hostile_documents_are_refused`.
- **The fuzz target.** `crates/corlith-media/fuzz` promises "never panics" and would have found the panic. Its manifest still names quick-xml 0.41, which serves as a second reader; nothing shows that it was run.

### BS12. Info. The dependency updates

- **quick-xml 0.42, the SVG check.** Our diff only drops conversions the reader now makes. Document type, processing instruction, CDATA, foreign namespaces and entities are refused by the same arms as before. The limits (1 MiB, depth 64, 20,000 elements) are ours and unchanged.
- **quick-xml 0.42, the importer.** A byte that is not UTF-8 is now refused by the reader, and the new arm maps that error to the same message; a test tries seven places. I read that the buffered reader validates each whole piece (`reader/buffered_reader.rs:86-240`), so a character cut by a buffer's end is not taken for an error. The document type is refused, references beyond the five are kept as text, and the per-piece byte limit is ours.
- **Known and written down.** The ROADMAP (`:975`) says 0.42 accepts duplicate namespace bindings and empty prefixes, and that its duplicate-attribute check can be made slow by chosen names; 0.43 was held back for its age. I read the check (`events/attributes.rs:930-1073`): the hash is not keyed. The input is bounded at 1 MiB.
- **The seven days.** quick-xml 0.43 was held back for being younger than seven days; croner 5.1.0 was first held back for the same reason and then taken in `d8eab09`. One rule or the other.
- **syn 3.** Two destructurings in test scanners and two new cases for the draft checker. Whether syn 3 parses anything the checker's walk now passes over was not established.
- **Not established.** croner's parsing of schedules, object_store and aws-lc-rs (lock file only), and whether the action commit ids and image digests are those of the versions named beside them.

## What a person should read before release, in order

1. `crates/corlith-cli/src/preview.rs` 343-400: `settings`, the closed list. Ask of each line whether it can name something of the live site.
2. `crates/corlith-cli/src/preview.rs` 773-864: `remove`, `gone`, `empty` (BS1, BS7).
3. `crates/corlith-cli/src/preview.rs` 698-750: `fill`, the order of restore, mark and keys (BS7).
4. `crates/corlith-cli/src/preview.rs` 1094-1205: `promote`, the empty plan before the digest (BS2), the second plan, `settle`.
5. `crates/corlith-kernel/src/preview/promote.rs` 315-429: `documents` and `item`, what is brought, noted and passed over (BS3, BS6).
6. `crates/corlith-kernel/src/preview/promote.rs` 588-784: `plan` and `digest_of`.
7. `crates/corlith-kernel/src/preview/promote.rs` 786-913: `run`, `make`, `import`, `save`.
8. `crates/corlith-kernel/src/governance/mod.rs`, `ImportScope::Exactly` and `check_held`, with `check_import`.
9. `crates/corlith-kernel/src/items.rs` 507-559 with `crates/corlith-kernel/src/stages/items.rs` 180-188 and 659-737: where a save without a move lands (BS6).
10. `crates/corlith-kernel/src/preview/compare.rs` 94-143 and 175-206: `stand` and the stand-ins.
11. `crates/corlith-kernel/src/preview/mod.rs` 84-125 with `crates/corlith-kernel/src/app.rs` 735-775: the guard and where it sits (BS8).
12. `crates/corlith-kernel/src/host.rs` 324-332 and `crates/corlith-kernel/src/ssr.rs` 40-70 (BS5).
13. `crates/corlith-kernel/src/preview/mod.rs` 207-275: `changes_seen_by`.
14. `crates/corlith-kernel/src/governance/mod.rs`, `forget_site_keys`, against `crates/corlith-kernel/src/state.rs` 73-160.
15. `crates/corlith-core/src/settings.rs` 1476-1506 with `crates/corlith-kernel/src/api/mod.rs` 307-310, against `docs/guide/previews.md` 55-58 (BS4).
16. `crates/corlith-media/src/svg.rs` 317-394: `attributes` and `safe_value` (BS11).
17. `crates/corlith-import/src/xml.rs` 129-231: the reader after the update.
18. `crates/corlith-cli/tests/preview.rs` 765-925 and 1064-1128, and `crates/corlith-kernel/tests/preview_site.rs` 60-160, against BS10.
19. `docs/guide/previews.md` 23-33, 55-58, 73-74 and 105-109, and ARCHITECTURE "Preview environments", the paragraphs "No effect outside" and "Agents", against BS3, BS4 and BS5.

## Part 2: the fixes of the seventy-seventh review and eleven small fixes

**May the inbox be released, switched off by default? Yes. May a site now be advised to turn it on, subject to a person's review? Yes.** BR1, BR2 and BR3, the three conditions of the seventy-seventh review, are closed by reading: what the page shows, the digest it sends and what the approval runs are one plan; the note is blank wherever a request is not readable; and the guide now says which of what follows a deletion is bound and which is only told. Nothing Critical, High or Medium was found in either batch. One new Low is outside the inbox: a translator can relabel text formats, and the form shows only the label (BS13).

Everything here is by reading. No test was run, so the authors' guard-removal table (rule 11) is not confirmed by me.

### Scope and what was not done

**Scope.** The tree at `3130418d`, reset to `foundation`; the log contains "Merge the fixes of the seventy-seventh review".
- A: `git diff 30e28917^1 30e28917` (40 files).
- B: `git diff 76bac3c8^1 76bac3c8` (27 files).

**Read.**
- A, by diff with the code around it: `governance/approvals.rs`, `told.rs`, `tools/approvals.rs`, `corlith-admin/src/approvals.rs`, `Show.tsx`, `corlith-entity/src/service.rs`, `corlith-http/src/session.rs`, `principal.rs`, `tools/mod.rs`, `governance/api_tokens.rs`, `corlith-auth/src/user.rs`, `governance/mod.rs`, `corlith-media` (`files.rs`, `image.rs`, `derivatives.rs`, `work.rs`), `corlith-paths/src/store.rs` (`going_with`), the three guides, PAGES, ROADMAP, and the status table.
- A, tests: `corlith-admin/tests/imports.rs` and `approvals.rs` by diff; `br6_a_slow_moment_is_not_remembered` in full; `corlith-kernel/tests/approvals.rs` by its removed lines and the names and comments of what was added.
- B: every source change in full; the tests in `api_languages.rs` and `config_translation.rs`; the other tests by name.

**Not done.**
- Nothing was run, built, changed, committed or pushed. No build folder or scratch file was made.
- No guard was removed to see its test fail.
- The bodies of the new tests in `corlith-kernel/tests/approvals.rs` (588 lines) were not read line by line.
- The frontend tests, the two catalogues and `corlith-kernel/tests/mail.rs` were not read.
- In B, the due-looks query that lost originals share a column with, and how `hop_path` relates to a stored source, were not traced (BS16).

### The findings of the seventy-seventh review

| Finding | Status | By | Note |
|---|---|---|---|
| BR1 | Closed | read | `show` plans anew as the viewer and sends that plan's digest (`approvals.rs`, `show`, `Shown::plan`). `approve` plans as the asker, puts that plan in place of the stored one when it differs, and refuses unless the digest sent is that plan's. The digest is of output and basis, not of the lines, so it is the same whoever planned. The flip in both directions ends in a conflict. Looking writes nothing. Residue in BS14. |
| BR2 | Closed | read | Embedding items are in the basis (`told.rs`, `basis`) and compared in the deletion's transaction (`service.rs`, `Held::Set … embeds`). Files, addresses, redirects and other items' keys are told by number and not bound. The guide's new list says so, and says what is not told (plugins, links as plain text, a redirect written by hand). A hidden translation now refuses taking down. Menu links count for every item that goes. |
| BR3 | Closed | read | `shown` blanks the note when not readable; the page, `approval.show` and `approval.list` all take it from there. The audit record of a refusal never held it. |
| BR4 | Closed for the case reported; the rest is a decision | read | `end_stored` leaves a mark in the same transaction; `account_now` asks for it before each deletion. A session whose key changed (signed in anew) or that signed out leaves none, as the status table says and the ROADMAP puts to the owner. See BS15. |
| BR5 | Closed | read | `same_address` in the store, in the notice and in the takeover rule. A blocked account's change is told when the address was confirmed. A password set while blocked is left to the owner. |
| BR6 | Closed | read | `admit` tells "more than the whole budget" (remembered) from "more than is left" (not remembered); `ran_out_of_time` compares the message itself. |
| BR7 | Closed | read | `quoted` on titles, type and menu labels, addresses, keys, owners, link targets; sixteen marks become `'`. A sentence in the guide with the example. |
| BR8 | Closed | read | `kind` says "another type" for a type the principal may not see, and for one that is gone. |
| BR9 | Closed | read | The approver's own `describe` comes first and returns before anything is read as the asker or written. |
| BR10 | Closed | by name | The six tests exist under the names given. I read the unit tests in `approvals.rs` (`content.update` with the asking invoker; an end written over `unknown`, once). |
| BR11 | Closed where fixed | read | A spent token's secret is compared before `spent` is looked at; the test counts comparisons. `deleted` returns the number alone above 100 before any item is looked at. Migration and shutdown: nothing done, as stated. |
| BR12 | Open, recorded | read | The rendition's too-slow path is tested with BR6; the rest is one ROADMAP line, correctly worded. |

**Were tests weakened?** Not that I found.
- `a_rollback_is_one_and_every_deletion_names_who_made_it`: its assertions are unchanged. Two things around it changed: the application now keeps sessions in the database, which the mark needs, and the helper `records_of` calls `revisions::carry_out` in its loop instead of only waiting. The comment gives the reason (the job of every minute does not run in the test). The test no longer shows that the records come by themselves; it still shows that they are the right ones.
- `br6_a_slow_moment_is_not_remembered`: two cases, each asserted by whether the second call reads the original, which was deleted in between. The "time" case rests on a 2,000 by 400 picture taking more than a millisecond; it cannot pass by remembering.
- In `tests/approvals.rs` four lines went: two imports, one `let _ = site.approve(…)` and two assertions on unquoted values, which the quoting made wrong.

### New findings

### BS13. Low. A translator can give a text format the name of another, and the form shows only the name

- **Where.** `crates/corlith-kernel/src/text.rs:721-740` (`choices`) and `:1220-1229` (`translatable`); `frontend/src/components/FormattedTextInput.tsx:63`; `frontend/src/components/PluginTextFormat.tsx:34`.
- **What happens.** A format's label can now be translated by whoever holds `language.<code>.translate_configuration` for one language. The choice of format in a form shows the label alone, never the format's own name. Nothing refuses a translated label that is another format's label.
- **Scenario.** A translator for French, who administers no format, names the unfiltered format "Texte filtré" and the filtered one "HTML complet". An administrator who works in French pastes text from outside and chooses "Texte filtré". The text is stored and shown in the unfiltered format.
- **Why Low.** The person who chooses must hold the permission for the unfiltered format, and must take in markup they did not write. Who may write which format is unchanged.
- **How sure.** Sure of what is shown and what is checked, by reading. Not run.
- **Fix.** Show the format's name beside its label in both components, or refuse a translation that equals the label of another format in that language or in the site's. A test that saves such a translation and is refused, or that finds the name in the choice.

### BS14. Info. What is left of BR1, BR2 and BR3

- **Readable by number alone.** `readable` is now "the call could be planned" (`could`). Above 100 things `deleted` returns before it asks whether the viewer may delete each of the others (`told.rs`, the early return). A decider who may delete the first item but not all that goes with it now reads the input and the reason of such a request, with "too much" as the site's answer. Before, they read nothing.
- **Told, not bound, not said.** The guide names the numbers as unbound. The item's own address and its owner are in the same position, and the guide does not name them.
- **The list.** `list` calls `shown(…, false)` for every row, so no note appears in `approval.list` for anybody, an administrator included, and neither does the short reason the site itself writes when a call ends. The page and `approval.show` still have them for whoever may read.
- **An item that is gone.** With the approver's plan first, an approval of a request whose item no longer exists answers "not found" and leaves the request waiting until it runs out. Before, it ended the request.

### BS15. Info. What is left of BR4

- The mark lasts a day (`ENDED_FOR`). A rollback that runs longer goes on after it. None is that long in practice.
- A session is known by its stored key. After a new sign-in in the same browser the key is another one, and ending the session that is listed then stops nothing. The guide's advice to change the password covers it; its second advice ("have that one session ended") holds only while the session still has the key it began with.
- The mark and the epoch are read before each deletion, not under the gate's lock: one more thing may go. The ROADMAP says so.

### BS16. Info. The eleven small fixes

All eleven do what they say, by reading. Notes:

- **Joiners.** A title keeps U+200C and U+200D between two characters outside ASCII. That is right for Persian and for joined emoji. It also keeps one between two Cyrillic or Greek letters, so two term names can look alike and differ. `existing_term` compares names exactly, so an import can make the second. A body keeps them everywhere, which is right for text.
- **Term ids.** `term_id` cannot give two terms one id: a plain id has one `/`, a prefixed one at least three, and the length fixes the cut. A term with a `/` that an earlier import recorded under the old form is not found again and is made a second time.
- **Translations marked current.** Only for a translation the import just updated, only when the original is as the import left it, and behind `importing()`. Nobody's comparison is skipped.
- **Term lookup.** At most 5,000 terms in pages of 200, through the access check, for each typed name. Bounded; a name of one common letter costs all 25 pages.
- **Content types in the request's language.** API answers are `no-store` and carry `Vary` from `finish` (`api/mod.rs:442-447`); the type routes set no `ETag`. So nothing of one language is kept for another. `Content-Language` names the request's language also for a label that has no translation and is shown as written.
- **Stage filter with text search.** The restriction is applied in the database beside the others, and every result still passes the item's own view decision. Who may not view unpublished items gets the current stage only. Nothing new is shown to anybody.
- **Redirect chains.** The check now reads every path redirect of the language inside the write's transaction (the cost is recorded in `2af721ce`) and walks back from the source; a set of seen sources ends on any cycle. It finds a predecessor only if `hop_path` of a stored target is spelled as the stored source is. I did not trace that; where it is not, the new check misses and the old one still catches loops.
- **`redirect_target`.** A URL of the site's own host in the other scheme becomes a path of this site, with the port compared as before. It turns an outside target into an inside one, never the reverse.
- **Lost originals.** Looked at after the looks that are due, oldest look first, and the time is written before the store is asked, so one that cannot answer does not hold the rest. `look_at` now has a second meaning for a lost row; I did not check that the query for due looks leaves lost rows out.
- **The scheduled list.** Ten pages at most, the viewable ones kept in order. Schedules of hidden items no longer empty it, and none of them is shown.

### Additions to the reading order

Before the items of part 1, for the inbox:

1. `crates/corlith-kernel/src/governance/approvals.rs`: `plan_digest`, `digest_with`, `Shown::plan`, `show`, `replan`, `approve` (BR1, BR9, BS14).
2. `crates/corlith-kernel/src/told.rs`: `follows`, `deleted` with its early return, `unpublished`, `basis`, `quoted`, `kind` (BR2, BR7, BR8, BS14).
3. `crates/corlith-entity/src/service.rs`: `DeletionHold::embeds` and the comparison in the deletion's transaction, with `plan_delete` where the set is made.
4. `docs/guide/approvals.md`, the paragraphs from "For a deletion the site tells" to "Approve and run", against item 2.
5. `crates/corlith-http/src/session.rs`: `ended`, `end_stored`, `was_ended`, `stored_key`; `crates/corlith-kernel/src/principal.rs` (`BegunOn`); `crates/corlith-kernel/src/tools/mod.rs` (`account_now`) (BR4, BS15).
6. `crates/corlith-kernel/src/governance/api_tokens.rs`: `held`, `authenticate`, `living`.
7. `crates/corlith-auth/src/user.rs` (`same_address`, `email_changed`) with `crates/corlith-kernel/src/governance/mod.rs` (`update_user`, `known_there`).
8. `crates/corlith-media/src/image.rs`: `Deadline::admit`, `ran_out_of_time`; `derivatives.rs` where a refusal is remembered.
9. `crates/corlith-admin/tests/imports.rs`: `records_of` and the case "one session".

For the small fixes:

10. `crates/corlith-kernel/src/text.rs` 721-740 and 1220-1229 with `frontend/src/components/FormattedTextInput.tsx` 55-70 (BS13).
11. `crates/corlith-paths/src/store.rs`, `check_chain`, with `crates/corlith-paths/src/redirect.rs`, `ChainWalk::joined`.
12. `crates/corlith-kernel/src/paths/changes.rs`, `redirect_target`.
13. `crates/corlith-import/src/model.rs`: `term_id`, `plain_line`, `left_out_of_text`.
14. `crates/corlith-kernel/src/tools/imports/run.rs`, `of_original`, with `tools/site.rs`, `import_translation_current`.
15. `crates/corlith-admin/src/content.rs` 259-320 with `crates/corlith-kernel/src/search.rs`, `Request::restriction` and `run`.
16. `crates/corlith-media/src/files.rs`, `look_at_lost` and the query for due looks beside it.

## Status of the findings

A fix is written for each finding below unless its line says otherwise; all await an independent check.

| Finding | Status | Commit | Note |
|---|---|---|---|
| BS1 | Fix written | `de2b0011` | A site without `preview.name` does not start on a database with the mark, before any migration; the message names `corlith preview adopt`, which asks, forgets the record and takes the mark off, and empties nothing. `delete` and `create` refuse the database the live environment opens, a SQLite file too. `backup create` writes the backup and says that the audit log has no record of it, and why |
| BS2 | Fix written | `de2b0011` | The digest is compared before the empty plan |
| BS3 | Fix written | `53bdff3e` | Each document's line says which parts change; a note says what a namespace decides. A test holds a note to every namespace that decides access |
| BS4 | Fix written | `de2b0011` | `preview create --web-api`, off without it, recorded with the preview; the live site's rate limits and body limit, never its `cors_origins` |
| BS5 | In part | `de2b0011` | The render service is held in the kernel and left out of the settings, as is `dev_server_url`; public pages are rendered in the browser then, which needs a built frontend. `KernelHost::outbound` is unchanged: the ROADMAP says what it leaves open |
| BS6 | Fix written | `53bdff3e` | A version in review is left out when the live type has no stages and the live item is published; `published` is not brought when either side has stages. Both are said in the plan |
| BS7 | Fix written | `de2b0011` | The record is kept while the database of an unfinished preview has no mark; `delete --leave-database` ends it |
| BS8 | In part | `de2b0011` | The guide speaks of hosts under one registered domain; `--address` drops a scheme's default port; the server stops when the preview expires. `preview run NAME jobs work` does not (ROADMAP). Traced by reading: the id of a session **is** renewed at sign-in (`login` in `corlith-http/src/session.rs`), so an id that a preview planted is worth nothing after it. A visitor can still be given somebody else's whole session; the guide says so |
| BS9 | In part | `53bdff3e`, `de2b0011` | Done: other stages are found when the plan is made, formats at any depth, old backups in the guide, the weight of `--whole`. **Not so:** the id selector. A key is an identifier (`[a-z][a-z0-9_]*`), without a hyphen, so none reads as an id; a unit test holds it. The rest is in the ROADMAP |
| BS10 | Tests written | `de2b0011` | See the table below |
| BS11 | Fix written | `66bf4db9` | An allow-list of CSS functions instead of a list of refused ones |
| BS12 | Done | `64f82a0f` | The fuzz manifest, its lock file and the SVG target name quick-xml 0.42. The rest of the finding asks for no change |
| BS13 (part 2) | Fix written | `eeb5e0dc` | A translation is refused when its label reads like another format's in the site language or in its own (spaces around it and letter case aside). `choices` gives formats that share a label all the same their original one with their own name in brackets. Letters of another script that look alike are not compared |
| BS14 (part 2) | Fix written | `eeb5e0dc` | A request beyond the bound is readable for full administrators alone. What stays of BS14 to BS16 is in the ROADMAP |
| Lost files and due looks (traced) | Nothing to fix | | The query for due looks asks for rows without `lost_at`, so what `look_at` holds for a lost one is never taken for a look that is due; `set_look` clears `lost_at` when a new look is wanted. `af8_a_lost_original_stays_listed_until_its_file_goes` now holds it |
| Targets and the chain check (traced) | Fix written | `eeb5e0dc` | Letter case, percent-encoding and a trailing slash were right. A language's prefix and the number of an entry were not: `/news` to `/fr/news`, and `/blog?p=12` to itself, were stored and led round for ever. `check_chain` now follows a target as a request is answered |

What stays: a stage set taken away on the live site between the second plan and the save, a window of seconds,
is not noticed.

Each guard was taken out once and the test run, on Windows and SQLite:

| Removed | Fails |
|---|---|
| BS1: the refusal at the start | `a_previews_database_that_became_the_sites_is_not_emptied` |
| BS1: `delete` does not ask for the live database | `a_previews_file_that_became_the_sites_database_is_not_deleted` |
| BS1: a backup of a marked site says nothing of the mark | `a_previews_database_that_became_the_sites_is_not_emptied` |
| BS2: the empty plan before the digest | `an_expected_plan_that_became_empty_is_refused` |
| BS3: a document's parts are not named | `a_plan_says_what_a_document_decides` |
| BS3: a namespace without its note | `every_namespace_that_decides_access_has_a_note` |
| BS4: the web API answers in every preview; `cors_origins` is copied (each by itself) | `a_preview_has_no_setting_that_leads_out_of_it`; the first `an_agent_works_in_a_preview_that_was_made_for_it` too |
| BS5: the kernel does not hold the render service | `nothing_leaves_a_preview` |
| BS5: `dev_server_url` is copied; `[ssr]` is copied (each by itself) | `a_preview_has_no_setting_that_leads_out_of_it` |
| BS6: the version in review is brought | `a_version_in_review_does_not_come_out_as_published` |
| BS6: `published` is brought | `what_the_live_sites_stages_do_not_take_is_said_in_the_plan` |
| BS7: a database without a mark ends the record | `a_copy_that_was_never_marked_stays_listed` |
| BS8: the server does not end | `a_server_ends_with_its_preview` |
| BS8: the default port stays | `a_preview_is_reached_by_its_own_commands_and_at_its_own_host` |
| BS9: only outer formats | `a_text_format_is_found_at_any_depth` |
| BS9: `--whole` weighs little | `a_whole_copy_weighs_more_than_one_without_personal_data` |
| BS10: `[mail]` is copied | `a_preview_has_no_setting_that_leads_out_of_it` |
| BS10: the live site's media storage is copied | `a_preview_is_not_opened_by_the_live_sites_environment` |
| BS11: any CSS function | `hostile_documents_are_refused` |
| BS13: a translation is not compared; `choices` tells nothing apart (each by itself) | `a_text_format_does_not_get_the_name_of_another_by_translation` |
| BS14: the bound opens the request | `a_request_that_grew_beyond_the_bound_is_read_by_administrators_alone` |
| Lost files: rows with `lost_at` are taken for due looks | `af8_a_lost_original_stays_listed_until_its_file_goes` |
| Redirects: prefixes are not taken off; numbers are not looked at (each by itself) | `a_loop_through_a_language_or_a_number_is_refused` |

## Part 3: the fixes of this review

**May this be pushed and released? Yes. May a site be advised to use previews, subject to a person's review? Yes.** BS1, BS2 and BS4, the three conditions of part 1, are closed by reading. A preview's database that became the live site's is no longer emptied by any path I could find: the site does not start on it, and `delete` and `create` ask the live database itself before they empty anything. Nothing Critical, High, Medium or Low is new. Two things stay open and are said to be open: the plugin host's fallback to the open network (BS5, in the ROADMAP) and a gap in the new redirect check that the old check had too (BS17).

Everything here is by reading. No test was run, so the authors' guard-removal table (rule 11) is not confirmed by me.

### Scope and what was not done

**Scope.** The tree at `f51efd60`, reset to `foundation`; the log contains "Merge the fixes of the seventy-eighth review". `git diff 1ce9f9e7^1 1ce9f9e7` (42 files), with the status table at the end of the review file.

**Read.** Every source change in full: `corlith-cli/src/preview.rs`, `backup.rs`, `remote.rs`; in the kernel `app.rs`, `preview/mod.rs`, `preview/promote.rs`, `governance/mod.rs` (`adopt_preview`), `governance/approvals.rs`, `told.rs`, `text.rs`, `language/configuration.rs`, `language/mod.rs`, `paths/changes.rs`, `paths/resolve.rs`; `corlith-media/src/svg.rs` and the fuzz target; `corlith-paths/src/store.rs` and `canonical.rs`. Around them: `prepare_after` in `app.rs`, every `Db::connect` in the command line, `redirect_location`, `redirect_at_query`, `reaching` and `crosses`. Tests: `a_loop_through_a_language_or_a_number_is_refused`, `a_text_format_does_not_get_the_name_of_another_by_translation`, the unit tests added to `preview.rs`, `promote.rs` and `svg.rs`, and the changed lines of two existing tests. The guide's new sections on adopting, the web API and host names.

**Not done.**
- Nothing was run, built, changed, committed or pushed. No build folder or scratch file was made.
- No guard was removed to see its test fail.
- The new tests in `crates/corlith-cli/tests/preview.rs` (605 lines) and `preview_site.rs` were checked by name against the table, not read line by line.
- The fuzz workspace's lock file was not checked against its manifest, and the target was not run.
- ARCHITECTURE and the ROADMAP were not read again in full.

### The findings

| Finding | Status | By | Note |
|---|---|---|---|
| BS1 | Closed | read | Two guards. `refuse_marked` stands in `prepare_after` before the owner connection and any migration, so it holds for `serve`, the job worker, `migrate`, deploy, tools and every command that calls `setup()` or `build()`. And `remove` asks the database the live environment opens for its mark and refuses when it is this preview's, whatever URL the record holds. `create` (through `up_to_date`) refuses too. Ways that open the database without the kernel (`backup create`, `restore`, `db`, the look of `waiting()`) empty nothing; a restore over a marked database takes the mark away with everything else, and the preview's record then finds a database that is not its own and leaves it. `preview adopt` is the operator's (`require_step_up`, `operator_only`), is refused inside a preview and through `preview run`, asks, removes the record first, takes off the mark under the gate's lock and records `preview.adopt`. It changes nothing else, and the guide says what an adopted copy lacks. Residue in BS19. |
| BS2 | Closed | read | The digest is compared before the empty plan. |
| BS3 | Closed | read | A document's line carries its value names. `decides` gives a note for formats, stages, listings, cards, types, presentations, search and the site's settings; the test lists the namespaces without one, so a new namespace fails it until somebody decides. The guide's sentence on cards is corrected. |
| BS4 | Closed | read | `--web-api` is recorded with the preview and is off without it. Rate limits and body limit come from the live site, `cors_origins` never. A token made in the preview is digested with the preview's own key. A token of the live site does not work there: tokens are not in the copy, `--whole` included, and the key is another one. The API sits inside the host guard. |
| BS5 | In part, as stated | read | The render service is held in the kernel for every preview and left out of the settings, with `dev_server_url`. `KernelHost::outbound` still answers with the open network when the context is gone; the ROADMAP says so. |
| BS6 | Closed | read | A version that waits in the preview is left, with its reason, when the live type will have no stages and the live item is published. Whether it will have stages is read after the configuration of the same plan is counted in. `published` is not brought when either side has stages. `review` is in the digest, whose version moved to 2. What stays is said: a stage set removed on the live site in the seconds between the second plan and the save. |
| BS7 | Closed | read | The order of restore and mark is unchanged. Instead the record of an unfinished preview stays while its database holds something and has no mark, for `create`'s cleaning, for `delete` and for a failed `create` alike. `delete --leave-database` ends it knowingly. |
| BS8 | In part, as stated | read | The scheme's own port is dropped from `--address`; the server stops when the preview is over; the guide explains hosts under one registered domain truthfully. `preview run NAME jobs work` does not stop (ROADMAP). |
| BS9 | Closed where fixed | read | Formats are found at any depth. `--whole` weighs more at a remote target. The id selector was not a finding: a key has no hyphen, and a unit test holds that. I agree. |
| BS10 | Closed | by name | The tests named in the table exist. `a_preview_has_no_setting_that_leads_out_of_it` sets the outward settings of the live site and finds none in the preview. |
| BS11 | Closed | read | An allow-list of function names. Letter case: lowered by ASCII, as CSS compares. Escapes: a backslash is refused before. Comments: `image-set/**/(` is no function to a browser and none here; `ima/**/ge-set(` is the unknown function `ge-set` to both and is refused. `var()` is allowed, but what a custom property could carry is itself in the same attribute and checked there. `id` and `class` are left out, rightly. A quoted font name with a parenthesis passes when a space stands before it. |
| BS12 | Closed | read | Manifest and target name 0.42; the target's assertions are the same in the new types. |
| BS13 | Closed for equal labels; the rest in BS18 | read | A translation is refused when it reads like another format's label in the site language or in its own. `choices` is the one source of the label for all five places that show it (content form, cards, plugins, `describe`, the person plugin), and tells colliding formats apart there. |
| BS14 | Closed | read | Beyond the bound `could` is false, so only a full administrator reads the request. |
| BS15, BS16 | Recorded | read | In the ROADMAP. Lost files: the due query leaves lost rows out, by the authors' trace and a new assertion; I did not trace it myself. |

**Existing tests that changed.**
- `every_translatable_document_kind_is_read_by_its_originals_readers`: the sample translation is now a different text for each document. Two formats may no longer share a label, so the old sample is refused by the new rule. What the test asserts is unchanged.
- The SVG fuzz target: byte strings became text, nothing else.
- `af8_a_lost_original_stays_listed_until_its_file_goes`: one assertion added.

### The new redirect check

**Does it refuse anything that is right?** Not that I found.
- A French redirect to an unprefixed path is now allowed where the old check, which stayed in one slot, would have called two of them a loop. The visitor arrives in the language without a prefix, where the French redirect does not answer, so allowing it is right.
- A site-wide redirect from `/news` to `/fr/news` is refused. That is right as long as nothing else can answer `/fr/news` first, and `crosses` keeps an alias in a language's slot from sharing a path with a site-wide redirect. I read the rule, not every writer that applies it.
- A French redirect at the same source is asked before the site-wide one, as a request asks.

**Does it still catch what it caught?** Yes for a loop within one slot whose targets are spelled as the visitor arrives, and for the count of hops. One kind of loop is missed, as it was before: BS17.

### New findings

### BS17. Info. A loop through the site-wide slot and the slot of the language without a prefix is not seen

- **Where.** `crates/corlith-paths/src/store.rs`, `arrival` (the two arms for a target without a prefix) and `check_chain` where the next hop takes the language of the redirect just followed.
- **What happens.** After a hop the check asks in that redirect's slot. When the redirect is site-wide, or belongs to a language that has a prefix, an unprefixed target is asked in the site-wide slot alone. A request for an unprefixed path is in the language that has no prefix, and that language's own redirects answer first.
- **Scenario.** A site in English only, or with English unprefixed. A redirect in the English slot from `/a` to `/b`, and a site-wide one from `/b` to `/a`. Both are stored, in either order. A visitor to `/a` goes round until the browser stops.
- **Why it matters.** Little: only who administers paths writes redirects, and the old check missed the same. But the comment says the check follows a target "as a request is answered", and here it does not.
- **How sure.** Sure of the code, by reading. Not run.
- **Fix.** Give `check_chain` the code of the language that has no prefix, and ask its slot too for every unprefixed arrival. Add the scenario to `a_loop_through_a_language_or_a_number_is_refused`.

### BS18. Info. What is left of BS13

A translator can still give a format a label that misleads without being another format's: the unfiltered one "Texte filtré, sûr", while the filtered one keeps its English label. The form shows the format's own name only where two labels collide. Showing the name beside every translated label would close it.

### BS19. Info. Small things in the fixes

- **Adopting a copy.** `adopt` finds the preview by the mark in the live database. When that database is a copy of the preview's (a dump loaded elsewhere), the record of the preview goes and the preview's real database stays marked and unlisted. Nothing is emptied.
- **An adopted site's own texts.** The guide names accounts, tokens and plugins. Without `--whole` the addresses inside content and configuration are stand-ins too, the site's own mail address among them.
- **The SVG list.** A function a browser adds later is refused until somebody puts it on the list, which is the right side to fail on. `device-cmyk()` and `image()` are examples today.
- **`refuse_marked` and a hand-made preview.** A site with `preview.name` set by hand opens any marked database, as the settings' comment allows. It then counts as a preview and holds itself back.

### Additions to the reading order

1. `crates/corlith-kernel/src/app.rs`, `prepare_after` from the database connection to the owner connection, with `crates/corlith-kernel/src/preview/mod.rs`, `refuse_marked`, `marked_in`, `unmark_in` (BS1).
2. `crates/corlith-cli/src/preview.rs`: `remove`, `Found`, `empty`, `adopt`, `up_to_date` (BS1, BS7).
3. `crates/corlith-kernel/src/governance/mod.rs`, `adopt_preview`.
4. `crates/corlith-cli/src/preview.rs`: `settings` with the test `a_preview_has_no_setting_that_leads_out_of_it`, and `until` (BS4, BS5, BS8).
5. `crates/corlith-kernel/src/preview/promote.rs`: `decides`, `staged_types`, the start of `Planning::item`, `formats` (BS3, BS6, BS9).
6. `crates/corlith-media/src/svg.rs`: `FUNCTIONS`, `safe_functions` and where `attributes` calls it (BS11).
7. `crates/corlith-kernel/src/text.rs`: `label_problem`, `tell_apart`, `choices` (BS13, BS18).
8. `crates/corlith-paths/src/store.rs`: `language_prefixes`, `arrival`, `check_chain`, with `crates/corlith-kernel/src/paths/resolve.rs`, `redirect_location` and `old_number` (BS17).
9. `crates/corlith-kernel/src/governance/approvals.rs`, `show`, the line that sets `could` (BS14).
10. `docs/guide/previews.md`, "A host name for a preview" and "If you want to keep one", against items 1 to 3.
