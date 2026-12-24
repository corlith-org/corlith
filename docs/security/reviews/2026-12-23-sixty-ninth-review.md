# Review 69 — backup and restore, pages and themes, and earlier fixes

Reviewed at `foundation` c279557. Nothing was changed, committed or pushed. One test was written to prove BJ1, run twice, and removed again; the build directory and scratch files are deleted. Part C was read by two helpers working from the same brief; I re-read their one finding of weight (BJ9) in the code myself, the rest of part C is their reading.

## Verdicts

| Part | Verdict | Conditions |
|---|---|---|
| A. Backup and restore | **Go with conditions** | 1. BJ1 fixed or decided by the owner before the guide's "awaiting independent verification" mark is taken off. 2. BJ2 and BJ3 fixed or written into the guide. |
| B. Pages and themes | **Go with conditions** | BJ6: either the two remaining addresses answer 302, or ARCHITECTURE stops saying "never 301". |
| C. Earlier fixes | **Go** | BJ9 (sessions) and BJ10 (an untested mapping) go into the ROADMAP's open items if not fixed now. BH4's guard has still not been removed by a run (BJ13). |

No Critical or High finding.

## Findings

### BJ1 — Medium — A backup brings the anchor that vouches for its own plugin ledger (proved by a run)

- **Where:** `crates/corlith-backup/src/plugins.rs:26-28` (`acceptable` lets `.ledger-head` in), `:207-214` (`settle` removes the server's head and puts the archive's in its place); `crates/corlith-kernel/src/governance/plugins.rs:1648-1692` (`adopt_ledger_key_at_startup`); `crates/corlith-kernel/src/app.rs:1065`, which `corlith restore` reaches itself through `env.setup()` (`crates/corlith-cli/src/backup.rs:241`).
- **What happens:** the ledger key exists so that whoever can write the database cannot make the site trust a publisher. A ledger written without a key is adopted under a new key with no decision only as far as the head exported *outside the database* covers it; anything beyond waits for `corlith plugin ledger-adopt`. A restore takes both the ledger rows and that head from one file.
- **Concrete case:** a server has `plugins.ledger_key` set (or a `.ledger-key` in its plugin directory). The operator restores an archive that is not encrypted, or passes `--unencrypted`. Its author wrote `plugin_ledger` rows without a key (publishers pinned as they like), matching `plugin_state` rows with grants, the packages, and a `.ledger-head` that fits. Within the same `corlith restore` the server's key is adopted for all of it, audited as the system's, and the plugins are trusted at the next start.
- **Proof:** a site without a key wrote one ledger entry and exported its head; backed up unencrypted; restored with `--replace` on a server with a key. Started without the archive's head: `ledger_adoption_pending() == true`. Started with it: `pending == false`, `ledger_authenticated() == true`. Passed twice on SQLite.
- **Weight:** the same author already controls every account in the restored database, and plugins run in the sandbox. What is new is that the one protection meant to hold against a database writer does not hold on this path. An archive encrypted with the site's key is not affected.
- **What to do:** do not take `.ledger-head` from an archive that the site's backup key did not open (leave the adoption pending, and say so in the restore's output). Or keep the server's own head and let a ledger that does not fit it wait for the operator. Either way, say in the guide that restoring an unencrypted archive needs `ledger-adopt`.

### BJ2 — Low — Opening somebody else's archive can take gigabytes of memory and unlimited disk (read from the code)

- **Where:** `crates/corlith-backup/src/rows.rs:19` (`MAX_ROW` 256 MiB), `:152` (JSON parsed whole); `archive.rs:478-491` (a frame of 1 MiB from a few dozen stored bytes); `restore.rs:619-643` (`put`), `plugins.rs:175-191`.
- **Case 1, memory:** a row of 256 MiB of `0,0,0,…` in a JSON column compresses to tens of kilobytes. `backup verify`, `sanitise` and the first pass of `restore` parse it into about 134 million values, some 4 GB and more while the vector grows. The process is the operator's, on the server.
- **Case 2, disk:** file and plugin parts have no limit but the manifest's own sum. A 50 MB archive can hold about a terabyte of zeros. The first pass reads it all, then `restore` writes until the storage is full; the files it added are then removed.
- **Documentation:** ARCHITECTURE says "nothing is held whole in memory but one row, one frame and the manifest". True, but one row may be 256 MiB before parsing.
- **What to do:** a much smaller row limit for reading (what `create` could ever write for the widest table), or a bound on the values of one JSON cell; before writing, compare `manifest.files.bytes` and `plugins.bytes` with the free space, or print them and refuse above a limit without a flag.

