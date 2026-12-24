# Seventy-first security review: environments, importers, releases and the faster compile (2026-12-24)

## Scope and method

Reviewed `git diff 3e7a567 71fb144` (122 files, about 20,700 lines added) in a worktree reset to `71fb144`. Nothing was changed, committed or pushed.

**How it was read.** I read piece 1 myself, in full. Pieces 2, 3, 4 (in two halves: the parser crate, and the kernel side) and 5 were each read by a parallel reviewer working from the same brief. I then read the cited code for the findings that carry a condition (BL1, BL2, BL3, BL5, BL6, BL11, BL12, BL14), and the junction between pieces 1 and 3 (what a synced archive vouches for). The other findings are reported as the reviewers stated them, with their confidence.

**Read:**
- `docs/AGENTS.md`, the seventieth review with its status table, and the ARCHITECTURE, ROADMAP and guide sections the changes touch.
- Piece 1: the whole diff of `corlith-backup` and `corlith-cli/src/backup.rs`; `restore.rs`, `plugins.rs`, `seal.rs` (`SealedReader::open`) around it; the ledger-key functions in `corlith-kernel/src/plugins.rs`; `governance/plugins.rs` (start-up adoption); `corlith-plugin/src/manager.rs` (`open_mode`) and `state.rs` (adoption); both new tests in `corlith-cli/tests/backup.rs`.
- Piece 2: the full diff of the core, db, entity, cache and auth crates and the kernel's boxing commits; the scanners of every test that reads sources.
- Piece 3: `remote.rs`, `targets.rs`, `sync.rs`, `scaffold.rs`, `backup.rs` in full; `tests/targets.rs` and the ssh stand-in.
- Piece 4: all of `corlith-import/src` (the `body.rs` tests only in part), `markup.rs`, `imports.rs`, `tools/imports*`, migration `0011_imports`, `tests/import.rs`.
- Piece 5: `release.yml`, `xtask/src/release.rs`, `Dockerfile`, `.dockerignore`, `RELEASING.md`, `installing.md` in full.

**Ran:** nothing. No build, no test; `target/agents/r71` and the scratch directory were never made. Every finding is from reading.

**Not done:**
- The merged tree was not compiled or tested by me, on any database.
- No optimised build of the command line (see BL4).
- The release workflow has never run; pinned action hashes, the base image digest and the behaviour of `gh`, cosign and `actions/attest` could not be checked offline.
- Not read: the sqlx sources, `fetch_pinned` and the address checks of the guarded client (they predate the diff), the sanitiser, the fixture XML, the fuzz lock file, `tests/scaffold.rs` beyond its outline.
- Load questions are reasoning only.

## Verdict per piece

| Piece | Verdict | Conditions |
|---|---|---|
| 1. Fixes of the seventieth review | **Go** | None. BL1 and BL2 into the ROADMAP or the guide. |
| 2. The faster compile | **Go** | One optimised build of `corlith-cli` at the merged head before a tag (BL4). |
| 3. Targets, sync, scaffold | **Go with conditions** | BL5 fixed (a bound on what a source may send); BL8 said in the guide. |
| 4. Importers | **Go with conditions** | BL11 (no two runs at once) and BL12 (a person's file recorded as the import's) fixed; BL13 corrected in the guide or the code. |
| 5. Release workflow and packaging | **Go with conditions** | BL18 and BL19 fixed; one manual run and one pre-release on GitHub before the first real release. |
| The batch as a whole | **Go with conditions** | One build and the batch's tests on the merged tree `71fb144`, the source checks among them (`cache_surfaces`, `step_up_coverage`, `tools/scan.rs`). |

No Critical, High or Medium finding. Seventeen Low, the rest Info.

## Findings

### Piece 1

**BL1 — Info — A commit whose outcome is unknown takes the new ledger key away**
- **Where:** `crates/corlith-backup/src/restore.rs:230-246`.
- **What happens:** when writing the database fails, the key made for `Ledger::KeyMade` is removed. If the failure is a lost connection after the commit was sent, the foreign ledger may be in the database with no key beside it. The message then says "the database is as it was".
- **Weight:** the writer of the archive cannot cause it; it needs a fault at one moment. On MySQL and MariaDB the same error path leaves the tables empty, which is safe.
- **Confirmed:** by reading. Fairly sure of the flow; the chance is small.
- **Fix:** leave the key in place on any failure after the transaction began (a key beside an empty site harms nothing), or remove it only when a read shows the ledger table empty.

