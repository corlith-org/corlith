# Fifty-seventh review — file ids beside line breaks and in escapes

**This is an agent review. It does not replace the required human review of this security-critical change.**

Tree reviewed: `foundation` at `e5a07b0`, commits `78c6675`, `1fdf317` and `5b27d86`. Windows only, SQLite only. Nothing was fixed, committed or pushed. `git status` is clean, and my scratch and target directories are deleted.

"Demonstrated" means I ran it; "read" means I followed the source. Timings and memory are from optimised builds. Memory was counted by an allocator in a scratch program that treats a grown allocation as grown in place.

## Verdict: go with conditions

The fixes for AU1, AU2, AU3, AU7 and AU9 hold. In the format it was saved with, no file that a text reaches was missed: 0 of 34,211 reaching spellings out of 400,000 generated. I found nothing of High or Medium severity.

Conditions:
1. **AX1**: either close the cheap shapes, or widen the open item and the comments to name what is really missed. The owner should agree which.
2. **AX2**: make the kernel test of AU2 fail without its guard. Today it passes without it.
3. **AX3**: correct the memory figure in the README and in `urls_in`.

## AU1 to AU10

| Finding | Judgement |
|---|---|
| AU1 | **Fixed (demonstrated).** Without the scan of the text as written, five unit tests fail. 2,808 pairs of ids (six spellings, 39 separators, both orders) are all found, apart from one artefact of my generator. |
| AU2 | **Fixed in the function (demonstrated); the kernel test does not hold it (AX2).** Without the "breaks first, then escapes" scan, `a_file_is_named_through_an_escape_broken_by_a_tab_or_line_break` fails. |
| AU3 | **Fixed (demonstrated).** With `USES_VERSION` at 2, `au3_a_site_recorded_at_version_2_is_recorded_again` fails and the other 44 pass. See AX6 for sites already marked 3. |
| AU4 | **Documented, open (read).** The guide and the comment on `USES_VERSION` say what happens. `corlith db record-file-uses` does read everything again whatever the mark. |
| AU5 | **Fixed, with a gap (demonstrated).** `LIST` halved fails `comparing_formatting_elements_is_paid`. `RENDERER_REVISION` back to 3 fails the new test. Dropping the reference-decoded spelling fails two tests. The removed node bound is unreachable (see "Sound"). The revision test misses several changes of output (AX4). |
| AU6 | **Documented; the figure is wrong (AX3).** With the default limits in `urls_in`, `au6_an_address_only_the_parser_finds_is_kept_in_deep_markup` fails, as the status table says. |
| AU7 | **Fixed (demonstrated).** Without `LONGEST`, `no_machine_is_slow_enough_for_any_duration` fails. `tests/limits.rs` passes: 18 tests in 116 s. |
| AU8 | **Corrected (read).** The note in the fifty-third review matches what the fifty-fourth measured. |
| AU9 | **Fixed for Markdown escapes (demonstrated); the class is wider than stated (AX1).** Without the unescaped spelling, the unit test and the kernel test both fail. Limiting the escape to a hyphen, or applying it to the text as written only, also fails the unit test. |
| AU10 | **Mostly corrected (read).** Still wrong: the sentence in `named.rs` on what the markup reader adds (AX1), and the memory figures (AX3). |

## New findings

### AX1 (Low; demonstrated). More addresses are found only while the format renders the text than the open item names

- **Where:** `crates/corlith-media/src/named.rs:19-23` (module comment), `docs/ROADMAP.md` (the open line under the fifty-fourth review), `crates/corlith-kernel/src/file_uses.rs:25-28`.
- **What the documents say:** only two things depend on parsing: where an unquoted attribute ends, and an address continued on the next line of a Markdown quote.
- **What I found:** three more shapes that the search of the text misses and that a format later turns into an address reaching the file.

| Shape | Example (id split in two) | Reaches the file in |
|---|---|---|
| NUL inside a bare address | `see http://example.org/files/0190…\0…5e6f now` | plain, basic, rich, markdown, Markdown with raw HTML |
| An ignored tag inside a bare address | `…/files/0190…</b>…5e6f`, also `<td>`, `<html>`, `<!doctype html>` | basic, rich, Markdown with raw HTML |
| Address continued in a list item | `- <img src="/files/0190…\n  …5e6f">`, also `1. ` | Markdown with raw HTML |
| Address continued in a quote (known) | `> <img src="/files/0190…\n> …5e6f">` | Markdown with raw HTML |

