# Seventy-sixth security review: the importer's new parts and the fixes of the seventy-fourth (2026-12-24)

## Scope and method

**Scope.** The tree at `028ebf2`, in a worktree of its own, reset to that commit.
- Part A: `git diff f09dc12 028ebf2` (53 files, about 6,300 lines): custom fields, `import inspect`, other old addresses, translations, menu links, the database's clock, `/admin/imports` with its rollback, and BO2.
- Part B: `git diff 66c4a1b f09dc12` (20 files, about 850 lines): BO1, BO3, BO4, BO5.
- Not in scope: the approval inbox and undo. Two questions for that part are noted at the end of the findings.

Nothing was changed, committed or pushed. No container was started, stopped or removed. No outside host was asked.

**Read.**
- `docs/AGENTS.md`, the seventy-fourth review with its status table, and the documentation diffs of both ranges (ARCHITECTURE, PAGES, ROADMAP, RELEASING, the guide on moving a site).
- In full: `corlith-import` `values.rs`, `inspect.rs`, `mapping.rs`, `source.rs`, `lib.rs`; the kernel's `imports.rs`, `imports/page.rs`, `tools/imports.rs` and `tools/imports/{custom,entry,inspect,links,places,plan,run}.rs`; the admin's `imports.rs` and its test file.
- By their diffs, with the code they lean on: `survey.rs`, `wordpress_export.rs` (also its reading helpers and limits), `model.rs` (`plain_line`, `unseen`), `tools/imports/undo.rs`, `tools/site.rs`, `tools/mod.rs`, `tools/scan.rs`, `paths/{changes,mod,resolve}.rs`, `access.rs`, `items.rs`, the step-up coverage list.
- Around them: `person_present`, `may_undo`, `require_now`, `authority_now`, `require_step_up`, `agents::may_read`, `carried`, `principal_for`; `redirect_location`, `redirect_at_in`, `canonicalise`, `reserved_by`; `create_translation_logged`, `completed`, `visible_translation_in`; `Cardinality::allows`; `database_clock`.
- Part B: every changed line of `release.yml` and the whole `publish` job, `schedule.rs`, `s3.rs`, `restore.rs`, `backup.rs`, `sync.rs`, and the tests `hostile.rs` and `tests/agents.rs`.
- The two frontend pages were only searched for raw HTML and for links built from data: none.

**Ran.** Nothing. Every statement below is from reading. No build folder and no scratch file was made.