**BL2 — Info — A restore that is killed leaves a key nobody was told about**
- **Where:** `restore.rs:218-223`, `crates/corlith-cli/src/backup.rs` (the `KeyMade` message is printed only at the end).
- **What happens:** killed between making the key and the commit, the key stays. The next restore finds a key, reports `Settled`, and never prints "keep a copy of it apart from the database". The plugins are still held and `ledger-adopt` is still named, so it fails closed.
- **Beside it:** a `.ledger-key-…` temporary file from a kill inside `make_ledger_key` is never cleared. It is 0600 and unused.
- **Confirmed:** by reading.
- **Fix:** say in the restore's output whenever `.ledger-key` exists and no `plugins.ledger_key` is set that it must be kept; one ROADMAP line otherwise.

**BL3 — Info — The guide's sentence on unencrypted copies is wider than the code**
- **Where:** `docs/guide/self-hosting.md`, "A copy for development": "its plugins are held where you restore it until you decide".
- **What happens:** a copy restored on a server whose ledger key authenticated the ledger's entries (the same site, or one sharing its ledger key) is not held: the entries are authentic by the key, whatever the archive is. That is the design of the ledger key, not a hole, but the sentence promises more.
- **Confirmed:** by reading `manager.rs:1186-1282`.
- **Fix:** add "unless this server's ledger key wrote the record".

### Piece 2

**BL4 — Low — The optimised build without `#![recursion_limit]` is not proven at the merged head**
- **Where:** commit `ca3f47f`; `docs/ROADMAP.md` ("The time the kernel takes to compile…").
- **What happens:** the ROADMAP says the compiler stands at 110 to 120 of 128 levels and that "a few more around it (a command, a test) need the attribute again". Two later merges put new commands around kernel work. Only the Dockerfile and the release build are optimised, so a regression shows first as a failed release build. Loud, not a security matter.
- **Confirmed:** not run; the build rules excluded it. Unsure whether it fails.
- **Fix:** one `cargo build --release -p corlith-cli` at `71fb144`.

**Info, no number.** `exec.rs:89-99`, `449-451`, `495-513`: a statement is now built and guard-checked before the deadline check and the savepoint on every handle, not only on guarded ones. A statement that cannot be built no longer opens a savepoint or marks a scope as cut off. Nothing has reached the server at that point, so I see no harm. One sentence in the module doc would record it.

### Piece 3