- **Cause of the first two:** the auto-link filter works on the parsed tree. The parser drops NUL in text and ignores stray tags, so the text on both sides becomes one text node, which the filter then links.
- **Cause of the third:** Markdown takes the indentation off a continued line of a list item, as it takes the quote marker.
- **Not affected (demonstrated):** an indented continuation in a plain paragraph or an HTML block. The spaces stay, so nothing is reached.
- **Scenario:** the text is saved while its format does not show the address, and shown later. The format keeps no links or images yet, refuses the text, or is unknown to the process.
- **Evidence (function):** 400,000 generated spellings through six formats. By the text alone, 692 reaching texts are missed for Markdown with raw HTML, 139 for rich, 138 for basic, 68 for markdown and 28 for plain. Saved and shown in the same format: 0 missed.
- **Evidence (site):** a throwaway kernel test. Ordinary saves in `rich` without `a`, and in Markdown with raw HTML without `img`; a collection; then the formats widened. All six files were collected and the widened format addresses each. Two controls with a whole address were kept. NUL was accepted by the save on SQLite.
- **Why Low:** an author only hides a use of their own, and nobody types NUL or a stray tag inside an id by accident. With the built-in formats the quote and list shapes cannot occur at all, because built-in Markdown escapes raw HTML.
- **Fix, cheap part (demonstrated):** search one more spelling: NUL dropped, and after each line break the spaces, tabs and `>` dropped. In the same 400,000 spellings this finds every quote, list and NUL case.
- **Fix, the rest:** ignored tags need the parser. Removing `<…>` by string left 130 cases. The sound fix is to read items again when a text format changes, for example by making the formats' version part of the mark that `recorded()` checks. That closes the whole class, AU9's included.
- **At least:** name all four shapes in the roadmap line and in the `named.rs` comment.

### AX2 (Low; demonstrated). The kernel test of AU2 passes without the fix

- **Where:** `crates/corlith-kernel/tests/file_uses.rs`, `au1_au2_ids_beside_and_across_line_breaks_are_kept`, the `markup` entry.
- **Evidence:** with the "breaks first, then escapes" scan removed from `scan_spellings`, all 45 kernel tests pass. The search from before the fix also finds the test's string.
- **Cause:** the test escapes the id's first character. Version 7 ids start with `0`, whose escape is `%30`. With the tab dropped the text reads `%30…`, and the escape's second digit is the same `0`, so the hyphenated id stands there as written.
- **Consequence:** rule 11 is not met for AU2 at site level. The test did not fail before the fix and does not fail without the guard. The unit test does hold it.
- **Fix:** break the escape of a character whose escape does not end in itself, for example the first hyphen (`%2&#9;D`), and confirm the test fails without the guard.

### AX3 (Low; demonstrated). `urls_in` holds twice what the README and the comment say

- **Where:** `crates/corlith-text/README.md` ("46 MB for 512 KiB", "up to about 90 bytes for each byte"), `crates/corlith-text/src/extract.rs` (comment on `urls_in`).
- **Measured, one `urls_in`:**

| Text | 256 KiB | 512 KiB | 1,000,000 bytes |
|---|---|---|---|
| `x<!>` repeated | 44.1 MB | 88.2 MB | 92.5 MB |
| `<p>x` repeated | 43.1 MB | 86.1 MB | 88.3 MB |
| `<br>` repeated | 22.0 MB | 44.0 MB | 46.1 MB |

- **Cause:** the list of nodes doubles its capacity. 512 KiB of `x<!>` makes 262,147 nodes, three over a power of two, so room for 524,288 is held. The 46 MB was extrapolated from 500 KB, which stays just under.
- The factor is up to about 170 bytes for each byte, not 90. If the allocator copies when the list grows, the moment of growth holds more still; I did not measure that.
- **Fix:** correct both figures. Nothing else changes: it is still linear and bounded by the node limit.

### AX4 (Low; demonstrated). `tests/renderer_revision.rs` misses several changes of output

- **Detected:** revision back to 3, a link's `rel` in another order, Markdown tables off, bare `http://` no longer linked.
- **Not detected (each made alone, the test passes):**
  - a no-break space written as `&#160;` instead of `&nbsp;`;
  - letters outside ASCII kept in heading ids;
  - bare `mailto:` no longer linked;
  - image sizes above the largest allowed kept;
  - images of a listed host refused;
  - raw HTML in Markdown always escaped.
