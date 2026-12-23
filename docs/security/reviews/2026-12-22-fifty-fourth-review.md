# Fifty-fourth review — memory of parsed text and files named in refused text

**This is an agent review. It does not replace the required human review of this security-critical change.**

Tree reviewed: `foundation` at `6d6374c`, commits `52e5b8a`, `0ae48a6` and `fb6b398`. Windows only, SQLite only. Nothing was fixed, committed or pushed. The worktree is clean again, and my scratch and target directories are deleted.

"Demonstrated" means I ran it; "read" means I followed the source. Timings and memory peaks are from optimised builds unless marked. Memory was counted by an allocator in a scratch program.

## Verdict: go with conditions

The three fixes hold. I found nothing of High or Medium severity. I could not make a short text hold a large tree, found no superlinear step, and could not make sanitised output unsafe. The tree matches the reference for every spelling of `annotation-xml` I tried.

What I did find is two ways an id is still missed by `named_files` (both older than this change, both in the code it extended), a version constant no test holds, and several low points.

Conditions:
1. AU1 and AU2 fixed, or accepted by Aaron as outside this change. Both are small changes to `ids_in`.
2. AU3: add a test that holds the rise of `USES_VERSION`.
3. AU4: say in the upgrade notes that instances on the old code must stop before collection is trusted.

## Earlier findings

| Finding | Judgement |
|---|---|
| AT1 | **Fixed (demonstrated).** The original shape is refused with `TooManyElements { 22588 }` after 9.5 ms, holding 5.9 MB. Accepted texts of 20 KB held at most 8.5 MB in one parse. Removing any of the three length rules, or the listing of each URL once, fails a test. A file named by references in refused markup is kept by a real collection (kernel test passes). A site marked 2 reads its items again and ends marked 3 (my throwaway test). |
| AT2 | **Fixed (demonstrated).** Time per byte is flat from 512 KiB to 4 MiB in ten shapes. The worst was 165 ns per byte: 87 ms for 512 KiB, 689 ms for 4 MiB, about 1.4 s for 8 MiB (extrapolated). 250 differing elements and 2 MiB are refused after 202 ms. The charge is tested, its size is not (AU5). |
| AT3 | **Fixed (demonstrated).** Each of the four guards, removed alone, fails the test the status table names for it. |
| AT4 | **Fixed, with a cost (demonstrated).** The test passes pinned to two cores beside a running build. The bound now has no absolute ceiling (AU7). Not run on Linux. |
| AT5 | **Documented (read).** `Limits` and the README say what the code does, and `how_deep_markup_may_be_at_raised_limits` passes. |
| AT6 | **Fixed (demonstrated).** 23,712 combinations of spelling, parent and content, and 300,000 random fragments, serialise identically to the reference tree. Removing either half of the guard fails two tests. |

## New findings

### AU1 (Low; demonstrated; predates the change, which extends the same code). A 32-digit id at the start of a line is missed.

- **Where:** `crates/corlith-media/src/named.rs:77-83` (`ids_in`), `:173-180` (`scan`).
- **Cause:** tabs and line breaks are removed from every spelling before the scan, and a run of hex digits counts only if it is exactly 32 long. So a line break between two hex digits joins two runs into one that is too long. No spelling is scanned as written.
- **Scenario:** a key/value entry holding `<id>\n<id>` in the form without hyphens.
- **Evidence (function):** missed in `"the file\n0190f1c2…"`, `"version 2\n…"`, two ids on two lines, two ids with a tab between, after CR LF, and with `%0A` between. Found: the hyphenated form in the same places, and the id after `/files/`.
- **Evidence (site):** a throwaway kernel test stored `<id>\n<id>` in a key/value entry and ran a collection. The second file was collected; a control entry with one id was kept.
- **Why Low:** the site's own addresses are hyphenated and follow a `/`. Only a list of bare ids written by a person or a plugin is hit.
- **Fix:** scan each spelling as written as well as cleaned.

### AU2 (Low; demonstrated; predates in part). A tab or line break inside a percent escape hides the id.

- **Where:** `named.rs:74-83`.
- **Cause:** `ids_in` decodes percent escapes first and removes tabs and line breaks afterwards. A browser removes them first. The new reference decoding has the same order, so `%6&#9;6` and `%6&Tab;6` are missed too.
- **Scenario:** `<img src="/files/0190%6&#9;61c2-…">` in markup that is not formatted text (a key/value entry, a configuration string).
- **Evidence (function):** seven spellings missed: a raw line break, tab or CR inside the escape, `&#9;`, `&Tab;`, `&NewLine;`, and `&#37;6&#10;6`.
- **Evidence (site):** a throwaway kernel test stored such an `img` in a key/value entry. The file was collected; a control with a plain percent escape was kept.
- **What is safe:** formatted text. The `rich` format writes the address out as `%66`, and the rendered output is read. Refused text is shown escaped.
- **Why Low:** nobody writes this by accident, and an author can only hide a use of their own.
- **Fix:** remove tabs and line breaks before percent-decoding, in both the plain and the reference-decoded spelling.