### BJ3 — Low — `corlith restore` does not say what it is about to put in place (read from the code)

- **Where:** `crates/corlith-cli/src/backup.rs:199-224`.
- **What happens:** `restore`, also with `--replace`, prints nothing of the manifest: not the date, the release, or that the file is a copy without personal data. `describe` is called only by `create`, `verify`, `show` and `sanitise`.
- **Concrete case:** an older backup, or the sanitised copy, stands under the name of the newest one (a mistake, or somebody who can rename files where backups are kept; encryption does not help, both are genuine). The site is replaced by it. The operator sees only counts of rows; the date is in the audit record afterwards.
- **What to do:** print `describe` before the first write, and after it in the result. Consider refusing a sanitised copy under `--replace` without a second flag.

### BJ4 — Low — Text from an archive goes to the terminal as it is (read from the code)

- **Where:** `crates/corlith-cli/src/backup.rs:290-343` (`describe`), `crates/corlith-cli/src/lib.rs:1027` (`Io::line` writes unchanged); error texts in `verify.rs:57`, `restore.rs:452`, `plugins.rs:177`.
- **Case:** `corlith backup show file` on a file somebody sent prints the manifest's `corlith`, `database`, `left_out`, `unknown_tables` and `missing` strings, and errors quote part names of up to 1024 bytes. Control characters and terminal escape sequences in them reach the operator's terminal.
- **What to do:** replace control characters in everything taken from an archive before printing (the plugin crate has `printable` for the same purpose).

### BJ5 — Low — What a restore leaves when its last step fails is deleted, and the remedy is not said (read from the code)

- **Where:** `crates/corlith-backup/src/plugins.rs:195-234` (`settle`), `restore.rs:125-136`.
- **Case:** the database is committed; `settle` then moves the old plugins into a temporary directory and the new ones into place. If a rename fails half way, both temporary directories are dropped: the old plugins and the staged ones not yet moved are deleted. The command says "not every plugin was put in its place" and "see above what is left to do", but nothing above says that the remedy is to run the restore again with `--replace`. The same holds for `replace_files`.
- **Also:** if the process is killed between the commit and `settle`, a `.restore-…` directory stays in the plugin directory for good; nothing removes it.
- **What to do:** name the remedy in the message and the guide; remove stale `.restore-*` and `.replaced-*` directories at the start of a restore.

### BJ6 — Low — Two addresses of the home item answer 301, though the setting may change (read from the code)

- **Where:** `crates/corlith-admin/src/site.rs:380-384` (`translation_page` → `moved_to`); `crates/corlith-kernel/src/paths/resolve.rs:320-343, 262-264` (a stored redirect to the item, answered with its stored status); both get `/` from `language::translation::path_for` (`translation.rs:643-646`).
- **Case:** an item is the home page. The internal address of one of its translations, and every former address of the item (the automatic redirects an alias change leaves), answer a permanent redirect to `/`. After the home page is changed, browsers and search engines that kept the redirect still send those addresses to `/`.
- **Documentation:** ARCHITECTURE ("its other addresses … answer 302, never 301") and the comment on `found` say otherwise. `tests/reference_site.rs` checks the alias and the item's own internal address only.
- **What to do:** in both places answer 302 when the address made is the home page's; add both to the test.

### BJ7 — Low — With server rendering on, every address that does not exist now costs a render, with no bound on how many at once (read from the code)