- **Cause:** the texts hold no character outside ASCII, no `mailto:`, no large image size. Only the four built-in formats are rendered, so Markdown with raw HTML sanitised and a policy with image hosts are never used. Site formats carry the same revision in their cache key.
- **Stability:** the digest was the same in three runs and after rebuilds. It depends on the versions of the two parser libraries, which is intended. It also depends on how the standard library prints a string for debugging, which is not: a toolchain that changes that escaping would ask for a new revision with no change of output.
- **Not enforceable by a test:** "never change the digest of a revision that is there".
- **Fix:** add texts for the cases above, render also through a Markdown format with raw HTML sanitised and a policy with one image host, and digest the strings themselves.

### AX5 (Info; demonstrated). One spelling the earlier search found is not found now

- `…%+a…` and `…%+9…` inside an id. The old decoder read a sign as part of the number, so `%+a` became a line break and was dropped.
- No browser or server reads that as an escape, so no use is lost. The old reading was a mistake.
- The status table's "no id the old search found … is missed" holds for the 3,000,000 spellings it generated, and for my 402,808, but not in general.

### AX6 (Info; read). A site already marked 3 is not read again

- `USES_VERSION` has been 3 on `foundation` since `52e5b8a`; public `main` has 2.
- A site that ran a build from between and collected once is marked 3. It will not read its items again for AU1, AU2 and AU9.
- The status table says such a site needs `corlith db record-file-uses` once. The self-hosting guide does not.
- **Fix:** say it in the guide, or raise the version to 4, which costs one pass.

### AX7 (Info; demonstrated). Text inside text is not read

- A string that holds serialised JSON with an escaped line break inside an address (`\"/files/0190…\\n…\"`) is not found.
- A 32-digit id straight after a JSON escape (`caf\u00e9<id>`) is not found.
- A CSS escape in a `style` is not found; the sanitiser drops `style`, so nothing shows it.
- I found no place in the core that stores such strings. A plugin could.

## Answers to the questions

1. **Can a file in use be recorded as unused?** Not in the format the text is saved with (0 of 34,211). Yes for a text saved while its format does not show the address: AX1.
2. **The open item.** True as written, but incomplete (AX1). In ordinary writing it is very unlikely: it needs a site format that keeps raw HTML, an address broken across lines in the middle of the id, and a save in a format that does not show it. A simple fix exists for the quote, list and NUL shapes.
3. **`ids_in`.** Linear, and exactly four copies at worst (see "Sound").
4. **The removed node bound.** Unreachable (see "Sound").
5. **`renderer_revision.rs`.** Detects many changes, not all (AX4). Stable across runs; not run on Linux.
6. **Guards.** 21 removed alone: 20 caught, one survived (AX2). A twenty-second patch did not compile and is not counted. No existing test was weakened: the three commits remove no test line, and the one changed line in `tests/limits.rs` is stricter.
7. **Upgrade steps and comments.** Exact, apart from AX1, AX3 and AX6.

## Checked and found sound

- **`ids_in` on hostile text (demonstrated).** 24 shapes at 1, 2, 4 and 8 MiB. Time per byte is flat: at most 28 ns, 235 ms for 8 MiB. Peak is exactly 4.00 copies in the worst shape (32 MiB for 8 MiB), as the comment claims. The set of ids comes on top: 6.6 MiB for 254,200 ids.
- **Many short strings (demonstrated).** 1,000,000 strings of 12 bytes with every spelling: 659 ns each. 500,000 strings with an id in every spelling: 1.4 µs each.
- **The removed node bound (demonstrated, read).** The old bound was 80,000 nodes plus one for each byte. In 3,513,264 parses (every sequence of up to three of 76 tokens repeated twenty times behind seven prefixes, and 400,000 random ones), nodes that are no elements never exceeded one for each two bytes; `x<!>` is the worst. Elements are bounded by 20,000 plus one for each four bytes. So the old bound could not bind. One slip in the new assertion's form: a text of one character has two such nodes, one more than `len / 2 + 1`; the test never parses one.
- **Ids beside other digits and escapes (demonstrated).** 28 shapes: after an escaped or referenced slash, before an escaped `?` or dot, between escaped spaces, after non-ASCII letters, in escaped braces and `urn`, inside a longer run. Each is found exactly when a request would reach the file.
- **What the server accepts (read).** `Uuid::parse_str` on one path segment, percent-decoded once: 32 digits, hyphenated, braced, `urn:uuid:`. Each form holds a spelling the scan finds.
- **Other characters (demonstrated).** A form feed, soft hyphen or zero-width space inside an address reaches nothing. Nor does NUL inside an attribute.
- **The line-break filter (read).** It adds markup inside a broken address; it never joins one.
- **Suites (demonstrated).** `corlith-text`: 98 unit tests and all seven integration files. `corlith-media`: the eight `named` tests. Kernel `tests/file_uses.rs`: 45 tests.