### AU3 (Low; demonstrated). No test holds `USES_VERSION` at 3.

- **Where:** `crates/corlith-kernel/src/file_uses.rs:62`; `tests/file_uses.rs`.
- **Evidence:** with the constant set back to 2, all 40 tests of `tests/file_uses.rs` pass. Only my throwaway test failed (an item stored with no record on a site marked 2).
- **Cause:** every test names the constant, or removes the mark altogether. None starts from the previous version.
- **Not run:** the CLI tests and the kernel's unit tests with this change. By reading, they also only name the constant.
- **Fix:** a test that marks the site 2, stores an item past the recorder that names a file only by references in refused markup, collects, and asserts the file is kept and the mark is 3.

### AU4 (Low; read). An instance on the old code can still lose the file while both run.

- **Where:** `crates/corlith-kernel/src/media.rs:757-785`; `file_uses.rs:893-903`.
- **Sound part:** the hold itself. A site below 3 collects nothing until every place is recorded. A failed place or an interrupted pass leaves the mark unset. Once the mark is 3, old code refuses to collect. Collection has one entry point.
- **Gap 1:** until the new code has set the mark, an old instance still sees 2 and collects on the old record.
- **Gap 2:** an old instance that saves an item after the new pass has read it records with the old reading. Items are not read again before later collections; only configuration, key/value entries, working copies and redirects are.
- **Fix:** state in the upgrade notes that old instances must be stopped first. This holds for every rise of the version, not only this one.

### AU5 (Low; demonstrated). Four changes can be undone without a test failing.

I removed 29 guards one at a time (16 in `corlith-text`, 12 in `named.rs`, and `USES_VERSION`). One removal was badly made and is not counted; 23 were caught. Besides AU3, these survived:

- **The size of `LIST`** (`steps.rs`). Set to 0 or to 24, all tests pass, because they use the constant by name. Removing the term from `sorting()` is caught. So the charge is tested, the calibration behind the AT2 figures is not.
- **`RENDERER_REVISION`** (`format.rs:18`). Set back to 3, all tests pass. Cached output from before the `annotation-xml` change would then be served on. Both outputs are sanitised, so this is not a safety matter.
- **Nodes following the length** (`dom.rs`, `max_nodes`). Derived from the limit alone, all tests pass. I believe the length part can never bind: nodes that are not elements need bytes of their own. Either say so or drop it from the README's list.
- **The reference-decoded spelling without percent-decoding** (`named.rs:77`). Dropped from the list, all tests pass. I found no real address that needs it.

### AU6 (Low; demonstrated). At the ceiling a parse holds about 90 bytes for each byte of dense markup.

- **Where:** `crates/corlith-text/src/extract.rs:224` (`urls_in` uses `Limits::CEILING` for every stored string).
- **Measured, one `urls_in`:**

| Text | Size | Peak |
|---|---|---|
| `x<!>` repeated | 250 KB / 500 KB / 1 MB | 22 / 44 / 88 MB |
| `<p>x` repeated | 1 MB | 84 MB |
| `<br>` repeated | 1 MB | 44 MB |
| One `srcset` of 251,460 different URLs | 1 MB | 20 MB |

- This is linear, so the claim "memory follows the length" holds. The factor is what remains.
- A 512 KiB field of `x<!>` makes `urls_in` hold about 46 MB on every save. Rendering the same text at the default limits stops at 80,000 nodes.
- A stored string of 4 MB would hold about 350 MB (extrapolated; I kept probes under 150 MB).
- Not new, and not a regression.
- **Fix, for the owner to weigh:** the second fix the fifty-third review offered, the default limits in `urls_in` for texts within the default input size. `ids_in` now covers what a refusal would miss.

### AU7 (Info; demonstrated). The time bound no longer has a ceiling.

- **Where:** `crates/corlith-text/tests/limits.rs:20-45`.
- A render passes if it takes under 20 s, or under thirty times the ordinary text on the same machine. A change that slows ordinary text as much as hostile text passes at any duration.
- This relaxes two assertions that were absolute before. The module comment says the step-count tests are the real detector, and AT3 confirms that.
- **Measured, test profile, control taken after every render:**

| Run | Result | Largest ratio | Slowest render |
|---|---|---|---|
| All cores | 17 pass in 199 s | 8.45 | 5.5 s |
| Pinned to two cores, two test threads, a build on the other cores | 17 pass in 239 s | 8.4 | 8.6 s |