**BL5 — Low — A hostile source can fill the destination's disk**
- **Where:** `crates/corlith-cli/src/sync.rs:436` (the source's `header.bytes` becomes `--bytes`), `:609-610` (that many bytes are spooled before any check).
- **What happens:** the number is the source's own. `check_size` and `verify` run after the whole spool is written, and nothing compares it with free space or a ceiling. A compromised `@staging` synced to `@local` writes until the disk is full or the operator stops it.
- **Confirmed:** by reading; I read the lines. Sure.
- **Fix:** refuse a size above a stated ceiling, or above free space, unless `--any-size`. Add it to the ROADMAP if left.

**BL6 — Low — A hostile destination can exhaust local memory**
- **Where:** `sync.rs:453-457`. The destination's output goes into an unbounded channel that is drained only after the copy returns.
- **What happens:** a destination that never reads its input and prints without end blocks the copy while the queue grows.
- **Confirmed:** by reading. Sure of the mechanism; the weight is small.
- **Fix:** a bounded channel, or print in the listener thread.

**BL7 — Low — The stop handler can race the start of the restore**
- **Where:** `sync.rs:649` against `:795-811`.
- **What happens:** the handler reads `restoring` as false, removes the work directory, prints "Stopped. Nothing was changed." and exits, while the main thread may already have set the flag and entered the restore. A half-written `before-*.corlith` can also stay, since it is outside the work directory.
- **Confirmed:** by reading. Medium that the race exists, low that it harms.
- **Fix:** one atomic state claimed by `compare_exchange` on both sides.

**BL8 — Low — The go-back command a sync prints can leave the site's own plugins held**
- **Where:** `sync.rs:642-646`.
- **What happens:** on a destination without `backup.key` the before-file is not encrypted, so nothing vouches for its ledger when it is restored (`restore.rs:126-142`). A development site gets its own plugins back held, and the first sync may have made a `.ledger-key` there. Every sync also leaves the destination's plugins held until `plugin ledger-adopt`; that follows from BK1 and BK2 and is right, but the sync section of the guide does not say it.
- **Confirmed:** by reading; not run. The test goes back with a key set.
- **Fix:** one sentence in the guide and in the printed line.

**BL9 — Low — Two claims rest on tests that do not run everywhere**
- No stand-in mode emits escape, C1 or bidirectional characters, so the claim that a remote site cannot steer the terminal (`sync.rs:205-206`) has no end-to-end test. The code does apply `render::printable` at `:134`, `:223` and `:474`.
- The quoting test with a real `sh` returns silently when none is found (`remote.rs:586-589`), so on Windows it proves nothing; Linux CI carries it.
- **Confirmed:** by reading.

**BL10 — Info — For `corlith @NAME <command>` only the targets file decides whether the name is asked for**
- **Where:** `remote.rs:314`. A wrong `production: false` removes the question for `@x restore --replace` and the like. Stated in ARCHITECTURE and the guide. `sync` asks either the file or the site, and the site refuses by itself.
- **Beside it:** `corlith @production backup create -` and `personal export` take personal data out whole by an explicit command without the name being typed. Between two targets that both say non-production, `sync` copies whole by default, as the help says.
- **Fix (hardening):** let grave commands refuse on a production site unless a marker is passed.

### Piece 4

**BL11 — Low — Nothing stops two runs, or a run and its rollback, at the same time**
- **Where:** `crates/corlith-kernel/src/imports.rs:444-464`, `:492-520`; `tools/imports/undo.rs:75-85`, `:113`.
- **What happens:** a second `import run` over the same file finds the `running` row, takes the same run id, deletes the live run's messages and works beside it. `import rollback` has no state check, and by default takes the newest run not `rolled_back`, which may be the one still working.
- **What holds:** the unique index and the record written in the item's transaction prevent double items; deletions are held to exact revisions.
- **What is lost:** messages, counts, and a final state that is whichever process ends last.
- **Confirmed:** by reading; I read `begin` and `run_of`. Sure. Not in the ROADMAP.
- **Fix:** refuse `begin` while a run of the same digest is `running` and recently updated, and refuse a rollback of a `running` run without a flag.

**BL12 — Low — A file reused from a person's own library is recorded as made by the import**
- **Where:** `tools/imports/run.rs:535-545`; `media.rs` `bring_in`; `corlith-media/src/upload.rs:515-530`.
- **What happens:** when the mapping names an owner who already has a public file with the same bytes, the upload returns that file. The record is written as made by the import and counted "new"; a rollback then asks to delete it. `delete_unused` refuses while anything uses it or it was claimed recently, so only an unattached upload is at risk.
- **Confirmed:** by reading. Medium-high on the mechanism, low on real harm.
- **Fix:** return the duplicate flag from `bring_in` and record `made = false`.

**BL13 — Low — A file somebody deleted here is fetched again, and the guide says otherwise**
- **Where:** `run.rs:519-542` with `plan.rs:196-211`; `docs/guide/moving-a-site.md`, "Running it again".
- **What happens:** a record whose file is gone is not "known", so the next `--fetch-media` run fetches it again. Items, menus and links are not brought back; files are.
- **Confirmed:** by reading. Sure.
- **Fix:** treat such a record as "deleted here: left", or state the exception.

**BL14 — Low — A rollback of a run that fetched files normally ends `partly_rolled_back`**
- **Where:** `undo.rs:117-121`. The entries that used a file are deleted moments before it, so the file counts as recently claimed and is kept. The default rollback then picks the same run again.
- **Confirmed:** by reading; the length of the grace period was not read. Medium.
- **Fix:** explain the state in the guide, or delete files in a later pass.

**BL15 — Low — A rollback can delete a menu link added under one it removes**
- **Where:** `tools/site.rs`, `import_undo` (menu link and menu arms); `imports.rs:745-763`. The check for children and the removal of the subtree are separate steps.
- **Confirmed:** by reading. Medium; the window is milliseconds.
- **Fix:** check again inside the closure that changes the menu.

**BL16 — Low — The survey's memory bound does not count what it keeps**
- **Where:** `crates/corlith-import/src/survey.rs:54-98`, `:100-130`. An entry's id and parent, and a menu link's menu, address and parent, are not counted. A file of 500,000 menu links with long values can hold several gigabytes while the counter reads about 150 MiB.
- **Weight:** memory in proportion to the operator's own file, in a command-line process; but the bound exists for this.
- **Confirmed:** by reading and arithmetic; the figure is an estimate.
- **Fix:** count every kept string.

**BL17 — Low — What the import's tests and fuzz target do not prove**
- The media host stand-in replaces the outbound client whole. The import tests show the host list and that a name resolving to a private address is never fetched; pinning, no redirects and the size cap rest on the guarded client's own tests.
- No test covers: rollback of files, redirects and menus; a staged type; a password-protected entry; an update that publishes; two runs at once.
- `hostile_markup_leaves_no_script_and_no_odd_address` asserts the address half for parts only. In the markup form `href="javascript:…"` is written out and the field format's sanitiser removes it later; no kernel test shows the stored value.
- The fuzz target asserts "no panic" only: `shown()` checks its own result, and the results of `parts`, `markup` and `text` are discarded. It has never run, which the ROADMAP says.
- **Confirmed:** by reading.

**Info, no number.**
- With `--fetch-media`, files shown by drafts and password-protected entries are stored public, reachable by an unguessable id. They were public on the old site. A line in the guide.
- Records are keyed by the address the file states for its site. A second file claiming an earlier import's address and ids updates, and can publish, items that import made and nobody changed. Documented as "a newer export of the same site"; the operator should know the identity is the file's claim.
- Links go into an existing menu of the same name, enabled. The guide says so.
- Term ids are `set/slug`, and both parts may hold `/`. Both come from the same file, so nothing crosses a boundary.
- Creation dates far in the past (year 1, negative years) pass; only the future is filtered. What each database does with them was not checked.

### Piece 5

**BL18 — Low — A fix release on an older line may be marked "Latest"**
- **Where:** `.github/workflows/release.yml:325-329`. `--latest` is given to `gh release create --draft` only; the `gh release edit --draft=false` that publishes does not repeat it.
- **What happens:** GitHub's update call may then make the release latest by default. The image tag `latest` is handled apart and rightly.
- **Confirmed:** by reading; the behaviour of the API is from memory, not run. About two in three.
- **Fix:** repeat `"${kind[@]}"` on the edit line.

**BL19 — Low — Images are pushed and signed before the release exists**
- **Where:** `release.yml:283-314` before `:317-329`; `docs/RELEASING.md:99-104`.
- **What happens:** if a later step fails, `latest` already names a version with no release, and the signatures are in the public log. RELEASING allows deleting the tag and tagging again "while nothing was published"; after such a half run two different builds would verify as the same version.
- **Confirmed:** by reading; I read the order of the steps. Sure.
- **Fix:** create the draft first, push and sign after it, publish last. Say in RELEASING that the version is spent once `publish` has started.

**BL20 — Low — The bill-of-materials check in the guide accepts any workflow of the repository**
- **Where:** `docs/guide/installing.md:99`. It lacks the `--signer-workflow` and `--source-ref` that line 84 has.
- **Weight:** today only somebody with write access could make such an attestation.
- **Confirmed:** by reading. Sure.
- **Fix:** add the two flags.

**BL21 — Info — What the safeguard does and does not hold**
- It fails closed where meant: with `RELEASE_ENVIRONMENT` unset (an environment GitHub made by itself, or a fork) the first step of `publish` stops before any download.
- It does not hold against a writer. The guard, the `environment:` line and the `permissions:` all live in the workflow file of the tagged commit. Whoever can push a `v*.*.*` tag can tag a commit whose workflow drops them and still get a certificate reading `release.yml@refs/tags/v…`.
- The real control is the tag ruleset. RELEASING should say that everything else rests on it, and that a token of the reviewer's account can approve the environment.
- A variable of that name at repository or organisation level defeats the guard; the document warns of this.

**BL22 — Info — Smaller points**
- `installing.md:229-237`: `cosign verify` checks the tag as it resolves then, and `docker run` pulls the tag again. Suggest running by the digest printed.
- Not pinned: `dnf install` in the build container, the cargo-deny version, the Node patch level, `apt-get` in the image. All in jobs with read-only rights. RELEASING admits the Debian packages, not the AlmaLinux ones.
- `.github/dependabot.yml` does not watch `crates/corlith-import/fuzz`.
- `docs/ARCHITECTURE.md` does not name `corlith_core::Opaque` or `corlith_core::boxed`.

## Answers to the places named for closest reading

**1. Whose plugins a restore trusts.**
- `Archive::own_key` is decided once, on the handle that is read from then on, and every chunk read is proved by the site's key. A key named with `--key-file` that is another one fails where the site's own opens the file.
- `sanitise` drops the head unless the source was opened by the site's key.
- A server with a key: a foreign ledger waits for `ledger-adopt` (no anchor means every entry is surplus).
- A server without one: an unkeyed foreign ledger gets `KeyMade` before the database is written. A foreign ledger with any keyed entry holds everything through `key_missing`. An archive with packages and no ledger entries is held as unvouched, with or without a key.
- The made key lies beside the packages it guards, so losing the directory loses both.
- I found no route left open. The remainders are BL1 to BL3.

**2. Behaviour.** No change found in guards, savepoints, cut-offs, dropped commit or rollback futures, mutexes across awaits, kept rows or retries, apart from the ordering noted under piece 2. `cache_surfaces.rs` is the only check that follows callers by name; the correction in `1ccbbe9` is right and no other split function hides a cache call. `step_up_coverage` follows only functions taking an `Actor`, and none was split.

**3. Sync and targets.** Quoting, option injection and the targets file as input were found sound. Production is overwritten only with `--into-production` and its typed name, by the file or by the site. Sanitising is on by default where either says production, done at the source. A synced archive must open without a key, so it never vouches for plugins, also between sites sharing a `backup.key` (tested). Open: BL5 to BL10.

**4. A hostile export file.** Any DOCTYPE is refused; size, depth, counts and time are bounded; control and bidirectional characters are removed; stored markup passes the field's sanitiser; only the operator imports; owners come from the operator's mapping only; publishing, dating and replacing are held as the guide says; fetching is off by default and limited to named hosts with redirects refused. Open: BL11 to BL17.

**5. Releases.** Only a pushed tag reaches `publish`; no expression is interpolated into a script; no cache is shared; only `publish` holds write rights and it runs no repository code. Archives hold a fixed list with fixed modes and no local paths beyond the compiler's. The main verification commands bind repository, workflow and tag. Open: BL18 to BL22.

## Status of BK1 to BK5

| Finding | Status | Note |
|---|---|---|
| BK1 | Closed | The copy and the restore ask one function, on one handle. The beside-point (second opening) is gone. |
| BK2 | Closed | Key made before the database is written; messages follow the case. Remainders BL1, BL2. |
| BK3 | Closed | The row is named by table and key, control characters written out. Field validation was not looked at, as the author says. |
| BK4 | Closed as recorded | The audit record names what was kept; the meaning of "installed" is in the ROADMAP. |
| BK5 | Closed | The sign-in stamp was no defect; BI13's remainder is in the ROADMAP; `stay_signed_in` has a test; the render test now fills all sixteen places. |

All by reading; I ran none of the tests.

## What a person should read before release, in order

1. `crates/corlith-backup/src/restore.rs`, `Trust::on` and lines 200-246, with `open_for_site` in `archive.rs`: this decides whose plugins a restored site trusts.
2. `crates/corlith-cli/src/sync.rs`, `pass_on`, `receive` and the stop handler (BL5 to BL8).
3. `crates/corlith-cli/src/remote.rs`, `quote` and how the ssh command line is put together, with the weighing of commands at line 314.
4. `crates/corlith-kernel/src/imports.rs`, `unfinished` and `begin`, with `tools/imports/undo.rs` (BL11, BL14).
5. `crates/corlith-kernel/src/tools/imports/run.rs`, `entry`, `file` and `item`: what an import may publish, own, date and replace.
6. `.github/workflows/release.yml`, the `publish` job from line 205, with `docs/RELEASING.md` steps 2 and 4 (BL18, BL19, BL21).
7. `docs/guide/installing.md` lines 60-100: what each check proves.
8. `crates/corlith-db/src/exec.rs` lines 89-99 and 449-513: the one ordering change of the faster compile.
9. The result of one full run on `71fb144`, and of one optimised build of the command line.

## Status of the findings (added by the author of the fixes)

"Fix written" means fix written, awaiting independent verification. Each finding was checked against the
code first; none was wrong. In the last column `targets.rs`, `import.rs`, `tools.rs` and `backup.rs` are
files of `crates/corlith-cli/tests`; a name without a file is a unit test beside the code.

| Finding | Status | Where | Test |
|---|---|---|---|
| BL1 | Fix written. A commit that fails is a state of its own, "not known": the ledger key and the files that were added stay, and the message says to run the restore again with `--replace`. Any failure before the commit was sent is as before | `corlith-backup/src/restore.rs` (`State`, `commit`) | `a_restore_whose_commit_got_no_answer_keeps_what_the_rows_need` (`hostile.rs`). The lost answer is made up by the test: the commit goes through, and its result is replaced |
| BL2 | Fix written: a restore that finds a `.ledger-key` in use says each time that it must be kept. A `.ledger-key-…` left by a kill inside `make_ledger_key` is still not cleared: that is the plugin side's code, and in the ROADMAP | `corlith-cli/src/backup.rs` (`run_restore`) | `a_server_without_a_ledger_key_holds_what_nothing_vouches_for` (`backup.rs`) |
| BL3 | Guide corrected | `docs/guide/self-hosting.md` | |
| BL4 | Built: `cargo build --release -p corlith-cli`, 26 minutes on Windows, with no `recursion_limit`. Not built on Linux | | |
| Ordering in `exec.rs` | Said in the module's documentation | `corlith-db/src/exec.rs` | |
| BL5 | Fix written. More than 64 GiB, or so much that less than 1 GiB of the disk stays free, is refused before a byte is written. `--any-size` takes it. The free space is asked of the crate `fs4` (new); where it cannot be read, the ceiling alone holds | `corlith-cli/src/sync.rs` (`has_room`) | `what_a_source_says_it_sends_is_held_against_a_ceiling_and_the_disk`, `a_hostile_site_fills_no_disk_and_steers_no_terminal` (`targets.rs`) |
| BL6 | Fix written. There is no queue: what the other side says is printed as it comes, a thousand lines of each kind, while a thread of its own sends the copy | `sync.rs` (`pass_on`, `Shown`) | `what_the_other_side_says_is_shown_up_to_a_bound`. A destination that never reads and never stops talking was not played through |
| BL7 | Fix written. A stop and the start of the restore claim one atomic state. The backup of what was there is written in the work directory and gets its name once it is whole and the restore has the claim; if nobody can be told of it, it goes again | `sync.rs` (`Point`, `receive`) | `a_stop_and_the_replacing_never_both_go_on`, `a_sync_keeps_its_newest_three_backups` (`targets.rs`). A real signal at that moment is not tested |
| BL8 | Fix written. The printed way back says that the plugins will be held if the site has no `backup.key`; the guide says so too, and that every sync leaves the destination's held | `sync.rs` (`way_back`), `docs/guide/self-hosting.md` | `a_way_back_says_when_the_plugins_will_be_held` |
| BL9 | Tests written. The stand-in sends escape, C1 and bidirectional characters in all it says. Where there is no `sh`, or no bash for the completion, the tests fail and say what is not tested; `CORLITH_TEST_WITHOUT_SH=1` passes over them. On Windows Git's own are found | `tests/support/stand_in.rs`, `corlith-cli/src/remote.rs` | `a_hostile_site_fills_no_disk_and_steers_no_terminal`, `a_shell_completes_names` (`targets.rs`), `a_shell_reads_back_what_was_quoted` |
| BL10 | Fix written. A grave command goes to a target the file does not call production with the hidden option `--unless-production=<TARGET>`, and a site that is production by its own settings refuses it (exit status 7). A site of an earlier version does not know the option and refuses the command. `backup create -` and `personal export` still count as no harm: in the ROADMAP | `remote.rs` (`agreed`, `not_at_production`), `corlith-cli/src/lib.rs` | `a_production_target_is_named_before_harm_is_done` and one end to end in `targets.rs` |
| Backups that `sync` keeps (ROADMAP) | Written. After a sync that ended well the newest three that `sync` made there stay. Which those are is in a list beside them, with size and time: a file that is not in it, or was changed, is never removed. `--keep-backups` keeps all. Files of earlier versions are not in the list and stay | `sync.rs` (`Backups`) | `only_backups_that_sync_made_are_removed`, `a_sync_keeps_its_newest_three_backups` (`targets.rs`) |
| BL11 | Fix written. Of the runs and rollbacks over one old site one works. It moves the row's `updated_at` every five seconds, only from the value it wrote last; a row whose sign is younger than thirty seconds is refused beside, an older one may be taken over. Asked and written under the gate's lock. A run that lost its place ends. No new column | `corlith-kernel/src/imports.rs` (`Lease`, `refuse_beside`) | `one_run_works_at_a_time`, `a_run_that_lost_its_place_ends`, `a_run_that_ended_early_goes_on` (`import.rs`), `a_sign_of_life_is_one_of_now` |
| BL12 | Fix written: such a file is counted as used and recorded as not made by the import | `corlith-kernel/src/media.rs` (`bring_in`), `tools/imports/run.rs` (`file`) | `a_persons_own_file_and_a_deleted_one_are_left` (`import.rs`) |
| BL13 | Fix written: it is left deleted, counted as kept, and said. A rollback forgets the record, so that a later import brings it again | `tools/imports/run.rs`, `plan.rs`, `entry.rs` (`files_gone`) | the same |
| BL14 | Fix written. The rollback waits for files that nothing uses and only the two minutes still hold, no longer than those, and then ends `rolled_back`. The guide says that it can take so long | `tools/imports/undo.rs`, `corlith-media/src/files.rs` (`just_released`) | `a_rollback_takes_files_redirects_and_menus_along` (`import.rs`), which makes the time pass at once |
| BL15 | Fix written. Whether the link is as it was and has none below is asked in the closure that changes the menu; a menu is deleted only if it is still the one that was read, for the administration too | `imports.rs` (`without_link`), `paths/changes.rs` (`delete_menu_over`), `tools/site.rs` | `a_link_goes_only_while_it_is_as_the_import_left_it`, `a_menu_goes_only_as_it_was_read` |
| BL16 | Fix written: every text that is kept counts | `corlith-import/src/survey.rs` | `every_text_that_is_kept_counts` |
| BL17 | Tests written for all that is named. The invariants of a body are in one file, asserted by the unit tests and the fuzz target. The fuzz target has still not been run | `corlith-import/fuzz/invariants.rs` | `a_rollback_takes_files_redirects_and_menus_along`, `only_what_was_public_is_published`, `one_run_works_at_a_time`, `a_file_is_data` (`import.rs`), `any_text_is_read` |
| Importers, notes without a number | The guide says that fetched files are public, and that which site a file is from is the file's claim. Dates before the year 1000, which MySQL does not hold, are left out as those ahead are. Term ids with a `/` are in the ROADMAP | `docs/guide/moving-a-site.md`, `tools/imports/run.rs` | `a_date_long_ago_is_one_every_database_holds` (`import.rs`) |
| `import.status`, `import.messages` | Taken off the agent interface, with the reason in their definitions | `corlith-kernel/src/tools/imports.rs` | `the_same_call_through_each_front_gives_the_same_result_and_record` (`tools.rs`) |
| New sites | `article` and `page` of a new site have a `formatted_text` body. Sites that have the types keep them. The shared test application keeps plain ones | `corlith-kernel/src/system.rs`, `app.rs` | `a_new_site_takes_bodies_with_their_formatting` (`import.rs`) |
| BL18 | Fix written: said again where the release is published | `.github/workflows/release.yml` | `a_release_is_a_draft_until_everything_is_there` (`xtask`) |
| BL19 | Fix written: draft, signatures, images, attestations, then publishing. A draft of a run that failed gives way, a published release never does. RELEASING says that a version is spent once `publish` has begun | the same, `docs/RELEASING.md` | the same. The workflow has never run |
| BL20 | Guide corrected | `docs/guide/installing.md` | |
| BL21 | Said in RELEASING: the ruleset of the tags is the control, and a token of the reviewer's account can approve | `docs/RELEASING.md` | |
| BL22 | The guide runs the image by its digest. RELEASING names what is not pinned. Dependabot watches the fuzz crates of the import, media and text crates. ARCHITECTURE names `Opaque` and `Boxed` | | |

Each guard was taken out once, on SQLite, and its test seen to fail:

| Removed | Fails |
|---|---|
| An unanswered commit counts as unknown (BL1) | `a_restore_whose_commit_got_no_answer_keeps_what_the_rows_need` |
| The line about a key that is in use (BL2) | `a_server_without_a_ledger_key_holds_what_nothing_vouches_for` |
| The call that asks for room (BL5) | `a_hostile_site_fills_no_disk_and_steers_no_terminal` |
| Making the other side's lines printable; their number (BL6, BL9) | `what_the_other_side_says_is_shown_up_to_a_bound` (each alone) |
| The one claim (BL7) | `a_stop_and_the_replacing_never_both_go_on` |
| The sentence about held plugins (BL8) | `a_way_back_says_when_the_plugins_will_be_held` |
| The refusal of a site that is production (BL10) | `a_production_site_is_not_replaced_by_mistake_or_by_a_lying_file` |
| Only names that `sync` gives; only files as they are in the list | `only_backups_that_sync_made_are_removed` (each alone) |
| The sign of life (BL11) | `a_sign_of_life_is_one_of_now`, `one_run_works_at_a_time` |
| Moving the sign only from its own value (BL11) | `a_run_that_lost_its_place_ends` |
| Both refusals of a rollback beside a run (BL11), together | `one_run_works_at_a_time` |
| Recording who made the file (BL12); what was deleted here (BL13) | `a_persons_own_file_and_a_deleted_one_are_left` (each alone) |
| Waiting for released files (BL14) | `a_rollback_takes_files_redirects_and_menus_along` |
| The link as it was; none below it (BL15) | `a_link_goes_only_while_it_is_as_the_import_left_it` (each alone) |
| The menu as it was read (BL15) | `a_menu_goes_only_as_it_was_read` |
| Counting two of the texts (BL16) | `every_text_that_is_kept_counts` |
| The earliest year | `a_date_long_ago_is_one_every_database_holds` |
| `import.status` kept from agents | `the_same_call_through_each_front_gives_the_same_result_and_record` |
| Formatted bodies of new sites | `a_new_site_takes_bodies_with_their_formatting` |
| "Latest" where the release is published (BL18) | `a_release_is_a_draft_until_everything_is_there` |

One was taken out and **no test failed**: `sync` removes the backup it just made when the line that names it
cannot be printed (BL7). It is in the ROADMAP.

**What was run**, on Windows: on SQLite the unit tests of the backup, import, media, kernel and command
line crates and of `xtask`; `backup`, `import`, `targets`, `tools`, `cli` and `operations_cli` of the
command line; `file_uses`, `kernel`, `media`, `seventeenth_review` and `thirty_first_review` of the kernel;
`cache_surfaces` and `paths` of the admin; `trust_boundary` of the database crate. `import` also on
PostgreSQL, MySQL and MariaDB, and the hostile archives on PostgreSQL and MySQL. Clippy 1.100.1 for the
crates that changed. The fuzz target was compiled.

**Not run:** the tests of `cli` that build or qualify plugins (they start containers), all other test
programs, the browser tests (whose site now has formatted bodies), the fuzz target, the release workflow,
and anything on Linux.