- **Where:** `crates/corlith-http/src/inertia/middleware.rs:368-377`, `inertia/mod.rs:577-588`, `inertia/ssr.rs:354-447`.
- **Before:** an error page was a document with the page object, and it started a session (a form's token).
- **Now, server rendering off (the default):** cheaper than before: no session is started, so a stranger's 404 no longer leaves a session row.
- **Now, server rendering on:** each error outside `/admin` for a visitor who is not signed in (not found, refused, too many requests, server errors; not a failed CSRF check) posts the page object and the whole compiled message catalogue, parsed from text each time (`ssr.rs:362`), to the render service.
- **Limits in the code:** 1.5 s per render, 2 MiB of answer, and a breaker per component (three failures, 30 s off). There is no cap on renders under way and nothing is kept between requests.
- **Consequence, judged by reading:** a stranger could already cause renders by asking for `/` or an item. New is that any address does, which is what scanners send most, and that answering a throttled client costs a render too. Renders of real pages wait behind them in the one render process; when they pass 1.5 s their own breakers open and those pages are drawn in the browser for 30 s. Degradation, not an outage.
- **Reflected:** nothing new. The page carries the status and the server's own message; the address is in the escaped page object as before.
- **What to do:** a cap on renders under way (above it, draw in the browser at once), and leave error pages out first when the cap is reached.

### BJ8 — Low — The test of the sanitised copy does not look at configuration (read from the code)

- **Where:** `crates/corlith-cli/tests/backup.rs:625-639`.
- **What:** the six words (an address's domain, two names, a password, "private") are searched in every row, except that `role_permissions` and `config` are let through for all six, because permission names contain "private". An address or a secret left in a `config` document would not fail the test, and `config` is the one table whose rows are chosen by name (`tables.rs:526`).
- **What to do:** let through only the word "private" in those two tables; put an address and a plugin's secret setting into the fixture's configuration.

### BJ9 — Low — A sign-in that first signs somebody out leaves the old session unremembered, so BD3 stays open on two paths (read from the code)

- **Where:** `crates/corlith-kernel/src/two_step.rs:156-159` (`after_password`), `:186-194` (`sign_in_with_link`); `crates/corlith-http/src/session.rs:571-581, 587-592, 621-629`.
- **Case:** a browser that is signed in sends the sign-in form for an account with two-step sign-in, or opens a one-time sign-in link. Both paths call `logout` first, which deletes the row outside `REPLACING` and cycles the id to none; `change_id`'s `end` then returns at once and writes no marker. A request from another tab that left before the answer finds neither session nor marker, and its answer takes the pending or new session away: the silent sign-out BD3 described. Nothing of an account is shown.
- **Documentation:** ARCHITECTURE says a session replaced "because somebody signed in, reached the second step…" is remembered. `a_replaced_session_is_remembered` signs in only on a session with nobody in it.
- **What to do:** on these paths end the signed-in session as replaced; add the case to the store test and `tests/sessions.rs`.
- **Beside it (Info):** in `two_step.rs:502-509` (`stay_signed_in`) the old session is, for one query, neither there nor remembered; the comment at `session.rs:424` says there is no such moment.

### BJ10 — Low — The mapping of a server's own time-out is tested against no server (read from the code)

- **Where:** `crates/corlith-db/src/error.rs:69-76`, the only test at `crates/corlith-db/src/db.rs:836-851`.
- **What:** the test feeds `cut_off_by_time` an error it built itself. Nothing runs a statement that PostgreSQL (57014), MariaDB (1969) or MySQL (3024) ends, so nothing shows that such an error is recognised, nor that a `Tx` or a `Scope` then refuses to go on or commit. A driver upgrade that reports the code differently brings the finding back with no failing test.
- **What to do:** one test per backend with a short deadline and a slow statement, asserting that the next statement and `commit` fail, for a `Tx` and inside a `Scope`.

### BJ11 — Info — Smaller points in backup and restore (read from the code)

- **Key file.** `--key-file` is read whatever its permissions, and the guide does not say to keep it, or the settings file with `backup.key`, readable by the server's account only.
- **Running server.** Nothing looks whether a server runs during a restore. The guide says so plainly; a check of maintenance mode or of the job producers' last sign of life would catch the common mistake.
- **Addresses the copy does not find.** `mail.rs` finds `@` and `%40`. An address written with a character reference (`&#64;`) or as an escape inside text that itself holds JSON stays. The guide's "mail addresses in what is left are replaced" is slightly more than the code does.
- **Plugins changed during a backup.** Packages are read after the database; the guide says not to change plugins meanwhile, the command does not notice if it happened.

### BJ12 — Info — Smaller points in pages and themes (read from the code)

- **Cost of `key:<type>/<key>` as home page.** `home::is_item` is asked by every `path_for`; with the key form each call is a query on the keys table (`home.rs:63-66`), besides the cached settings. One per link made singly.
- **A stray comment.** In `crates/corlith-kernel/src/tools/site.rs:262-264` the description of `key_for` now stands above `may_set_dates`; `key_for` has none.

### BJ13 — Info — Smaller points in the earlier fixes (read from the code)

- **BH4.** By reading, `bh4_a_record_read_again_lets_go_of_its_file` fails without the guard at `file_uses.rs:784-794`, but nobody has removed the guard and run it. Rule 11 of the working agreement is not met by a run.
- **BH3.** A place can leave the stored list of failures without having been read again (the label is the item, not the revision), and `no_longer_fail` writes back its own older copy of the list over one another pass changed meanwhile. Only the warning is affected; collection goes by the pass's own failures.
- **BG4.** A public portrait uploaded before the fix still tells its stored name and time on `GET /files/<id>` (`media.rs:1168-1170`); the guide says older portraits are public, not that their name is told.
- **`move_aside`.** When the rename keeps failing past the retry, `stage` counts it as a refused entry and deletes a good store entry (`runtime/cache.rs:283-298`). It fails closed.
- **72223a2.** No case found where a change is rolled back or kept from other instances. But the export of the ledger head and the claim of addresses, which every maintenance look used to repeat by accident, now wait for the next real change after a failure; and what a gated open appends to the ledger is committed without exporting the head.
- **Server time-out without a deadline.** A statement ended by a limit the operator set on the server, with no deadline of the process around it, is an ordinary error (`db.rs:104-109`). Worth a sentence in the documentation of `Tx`.
- **A test that shows less.** `statements_given_up_while_they_wait_stay_within_the_pool` (`cut_off.rs:742`): with a pool of one, four of five rounds time out waiting for a place, not in a statement.

## Answers to the questions

**1. An archive somebody else made.**
- **Paths.** Files go only to keys `StorageKey::parse` accepts, in a storage configured here. Plugin files go only below `<id>/<version>/…` with ASCII segments, no hidden names, no device names, at most 16 deep, or to `.ledger-head` and `.revoked-keys`; written with `create_new` into a fresh directory. `.ledger-key` and the compile cache are refused.
- **Tables and columns.** Names come from this release's migrations; the manifest's columns must equal them exactly. Rows of a table the release makes anew are read but never inserted, so an archive cannot bring one-time links.
- **Sizes and counts.** They must add up to what is there, but nothing bounds them (BJ2).
- **Authority.** Every account, role and grant in the archive is the site's afterwards; that is what a restore is, and the guide says "whoever has the file has the site".
- **Plugins.** BJ1.
- **Configuration pointing elsewhere.** The manifest's settings are for reading only; nothing of the server's configuration is taken from an archive.
- **Encryption.** AES-256-GCM, a key per archive from HMAC-SHA-256 over a header with 32 random bytes, the nonce the chunk's number and a last-chunk flag, the header as associated data. A cut, a swap, a chunk from another archive, a flipped flag or a wrong key do not open; the last chunk is tried first, so a wrong key shows at once. With a key set, a plain archive is refused without `--unencrypted`.
- **In clear.** In an encrypted archive: the 64-byte header and the length. Without a key: everything, and the command and the guide say so. The written file is the owner's only on Unix.

**2. Restore.**
- **Faults by stage.** Check fails: nothing changed. Files or plugins fail: added files removed, staged plugins dropped. Sessions ended, then the database fails: as it was on PostgreSQL and SQLite; empty tables on MySQL and MariaDB, as the guide says. After the commit: BJ5.
- **Another process.** Not guarded (BJ11).
- **Kept or lost.** Sessions go; one-time links, enrolment codes, previews, counters, caches, derivatives, the idempotency answers and the search index are made anew; API tokens are revoked and jobs cancelled unless asked otherwise. The audit chain comes back whole and the restore is its next record. Files only the replaced site had stay in the storage, which the command says.
- **The sanitised copy.** I read `tables.rs` line by line against what the tables hold. No column with a secret or a name is kept. The site keys (`auth`, `api`, `plugins`, `media`, `listings`, `shared_preview`) go with their key-value namespaces, plugin settings with their configuration names, account cards with every row that names one. What stays is what the guide lists: content with unpublished items and old revisions, and pseudonymous account rows with their dates and roles.

**3. Home page.** The item is shown only when published, an original, and viewable by the asker; anybody else gets the list, the same as when no item is chosen. The redirect from the item's own address comes after its access check. Cache entries are per access context as for every page, under a key of their own and tagged with the site settings. No loop: `/` and the redirect ask the same predicate. Canonical address, alternates and the sitemap go through `path_for`. BJ6 is the exception found.

**4. Error pages.** BJ7.

**5. `is_same_site`.** It sees a cleaned address: leading and trailing control characters and spaces are cut, tab and line breaks removed, any other control character in a relative address refused (`url.rs:15-42`). Of what is left, `//`, `/\`, `\/` and `\\` are the forms a browser takes to another host, and all four are refused. A wrong answer would only drop `nofollow`; `noopener noreferrer` stays on every link. Dates on import: only with `content.set_dates`, checked when planning and again when creating, only for an item the import creates, never in the future, and written into the revision's log.

**6. Part C.** In the tables below and BJ9, BJ10, BJ13.

## Checked and found right

- **Archive format:** frame lengths, a manifest that must end exactly at the footer, parts that must end exactly where the manifest begins, order of kinds, one manifest only.
- **Restore:** `take_back` and `replace_files` stay aligned with the list of added files; a file already there is compared by digest; the storage keeps nothing of a part that fails its digest.
- **Sanitising:** unclassified tables are emptied and named; replaced addresses are the same throughout one copy and differ between copies.
- **Themes:** dark colours are held to `#rrggbb` and the same contrast pairs; only `data-kind` and `data-arrangement` with plain names may qualify the root.
- **Feeds:** the author's name is escaped and comes only from a public card where bylines are on.
- **Sessions (BD):** a stolen old id gains nothing in the ten seconds (the marker is a separate row that loads as no session), nothing crosses accounts, a sign-out is not remembered, `end_all` removes markers too.
- **Other tabs:** only same-origin script can trigger or suppress the end of history, and what stays readable is what ARCHITECTURE lists.
- **MySQL connection limit:** BE1 to BE5 close; BE6 is open as recorded.
- **Unused files:** BH1, BH2, BH3, BH5, BH6 close for the cases reported; BG1 to BG4 close, BG4 for private files.
- **Statement time-out:** the three codes are right, a lock time-out is not mistaken for one, and every statement, commit, scope and savepoint refuses after it.
- **Self-service records:** counted by the epoch hour of the kernel's clock; no time zone involved.

## Not checked

- Only one test was run, on SQLite. Nothing was run on PostgreSQL, MySQL or MariaDB, on Linux, or in a browser.
- A restore with a hardened database role (`owner_url`): whether the runtime role has its grants on the new tables before the restore's own audit record is written. By the guide it should; I did not follow it.
- BJ2's figures are computed, not measured.
- A restore of a backup taken while a pass of the unused-file collector was among a plugin's records.
- The frontend's `Site/Home` with three shapes of props; the e2e suites.
- BD2, BD5, BD7 beyond the presence of their tests; BG1 and BG2 beyond the rules.
- The account, state, maintenance and deploy tools, which the other reviewer has.

End of review 69