- The control itself varied from 0.27 s to 2.4 s within one run. A failure needs a ratio of 30 three times in a row; I do not expect it.
- **Fix:** keep a generous absolute bound beside the ratio.

### AU8 (Info; demonstrated). What is newly refused, and newly removed.

- **Default limits:** nothing. Of 1,024 renders of generated documents (articles, office paste, unclosed fonts, page-builder wrappers, mail threads, Markdown; 2 KB to 4 MB; nine formats), 883 were accepted by both versions with identical output and 141 refused by both.
- **Raised limits:** pages where every paragraph opens a `font` and never closes it, in 16 or more variants.
  - 400 paragraphs (35 KB) with `max_depth` 256: `TooComplex`.
  - 1,000 paragraphs (88 KB) at the ceiling: `TooManyElements { 41972 }`.
  - 45 open fonts, then 16,000 closed font tags (630 KB): `TooComplex`.
  - Up to 8 variants: accepted at every size tried.
- The status table describes this as "thousands of formatting tags". That is true of the serialised text; the author wrote 400.
- **Annotations:** an unclosed `<math><annotation-xml encoding=text/html>` now takes the rest of the text with it, as the reference tree nests it. Of 30,000 random fragments in nine formats, 391 outputs differ, all with such an annotation. Three fragments are newly `TooDeep`, for depth inside a formula that would be dropped anyway.

### AU9 (Info; read). The open item on Markdown escapes is true as written, with one limit.

- An id broken up by `\-` is found only through the rendered output. A refused text is shown through `TextService::render`, which escapes it, so nothing loads. I confirmed the escaped display for all four formats.
- The limit: the reading is made with the format as it is at the save. Nothing reads stored items again when a format's limits are raised or its policy widened.
- A text stored while refused and accepted later would show the file with no record. Saves are validated, so this needs a path without validation, or a text kept unchanged after a limit was lowered. I did not build this case.

### AU10 (Info; read). Words that differ from the code.

- `named.rs` module comment and `ARCHITECTURE.md`: "any spelling … percent-encoded, spelled with character references, tabs and line breaks removed" is not true for AU1 and AU2.
- `SafeHtml::urls` comment lists `href`, `src`, `poster`, `cite` and `srcset`; the code also reads `action` and `data` (older than this change).
- README, memory: the node budget is listed as a bound of its own (see AU5).
- The other figures I checked are right: 0.15 s and 2.4 s for refusals, 12 MB for 20 KB, nine times for the slowest input, the three length rules, and the test names in the status table.

## Checked and found sound

- **`ids_in` on 8 MiB (demonstrated).** Sixteen shapes: 43 to 236 ms, 13 to 40 MB beside the text (two to five copies). Linear. One `&#` followed by 8 MiB of digits is read once. 254,201 different ids in 8 MiB: 236 ms.
- **Many small strings (demonstrated).** 200,000 strings of `<b>` in one value: 216 ms and 1.5 MB, about a microsecond for each parse.
- **Extractors (demonstrated).** `urls`, `toc`, `plain_text` and `summary` on every rendered output of the memory probe and of about 270,000 differential renders: none refused output that rendering accepted. By reading, the ceiling's budgets are never below those of the format that rendered it.
- **Spellings that are not misses (demonstrated).** A reference without semicolon followed by digits, a percent sign percent-encoded, a reference percent-encoded, a doubled reference, a CSS escape in `src`: the server does not reach the file by these either. In Markdown a tab inside an escape is written out as `%09`, which reaches nothing.
- **Named references (read).** None stands for a hex digit or a hyphen; only `&percnt;`, `&Tab;` and `&NewLine;` matter, and each is tested.
- **Refused text (demonstrated, read).** An id spelled by references in a text every format refuses is found. Hyphens escaped in Markdown are found whenever the text renders.
- **Sanitised output (demonstrated).** 60,000 fragments heavy in MathML, SVG, style, noscript, comments and known mutation payloads, through five formats (the built-in four and Markdown with raw HTML sanitised): 300,000 outputs pass the suite's own checker and are unchanged by `restore`. Parsed again inside a paragraph, a table cell, an SVG `foreignObject`, a MathML annotation and after a comment, none gained a script, style, form control or event attribute.
- **The reference** is the same parser library with another tree, not a browser. By reading, the encoding is compared as the standard says: whole value, ASCII case only.
- **Tests (demonstrated).** `corlith-text`: 98 unit tests and all seven integration files pass optimised; `tests/limits.rs` passes in the test profile. `corlith-media`: the five `named` tests pass. Kernel: `tests/file_uses.rs`, 40 tests, pass.

## Not checked