**Not done.**
- No guard was taken out to see its test fail (rule 11 rests on the authors' tables).
- `body.rs` and `xml.rs` were not read again: they did not change.
- Not read: the `xtask` tests of the release workflow (238 lines), the frontend tests, and the command line's `tests/import.rs` beyond its test names and the translation test's outline.
- The release workflow has never run. What `gh`, `docker buildx` and the registry answer is from memory.
- Nothing on PostgreSQL, MySQL, MariaDB or Linux. No load was simulated; bounds were judged by reading.

## Verdict per area

| Area | Verdict |
|---|---|
| The export file as an attack: reader of serialised values, limits, memory | **Go** |
| `import inspect`: masked examples, the proposed mapping file, `--write` | **Go with conditions**: BQ3, BQ4 |
| Custom fields | **Go** |
| Old addresses, `/?p=` and `page_id`, the redirects form | **Go with conditions**: BQ1, BQ5 |
| Translations | **Go** (BQ6 is a note) |
| Menu links | **Go** |
| `/admin/imports` and its rollback | **Go with conditions**: BQ2, and the tests named in BQ7 |
| The database clock | **Go** |
| BO2 | **Go**: closed |
| BO1, BO3, BO4, BO5 | **Go**; BO3 with the condition it already had: one manual run and one pre-release before the first real release (BQ8) |
| Tests and documents | **Go with conditions**: BQ4 (a test's name), BQ5 (a sentence), BQ7 |

Nothing Critical, High or Medium. Five Low, four Info.

What is right, one line each:

- **Serialised values.** Depth 8, 1,000 values, 256 KiB and 40 characters per number are enforced before anything is taken. A lying length fails on the slice. Bytes that are no UTF-8 fail. No capacity is reserved from a count the file gives. Objects, references and a second layer of serialising are refused whole.
- **Memory.** An entry's own values count against the 16 MiB text budget of one item and against 20 times the terms limit. The survey keeps none of them. The inspection keeps at most 100 types, 500 names each, 20 numbers and 8 part names per name.
- **Terminal and messages.** Every name, title and message goes through `plain_line`, which takes out control characters, line and paragraph separators and reordering marks. Custom field values are never repeated in a message; only names are.
- **The proposed mapping file.** Keys are quoted as JSON strings and everything else from the file stands in comments that cannot hold a line break, so no setting can be injected. The file gives nobody an account. What is written was parsed and placed first.
- **`--write`.** `create_new` opens nothing that is there and follows no link at the last part of the path. The operator's only.
- **Custom fields.** A value reaches only a field the operator's mapping file names, of the type the entries go to. Field definitions have no private, secret or computed kind; fields hidden from a principal are dropped by the access layer, and the importer is the operator. Formatted text goes through the format's sanitiser. A link must pass the `url` type's own check (http or https). A reference is only to an entry or term an import of the same site recorded, a file only to one of the old library that was brought. Compositions and references to accounts are refused.
- **Old addresses.** Every source goes through `redirect_source` and `kept_at`: reserved paths, the front page, an existing alias or redirect and a language's prefix are refused, but for BQ5. An import leads only to an item or to a checked path of this site, never to a foreign host. A redirect to an item is answered only when the visitor may see the item.
- **The page cache and the home page.** The cache holds props inside the handlers, so nothing cached answers in place of a kept number. A home request costs one more cached lookup only when its query has `p` or `page_id` with digits. The lookup cache it reaches is the one every unknown path reaches already.
- **Translations.** Created through the same access check as every translation. A type with review stages comes unpublished. A translation whose original is not published is not shown (`completed` refuses without the original).
- **Menu links.** The digest covers title, target, position, state and parent. A change is made only inside the menu's own save, compared again there. Links below a link move with it. "Until somebody changes them here" holds.
- **Rollback in the admin.** Step-up is required. A token, an agent and unattended work are refused by an allow-list. `import.administer` is asked again at every deletion, and the principal is read anew, so a lost right or a blocked account stops it at the next thing. Two rollbacks at once: one is refused under the gate's lock. Only records with `made` go, each held to the revision the import wrote. A circle is opened only among unchanged items of the same run. A deletion the account may not make is kept and said.
- **The clock.** Signs are given, taken and judged by the database's time. The machine's monotonic timer only decides when to give the next one.

## BO1 to BO5

| Finding | Status | By | Note |
|---|---|---|---|
| BO1 | Closed | read | The message names a key made in this restore, says the plugins are not in place and the server stays off, and names the next step by the way in. The test asserts the plugin's absence on purpose. Not run here. |
| BO2 | Closed | read | Refused by the actor in the three read handles and in the three page functions. Every reader of the runs and messages goes through one of them. The test covers both fronts for both tools with empty input, and the page; a call that names a run takes the same handles. |
| BO3 | Closed, as far as reading tells | read | No expression is interpolated into a script, and the tag name reaches bash and awk only as an environment variable. A draft gives way only to equal sums. Every look-up that fails stops the run. Never run at GitHub: BQ8. |
| BO4 | Closed | read | The redirect is caught in the transport, for every request. The error names the two settings and not the target. No other crate can choose the transport. |
| BO5 | Closed | read | The match over the fronts is exhaustive, so a new one does not compile. Only an account's own save at the admin or the web API moves a schedule. A person's own token at the web API still does, as decided. |

## Findings

### BQ1 — Low — `/?p=12` tells a visitor which old numbers are held back here

- **Where.** `crates/corlith-kernel/src/paths/resolve.rs:268-277` and `:299-320`; `crates/corlith-admin/src/site.rs:331-337`.
- **What happens.** When a redirect is kept for a number and its item is not visible to the visitor, `answer` gives "not found", and `old_number` passes that on as the answer. When no redirect is kept for the number, the page itself answers: the home page, a listing, an item. So `/?p=12` is a 404 and `/?p=13` is the home page.
- **Why it matters.** A visitor who counts through the numbers learns which entries of the old site were brought and then withdrawn here. For a redirect at a plain path there is no such difference, because an unknown path is a 404 too. It is small, since the numbers are those of the old site, which was public; but it is a new door that tells a hidden item from none.
- **Sureness.** High, by reading. Not run.
- **Fix.** In `old_number`, fall through (`None`) when the redirect has no location for this visitor, so the page answers as if no number were kept. Add the case to the test of the other old addresses.

### BQ2 — Low — A rollback begun in the admin goes on after its session ended

- **Where.** `crates/corlith-kernel/src/tools/mod.rs:340-360` and `:212-225`; `crates/corlith-kernel/src/tools/site.rs:885-892` and `:2237-2256`.
- **What happens.** The task that carries the rollback out keeps the invoker of the request. Before each deletion it asks whether the actor is a session's (a fact of the request, which never changes) and whether the account holds `import.administer` now. It reads the principal with `principal_for`, without the credential epoch. So signing out, "end all sessions" and a password change do not stop it. Taking the permission away or blocking the account does stop it.
- **Why it matters.** The case is a session and password somebody else has. The owner's first answer is to change the password and end the sessions, and the deletions go on for minutes. The reach is bounded: only what the import made and nobody changed. ARCHITECTURE says rightly what is asked at each deletion; it does not say that the session is not.
- **Sureness.** High, by reading. No test covers it; the ROADMAP says that none takes a right away in the middle either.
- **Fix.** Carry the session's credential epoch into the task and read the principal with `principal_for_session` before each deletion, ending the rollback when it is anonymous. Or say in ARCHITECTURE and the guide that only the permission and the account stop it. Test both a lost right and ended sessions in the middle.

### BQ3 — Low — `import inspect` shows the keys of values with parts as they are

- **Where.** `crates/corlith-import/src/inspect.rs:137-143`; `crates/corlith-kernel/src/tools/imports/inspect.rs:227-231` and `:402-415`.
- **What happens.** For a list that is no row, up to eight keys are kept with `plain_line(key, 40)` and shown unmasked: on the terminal, in the JSON output and in the comments of the proposed mapping file ("a value with the parts …"). The module's first lines, the tool's summary, ARCHITECTURE and the guide all say that no value is shown.
- **Why it matters.** Keys are often data: a map from mail addresses, account names or numbers of people to something. Whoever prepares an import then reads them, and they stand in a file written with the default file mode.
- **Sureness.** High, by reading.
- **Fix.** Show a key only when it looks like the name of a part (ASCII letters, digits, `_` and `-`, short, and the same keys in most values of the name); mask it like an example otherwise. Extend `names_are_counted_with_their_shape_and_no_value_is_shown` by a list keyed by an address.

### BQ4 — Low — The mapping file's alias check refuses ordinary names, and a test says otherwise

- **Where.** `crates/corlith-import/src/mapping.rs:165-174`; `crates/corlith-kernel/src/tools/imports/inspect.rs:136-142`, `:342-344`, `:359-367`; the test at `:458-513`.
- **What happens.**
  1. The check splits each line at spaces and refuses any word that begins with `&` or `*`, also inside a quoted key. A custom field, type, term set or menu called `Q &A` or `price *net` is written as `"Q &A": skip`, which the check refuses. `import inspect --write` then ends with "no mapping file can be proposed" for the whole file, and a mapping written by hand cannot name it without an escape.
  2. The author lines begin with `#` in the first column. The cut at ` #` does not find that, so a login name with such a word breaks `--write` too, from inside a comment.
  3. The test `a_proposal_reads_whatever_the_file_calls_things` uses a name whose `&c *d` stand after ` #`, where the check does not look. It does not prove what its name says.
  4. The other way round, whatever stands after ` #` inside a quoted text is not checked, and `{"a":&x 1,"b":*x}` has no space before the mark. The check is no bound on aliases; the YAML reader's own limit and the 256 KiB are. The file is the operator's, so this is only a note.
- **Why it matters.** A hostile or merely unusual export makes the one command fail that is meant to help with it. Nothing private is at stake.
- **Sureness.** High, by reading the split and the quoted form. Not run.
- **Fix.** Let the YAML reader refuse anchors and aliases (walk its events, or parse to a value first and refuse on the reader's own signal) instead of looking at text. Add `Q &A`, `x *y` and a login name of that kind to the test.

### BQ5 — Low — A path with an encoded `?` becomes a numbered source without the checks of its path

- **Where.** `crates/corlith-kernel/src/paths/changes.rs:144-170`; `crates/corlith-paths/src/canonical.rs:51-53` and `:91-121`; `crates/corlith-paths/src/reserved.rs:80-92`; `docs/ARCHITECTURE.md` ("so no redirect can take over a query of this site").
- **What happens.** `redirect_source` takes the numbered way only when the text has a literal `?`. A canonical path may hold a `?` that was written `%3F`. So `/api%3Fp=12` has no literal `?`, becomes the canonical "path" `/api?p=12`, and is checked as one segment `api?p=12`, which is not reserved. The stored source is the same text a numbered one has, and `old_number` finds it for the request `/api?p=12`. The same holds for `/%3Fp=12` against the front-page rule. Both the redirects form and an export's `<link>` reach it.
- **Why it matters.** Little: it answers only for a reserved first segment that has no route of its own at that exact path, only for that number, and from an import it leads only to an item the import brought. But the rule "nothing under a reserved path" has a way round, and the sentence in ARCHITECTURE is too strong in any case: a kept `/shop?p=2` does take that one query from a page at `/shop`, by design.
- **Sureness.** Medium, by reading. That no reserved name contains `?` after cleaning was not checked against the list; not run.
- **Fix.** Refuse a canonical source that holds `?` or `#` unless `numbered` made it. Reword the sentence to "only the very path and number".

### BQ6 — Info — What the file says of a translation is followed where the original says otherwise

- **Where.** `crates/corlith-kernel/src/tools/imports/run.rs:492-505`, `:572-581`; `crates/corlith-kernel/src/tools/imports/entry.rs:363`; `crates/corlith-kernel/src/language/translation.rs:485-505`.
- **What happens.**
  - A translation that is published in the file is stored as published also when its original is a draft, was protected by a password, or was unpublished here by a person. It is not shown, because the original is not; the run counts it as brought and says nothing. Its old address is kept and leads nowhere.
  - A later file can add a translation to an item a person changed here since the import. The item itself is left, as promised, but it gains a public language version nobody here looked at.
  - An old address is kept by the state the file gives, not by the state here. ARCHITECTURE's table says "it is published here". Nothing is disclosed: the redirect is answered only for a visible item.
- **Sureness.** Medium-high, by reading.
- **Fix.** Say in the entry's messages that the original is not published, and that an original was changed here; or bring such a translation unpublished.

### BQ7 — Info — Tests that are missing, and names that say more than is shown

- No test sends a token or an agent's token to `POST /admin/imports/{id}/rollback`; the refusal is from reading (`require_step_up`, `person_present`).
- No test reads the audit records of a rollback begun in the admin: that each deletion names the person and the tool is from reading.
- No test begins two rollbacks at once through the page.
- When the account is blocked or loses the right in the middle, the run's row ends as `partly_rolled_back`, but the end is not recorded in the audit log (the gate refuses the actor), and what was kept in the last pass is not written. Not tested.
- BO5: a person's token on the agent interface is covered by the unit test of the list only, not by a request.
- BO2: both tools are tested with empty input only.
- `no_machines_clock_decides_whether_an_import_works` is a search of the source's text. It holds what it says as long as the section headings it cuts at stay.
- The home page takes any `X-Inertia` header as a visit; the fallback asks for the value `true`. It matters only for a redirect to another site.

### BQ8 — Info — The release workflow's new steps rest on texts nobody has seen yet

- **Where.** `.github/workflows/release.yml`, the steps "An image of this version is the one built here" and "A draft of the release".
- **What happens.**
  - "The registry has no such tag" is read from an error line that ends in `: not found`. Any other text stops the run, which is the safe side. What the registry answers for a package that does not exist yet, at the very first release, is not known; it may stop there.
  - An existing joined image is compared byte for byte with the output of `imagetools create --dry-run`. If the two ever differ in form, a rightful re-run is refused as "spent". Safe, but only a real run shows it.
  - A hostile tag name reaches nothing: the trigger takes `v*.*.*`, the check job holds it to the crate's version before `publish` runs, and it is only ever an environment variable or a quoted argument. A draft somebody planted with other sums stops the release; whoever can do that can do more.
- **Fix.** None in the code. Keep the condition of the seventy-fourth review: one manual run and one pre-release before the first real release, and read these two steps' logs then.

### BQ9 — Info — Small things

- A masked example keeps every character that is neither a letter nor a digit, among them symbols and some combining marks. A value made only of such characters is shown as it is.
- `unseen` does not list the invisible tag characters (U+E0001, U+E0020 to U+E007F). They can stand in a name on the terminal.
- A plain text that happens to look serialised (`a:1 to b:2;`) is refused as malformed and left out, and told.
- The mapping file `--write` makes has the default file mode. It holds login names and display names of the old site's authors.
- `Inspection` derives `Debug` and keeps up to twenty real numbers of a name in a private field; nothing prints it today.

### For the part that comes later (not judged here)

- If a person approves an agent's proposed call of `import.status` or `import.messages` in the inbox, as whom does it run, and does the result go back to the agent? `by_a_person` looks at the actor only.
- If a person approves an agent's proposed change, the save is the person's at a front that moves a schedule (BO5). Has the person seen what is saved?

## Status of the findings after the fixes

"Fix written" means fix written, awaiting independent verification. Each finding was checked against
the code first, and none was wrong. Two details: `/shop?colour=red` was taken as a redirect's source too,
with a plain `?` and not only an encoded one (BQ5), and there were three ways to tell an Inertia visit, not
two (BQ7: the maintenance answer had its own).

| Finding | Status | Where | Test |
|---|---|---|---|
| BQ1 | Fix written. A kept number that leads nowhere for the visitor is as if it were not kept, at the home page and at every other path | `corlith-kernel/src/paths/resolve.rs` (`old_number`, `answer`) | `a_kept_number_of_a_hidden_entry_answers_as_if_none_were_kept` (admin `imports.rs`): status, headers and body against a number nobody kept, at `/`, at an item's address and at an unknown path, as a page and as a visit |
| BQ2 | Fix written. The task carries the credential epoch of the session and reads the account with it before each deletion. Its end is recorded whatever ended it, with the reason, and the page says it. Signing out in the one browser moves no epoch: the work goes on (ARCHITECTURE and the guide say so) | `corlith-kernel/src/tools/mod.rs` (`roll_back_import`, `account_now`), `tools/site.rs` (`may_undo`), `imports.rs` (`end`), `tools/imports/undo.rs`, `principal.rs` | `a_rollback_ends_with_the_right_and_the_session_it_was_begun_with`: a lost right, a blocked account, ended sessions, a new password, a sign-out, each after the first deletion |
| BQ3 | Fix written. A key is shown when it looks like the name of a part and more than half of at least two values with parts have it; masked otherwise | `corlith-import/src/inspect.rs`, `corlith-kernel/src/tools/imports/inspect.rs` | `a_key_that_may_be_data_is_masked`, `a_proposal_is_written_whatever_things_are_called` |
| BQ4 | Fix written. The YAML reader finds anchors and aliases: it reads the text once with every `&` made a `*`, and ends at the first alias of nothing | `corlith-import/src/mapping.rs` (`refuse_aliases`) | `names_may_hold_the_signs_of_anchors_and_aliases`, `no_anchor_and_no_alias_is_followed` (with a file that would become gigabytes), `a_proposal_reads_whatever_the_file_calls_things`, `a_proposal_is_written_whatever_things_are_called` |
| BQ5 | Fix written. A canonical source with a `?` or `#` is refused unless `numbered` made it; the sentence is corrected | `corlith-kernel/src/paths/changes.rs` (`redirect_source`), `docs/ARCHITECTURE.md` | `managed_redirects_and_every_open_redirect_shape` |
| BQ6 | Fix written, as messages (`note`) of the entry; what is published does not change | `corlith-kernel/src/tools/imports/run.rs` (`of_original`) | `a_translation_says_how_its_original_stands_here` |
| BQ7 | Fix written: the missing tests, and one function that tells an Inertia visit (`corlith_http::inertia::is_inertia`) | `corlith-http/src/inertia/mod.rs`, and the tests | `no_token_rolls_an_import_back`, `a_rollback_is_one_and_every_deletion_names_who_made_it`, `bo2_no_agent_reads_what_imports_did_and_a_person_does_on_every_front` (with a run named) |
| BQ8 | Nothing in the code. RELEASING called the manual run optional; it now asks for it and for a pre-release before the first real release | `docs/RELEASING.md` | none: only a real run shows it |
| BQ9 | Fix written: `unseen` holds the tag characters and what else Unicode ignores by default (the signs that choose a form go from names only, not from bodies); a value of signs alone is masked, and so is every sign beyond ASCII; the mapping file is its owner's alone on Unix; `Debug` prints no kept number or key. That a text which looks serialised is refused and told stays as it is | `corlith-import/src/model.rs`, `inspect.rs`, `corlith-kernel/src/imports.rs` (`write_new`) | `a_line_holds_nothing_a_terminal_would_act_on`, `signs_and_numbers_kept_are_not_shown`; the file mode in `inspecting_a_file_proposes_a_mapping`, on Unix only |

The tests of BQ1, BQ2 and BQ5 were seen to fail against the code as it was. One thing the review took from
reading does not hold (BQ7): the record of an item's deletion names the person, the session and the
front, but not the tool; the records of the rollback's beginning and end do (ROADMAP).

Each guard was taken out once and the test run (rule 11), on Windows and SQLite:

| Removed | Fails |
|---|---|
| BQ1: a kept number that leads nowhere is answered 404 | `a_kept_number_of_a_hidden_entry_answers_as_if_none_were_kept` |
| BQ2: the account is read without the epoch; the end asks for the permission; writing down what was kept asks for it (each by itself) | `a_rollback_ends_with_the_right_and_the_session_it_was_begun_with` |
| BQ3: any key passes for a part's name; one value is enough; it need not be in most; a key twice in one value counts twice (each by itself) | `a_key_that_may_be_data_is_masked` |
| BQ4: nothing looks for anchors and aliases; only an alias of nothing is found | `no_anchor_and_no_alias_is_followed` |
| BQ5: a canonical source may hold `?` and `#` | `managed_redirects_and_every_open_redirect_shape` |
| BQ6: an original that is not published, or was changed here, is not mentioned (each by itself) | `a_translation_says_how_its_original_stands_here` |
| BQ9: signs alone are shown; signs beyond ASCII are; `Debug` prints numbers | `signs_and_numbers_kept_are_not_shown` |
| BQ9: `Debug` prints keys | `a_key_that_may_be_data_is_masked` |
| BQ9: tag characters are seen; the signs that choose a form stay in a line | `a_line_holds_nothing_a_terminal_would_act_on` |

The file mode was not tested: it exists on Unix only.

## What a person should read before release, in order

1. `crates/corlith-kernel/src/paths/resolve.rs:268-320` and `crates/corlith-admin/src/site.rs:324-340` — the answer to a kept number, and what it tells when the item is hidden (BQ1).
2. `crates/corlith-kernel/src/paths/changes.rs:144-170` and `:238-266`, with `crates/corlith-paths/src/canonical.rs:91-121` — what a source may be, and the `?` that comes in encoded (BQ5).
3. `crates/corlith-kernel/src/tools/mod.rs:335-360`, `crates/corlith-kernel/src/tools/site.rs:883-892` and `:2206-2310` — the rollback that goes on after the answer, and what it asks at each deletion (BQ2).
4. `crates/corlith-kernel/src/imports.rs:1007-1075` and `:1159-1235` — what may go in a rollback, and the circle.
5. `crates/corlith-import/src/values.rs:68-88` and `:152-277` — the reader of serialised values.
6. `crates/corlith-import/src/inspect.rs:116-200` and `crates/corlith-kernel/src/tools/imports/inspect.rs:227-233`, `:341-452` — what is shown of values, and the proposed file (BQ3).
7. `crates/corlith-import/src/mapping.rs:157-209` — the alias check (BQ4).
8. `crates/corlith-kernel/src/tools/imports/custom.rs:236-346` and `crates/corlith-kernel/src/tools/imports/places.rs:697-751` — which field a value may reach, and as what.
9. `crates/corlith-kernel/src/tools/imports/places.rs:849-968` and `crates/corlith-kernel/src/tools/imports/run.rs:485-584` — which entries are joined, and what is published and kept (BQ6).
10. `crates/corlith-kernel/src/tools/imports/links.rs:137-232` — when a menu link follows the file.
11. `crates/corlith-kernel/src/imports.rs:130-247` and `:719-857` — the lease and the database's clock.
12. `crates/corlith-kernel/src/imports.rs:1320-1326`, `crates/corlith-kernel/src/tools/site.rs:1771-1797` and `crates/corlith-kernel/src/imports/page.rs:82-131` — who reads what imports did (BO2).
13. `.github/workflows/release.yml:249-333`, with the table in `docs/RELEASING.md` under "Before it signs or pushes anything" — a spent version (BO3, BQ8).
14. `crates/corlith-kernel/src/editorial/schedule.rs:828-880` — the fronts whose saves a schedule follows (BO5).
15. `crates/corlith-media/src/storage/s3.rs:84-170` and `crates/corlith-backup/src/restore.rs:243-285` — the redirect that is a setting's fault (BO4), and the message after a lost answer (BO1).