## Not checked

- Linux, CI, clippy, `cargo fmt`, PostgreSQL, MySQL, MariaDB, a real browser. PostgreSQL refuses NUL in JSON, which would rule out the NUL shape there; I did not run it.
- Any memory probe above 150 MB, and the transient of a list that is copied when it grows.
- An old instance beside a new one, run for real.
- Formats and filters added by plugins, and configuration imported from YAML.
- The `corlith-media` tests that need the object store, and the rest of the workspace.
- Whether a plugin in the tree stores serialised JSON or CSS as a string (AX7).

## Status of the findings (added by the author of the fixes)

"Fixed" means written and tested by the author, awaiting independent verification. Each finding was
checked against the code first. AX1 holds, but the fix it calls sound does not close all of it (see
there); the others hold as written. Each guard was removed alone, and the tests named failed without
it.

| Finding | Status |
|---|---|
| AX1 | Confirmed: both kernel tests failed before the fix. Two parts, because they close different orders of events. **Reading again** when a format changes closes "saved, format widened, collected", whatever the spelling and also for filters of plugins. It cannot close the order of this finding's own evidence, "saved, collected, format widened": nothing has changed yet when the file goes. That order is closed for NUL, quotes and list items by the **further spelling** in `ids_in`, and stays open for an address that only parsing brings together (ROADMAP). In 400,000 generated spellings through five formats, every address reached and missed by the text alone holds a tag the parser ignores, but for a few of the generator's own making (an escape that ends in the id's first digit). Tests: `corlith-media` `a_file_is_named_through_what_a_parser_takes_out_of_an_address`; `corlith-text` `rendering_follows_what_decides_the_output_only`; kernel, the eight tests named `ax1_…`; `corlith-cli` `the_file_uses_record_is_checked_against_this_code` |
| AX2 | Confirmed, fixed: `au1_au2_ids_beside_and_across_line_breaks_are_kept` also stores an id with a tab in the escape of its first hyphen, and fails without the "breaks first, then escapes" scan |
| AX3 | Confirmed, corrected in the README and `urls_in`. Measured again with the same figures (88.2 MB for 512 KiB of `x<!>`). What this review did not measure: while the list of nodes moves to twice the room, both stand, 126 MB for 512 KiB |
| AX4 | Confirmed, fixed: texts for all six cases and for attributes, Markdown that keeps raw HTML, a format with an image host, and a digest of the strings themselves. Each of the six changes, made alone, fails the test now. The output of revision 4 is unchanged; only what is digested changed |
| AX5 | Confirmed, corrected by a note in the fifty-fourth review's table |
| AX6 | Confirmed, fixed: `USES_VERSION` is 4. It has to rise for AX1 as well, since plain values name more than before and version 3 kept no record of the formats. Public `main` has 2, so a released site is read once either way. Test: `ax6_a_site_recorded_at_version_3_is_recorded_again` |
| AX7 | Confirmed, documented (`named.rs`, ROADMAP) |
| The slip in the new assertion (see "Checked and found sound") | Confirmed, corrected: `every_node_is_counted` allows for one text of one character, and parses one |

**How AX1's reading again works.** The record holds a digest of the formats the items were read with:
name, filters with their revisions, policy, limits and the renderer revision, not label or version.
It is the same on every instance of a build and after a restart. Collection compares it with the
formats stored at that moment, not with a cache.

- *After a change* the next collection run reads every item that holds formatted text again, 20 to a
  transaction, keeps how far it got after each batch, and goes on there if it is stopped. The run
  that ends the reading collects. However many changes there were, it is one reading for each hourly
  run. A place that cannot be read holds collection, as before.
- *A format changed during the reading* holds that run; the next reads again.
- *A save with outdated formats* (an instance that has not heard of the change, or a save under way)
  is caught by reading again, before each collection, the revisions written since an hour before the
  last run. Saves themselves do and wait for nothing more than before.
- *What an administrator sees:* a warning on the dashboard and `/healthz` from the start of the
  reading to its end, and a line in `corlith db check-file-uses`. `corlith db record-file-uses` reads
  everything at once, without the job's time limit.

Still open: see the lines under this review in the ROADMAP.

**This is an agent review; human review of the security-critical change it covers remains outstanding.**