- Linux, CI, clippy, `cargo fmt`, PostgreSQL, MySQL, MariaDB, a real browser.
- Any run of 8 MB, or any probe above 150 MB; those figures are extrapolated.
- The 28 `corlith-media` tests that need containers, and the rest of the workspace's tests.
- The kernel AT1 test with reference decoding removed (the `corlith-media` unit test catches it; the kernel test by reading only).
- An old instance beside a new one, run for real (AU4 is from reading).
- What the recorder does with a refused text saved unchanged (AU9).
- Formats added by plugins, and a format table that is out of date in one instance.
- The scanner and the step table beyond what this change touched; the fifty-third review covered them.

## Status of the findings (added by the author of the fixes)

"Fixed" means written and tested by the author, awaiting independent verification. Every finding was
confirmed first; none was wrong. Each guard was removed alone, and the tests named failed without it.
Windows and SQLite only.

| Finding | Status |
|---|---|
| AU1 | Confirmed, fixed: `ids_in` searches each spelling with its tabs and line breaks as well as without them. Tests: `corlith-media` `a_line_break_separates_bare_ids_as_well_as_splitting_one`; kernel `au1_au2_ids_beside_and_across_line_breaks_are_kept` |
| AU2 | Confirmed, fixed: the breaks are also dropped before the percent escapes are decoded, in the text as written and with its references decoded. Tests: `a_file_is_named_through_an_escape_broken_by_a_tab_or_line_break` and the kernel test of AU1. `ids_in` stays linear. In 18 shapes of 8 MiB it took 10 to 311 ms and at most 31 MB beside the text (49 to 261 ms and 17 to 36 MB before), because a spelling that changes nothing is not searched again. No id the old search found in 3,000,000 generated spellings is missed. (Fifty-seventh review AX5: not so in general. The old search also read `%+a` and `%+9` as escapes, which no browser or server does; an id broken by one is not found any more, and names nothing.) |
| AU3 | Confirmed, fixed: `au3_a_site_recorded_at_version_2_is_recorded_again`. `USES_VERSION` stays 3: public `main` has 2 and no release has recorded 3, so 3 covers AU1, AU2 and AU9 too. A development site already marked 3 needs `corlith db record-file-uses` once. (Since the fifty-seventh review the version is 4, and such a site is read again by itself) |
| AU4 | Confirmed, documented: the upgrade steps and notes of the self-hosting guide, and `USES_VERSION`. Not closed in code. The first gap needs a second mark (the new version claimed at start-up, completed after the pass), with the recovery after a rollback and the checks of the mark changed to match. The second needs a check in every item's save by the *older* release. Closing only the first would not make a rolling upgrade safe, so neither is a simple change; recorded in the roadmap |
| AU5 | Confirmed. `LIST`: `comparing_formatting_elements_is_paid` holds the sizes of the charges and the steps of one comparison. `RENDERER_REVISION`: `tests/renderer_revision.rs` ties a digest of what the built-in formats produce to each revision. Nodes following the length: removed, since it can never bind (the parser copies elements only, and the other nodes take two bytes or more of the text on average, which `every_node_is_counted` holds). Reference-decoded spelling: tested on its own now |
| AU6 | Confirmed, documented (`urls_in`, README), not changed: a file use would be lost. In an unquoted `href` whose id is split by `&#10;`, with a line break and `abbr=x` behind it, only the parser knows that the second break ends the address. More than 48 elements deep, the default limits refuse that markup. (The figures of this finding are too low: 88 MB for 512 KiB, up to 170 bytes for each byte; fifty-seventh review AX3.) `au6_an_address_only_the_parser_finds_is_kept_in_deep_markup` fails with the default limits |
| AU7 | Confirmed, fixed: two minutes at most, beside the ratio. Test: `no_machine_is_slow_enough_for_any_duration` |
| AU8 | Confirmed, corrected by a note in the fifty-third review |
| AU9 | Built, and reached by an ordinary save: Markdown with `\-` in an image's address, saved while the format's policy has no images, named nothing. The file was collected, and the text showed a missing image once the policy allowed images. Fixed: `ids_in` also searches the text without its Markdown escapes, whatever the format does with it. Tests: `a_file_is_named_through_markdown_escapes`; kernel `au9_a_file_is_kept_while_its_texts_format_does_not_show_it` (an image dropped, a text refused) |
| AU10 | Confirmed, corrected: the module comment of `named.rs`, ARCHITECTURE, `SafeHtml::urls`, `Limits`, `steps.rs` and the README |

Still open: an address continued on the next line of a Markdown quote, in a format that keeps raw
HTML, is found only while the format renders the text; and AU4's gaps for a rolling upgrade.

**This is an agent review; human review of the security-critical change it covers remains outstanding.**
