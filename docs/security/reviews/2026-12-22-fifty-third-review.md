# Fifty-third review — the step budget of `corlith-text`

**This is an agent review. It does not replace the required human review of this security-critical change.**

Tree reviewed: `foundation` at `b70bd08`, diff `3c2773a..foundation` for `crates/corlith-text` and `crates/corlith-i18n`. Windows only. Nothing was fixed, committed, pushed or merged.

## Verdict: go with conditions

I could not break the step budget. I found no superlinear path, no cost that escapes it, no partial tree in use and no panic. The table in `src/steps.rs` matches the library's source, and a count of the library's unpaid work confirms it. What I did find is one pre-existing memory amplification that contradicts the memory claim, and several low-severity points.

Conditions:
1. AT1 fixed, or accepted by Aaron as outside this change. It predates the change.
2. AT2: correct the figures in the README and the status table, or raise the two constants.
3. AT3: add the missing test input (small).

"Demonstrated" means I ran it; "read" means I followed the source. Timings are one optimised parse on Windows unless marked.

## Earlier findings

| Finding | Judgement |
|---|---|
| AR1 | **Fixed (demonstrated).** Both original inputs are refused with `TooComplex`: 23 ms and 34 ms at the default limits (control 18 ms). At the ceiling, 1.6 MB takes 57 ms and 4 MB takes 150 ms, so growth is linear. |
| AR2 | **Fixed (demonstrated).** `<table>` plus 524,280 newlines makes 5 nodes. `<!>`, `<?>` and `x<!>` repeated are refused with `TooManyNodes { 80000 }`. The bound is on the limit, not on the bytes; see AT1. |
| AR3 | **Fixed (demonstrated).** The 2,336-paragraph font document renders in `rich` (43 ms) and `basic` (15 ms). Six other ordinary documents I generated were also accepted (listed below). |
| AR4 | **Fixed, one figure optimistic (demonstrated).** Depth times tokens is paid: every 2 MB shape at depth 254 is refused in 0.09–0.34 s. The slowest refused shape I found takes 0.50 s for 2 MB, about 2 s for 8 MB, against "at most 1.5 s" in the status table (AT2). |
| AR5 | **Fixed in substance (demonstrated).** Removing a guard is caught in 19 of 23 cases (AT3). The 20 s bound still has a thin margin (AT4). |

## New findings

### AT1 (Medium; demonstrated; predates the change). A 10 KB text makes `urls_in` hold 100 MB.

- **Where:** `crates/corlith-text/src/extract.rs:201-203` (`urls_in` parses with `Limits::CEILING`); called on stored text as written at `crates/corlith-kernel/src/file_uses.rs:187`.
- **Scenario:** `<p>`, then 250 nested `<b c0>` … `<b c249>`, then `<p>x` 1,990 times: 9,853 bytes. Each paragraph re-creates the 250 elements.
- **Measured:** accepted in 134 ms with 501,734 nodes; the working set grew from 6 MB to 106 MB. It spent 37 M of the 67 M steps, so no budget stops it.
- **Why it matters:** this runs on every site, whatever limits its formats have. The render path refuses the same text at 20,000 elements (2.2 KB version: `TooManyElements` in 6 ms).
- **Against the claim:** memory is bounded by the element limit, as the README says, but it is not proportional to the bytes parsed. A tenth of the paragraphs (3.7 KB) holds 20 MB.
- **Fix:** let the elements and nodes a parse may make follow the bytes it pays for (for example `max_elements.min(paid_bytes / 4)`), or give `urls_in` the default limits for text within the default input size.

### AT2 (Low; demonstrated). A step costs up to 2.7 ns, so the published times are low.

- **Where:** `crates/corlith-text/src/steps.rs:35-45` (`VISIT`, `COPY`); `dom.rs:715-721` (`sorting`); `dom.rs:1008-1015`.
- **Cause:** comparing a formatting tag with each open one of its name clones and sorts two attribute lists (two allocations), charged 32 steps. Measured 2.1–2.7 ns per step there; walks cost 0.3–1.8 ns per step.
- **Scenario:** 45 nested `<b title=N>` with different values, then `<b title=z>x</b>` 19,000 times (300 KB). `title` survives the `rich` policy, so every later parse pays again.

| Measurement | Time |
|---|---|
| One parse, accepted, 47 M of 67 M steps | 100–127 ms |
| `rich` render (with a URL in front, so every stage parses) | 554 ms |
| `toc`, `plain_text`, `urls` and `summary` on the result | about 500 ms more |
| Ceiling, 2 MB, 250 nested: refused | 0.50 s (about 2 s for 8 MB, extrapolated) |
| Ceiling, 2 MB, accepted `rich` renders | 0.8–1.4 s, extraction up to 2.5 s more |

- An 8 MB render at the ceiling extrapolates to 3–5.5 s. The status table says 1.5 s refused and about 4 s accepted.
- All of this is linear in the bytes. It is a constant, not an escape.
- **Fix:** raise `COPY` to about 48, or add a fixed charge per comparison with attributes; then state the measured range instead of "about a nanosecond".

### AT3 (Low; demonstrated). Four guards can be removed without any test failing.

I disabled 23 guards one at a time and ran the unit tests and `tests/limits.rs` in an optimised build (the latter without `hostile_input_ends_quickly_in_every_format`). Nineteen were caught, nearly all by the exact step-count assertions, which cannot flake. These survived:

- **Skipping tokens after an overflow** (`dom.rs:1069-1072`). This is the only thing that bounds a raw-text piece, which has no size limit. With it removed, `<b>`, 250 `<div>`, `<plaintext>` and 2 MB of newlines goes from 98 ms to 444 ms at the ceiling (NUL: 237 ms to 611 ms). The hostile-input test also passes without it.
- **Characters read for a heading's id** (`filters/heading_ids.rs`, the `spend(READ)` line). The existing test only exercises the `VISIT` half.
- **Copies charged at `create_element`** (`dom.rs:837`, the `attrs.len() * COPY` term). Redundant with the attribute count budget; either test it or say so.
- **Text moved by `merge_text`** (`dom.rs:375`). The parser never reaches it (read).

**Fix:** add the plaintext shape to `hostile()` and to `reading_hostile_markup_is_linear`; add a nested-heading test with long punctuation in one text node.

### AT4 (Low; demonstrated). The 20-second bound has a threefold margin on a fast desktop.

- **Where:** `crates/corlith-text/tests/limits.rs:13`, `:222-250`.
- **Measured, test profile:** the slowest render is 6.2 s (`markdown`, "end tags out of scope of many attributes"), then 5.6 s and 4.7 s ("empty comments"). The whole file takes 169 s.
- **Why:** the slow ones are linear passes over escaped text in an unoptimised build, so the bound measures the build profile more than the budget.
- **Risk:** four format threads plus the file's other tests on a two- or four-core Linux runner could pass 20 s. I did not see it fail and could not check CI.
- **Fix:** raise the bound (the step assertions are the real detector now), or build this crate's tests optimised.

### AT5 (Info; demonstrated). Deep but harmless markup above 512 KiB is refused at raised limits.

- `<p>x</p>` repeated under 254 `<div>` (2 MB, ceiling) gives `TooComplex`; under 60 `<div>` it is accepted (0.94 s).
- This follows from 128 steps per byte. `ordinary_markup_takes_a_small_part_of_its_steps` only covers the default limits, and the README's "an eighth" holds only there.

### AT6 (Info; demonstrated; predates the change, listed as unchecked in the fifty-first review). The tree differs from the reference DOM at `annotation-xml encoding=text/html`.

- 544 of 200,000 generated fragments differed from `markup5ever_rcdom`, counting this and the serializer's deliberate extra newline in `pre`, `textarea` and `listing`.
- The sink does not treat it as an integration point, so content after it lands outside `math` and is kept. The sanitiser's output has no MathML, so I see no security effect.

## Checked and found sound

- **The table against the library, line by line (read).** Every loop over open elements, the active formatting list, template modes and pending table text in `tree_builder/mod.rs` and `rules.rs` either calls `elem_name` or `same_node` at each stop or is in the table. The 14 names in `charge_formatting` are exactly the library's formatting set.
- **The unpaid work, counted (demonstrated).** I ran the tests against a copy of html5ever 0.40.1 with counters on marker passes, list walks back to a marker, elements shifted by `Vec::remove` and `insert`, attribute sorts and list pops.
  - Over 300,000 generated programs and 21 hand-made ones (at three scales each), unpaid work never passed 0.30 × (steps spent + 16 × bytes), and the ratio did not grow with size.
  - That covers the marker count: cells, captions, objects and templates left behind in every combination I could build.
- **Combining costs (read, then demonstrated).** A stack thousands deep cannot be built cheaply. Each formatting tag pays for the whole stack and list, so list × stack is paid before any single token can spend it. The deep-stack shapes, with scope boundaries added to dodge the walks, all end in `TooComplex` in 42–49 ms.
- **Work before a budget is looked at (read; demonstrated).** Every tag ends its piece, and after an overflow each token is skipped, so the overshoot is one token. The plaintext shapes are refused in 27–68 ms at the default limits.
- **No superlinear shape (demonstrated).** About 100 hand-made shapes at 512 KB took at most 50 ms; 20,000 random three-part shapes took at most 261 ns per byte.
- **Same tree as the reference (demonstrated).** 1,000,000 generated fragments, heavy in formatting, tables, objects, select and foreign content, parsed in pieces under the budget and serialised identically to `markup5ever_rcdom` once the AT6 units and `template` were left out.
- **Ordinary and pasted markup (demonstrated).** Accepted in `rich`: page-builder output with twelve wrappers, an office mail with open fonts and nested tables (also in `basic`), a 500 KB article, a 9,000-cell table, lists 22 deep, an 11,000-line code listing. At the ceiling, the article and the page-builder output at four times the size were accepted.
- **Markdown (demonstrated).** 51 pathological shapes through the filter alone at 32, 128 and 512 KB: all linear, at most 37 ms; output at most 7 MB. Wide tables and reused link definitions are capped by the library.
- **Sanitiser, filters and extractors (read).** `clean`, `clean_attributes`, `auto_link`, `plain_text`, `urls_of` and `truncate` visit each node a fixed number of times. `heading_ids` and `toc` pay from their own steps.
- **No partial tree, no panic (read; no panic in any run).** Overflow is checked after every piece and after the end. The scanner's slices fall on character boundaries.
- **Tests (demonstrated).** Unit tests pass in the test profile (88 in 12.5 s, the scanner's debug assertion live). `tests/limits.rs` passes (16 in 169 s). The other five integration files pass optimised.

## Not checked

- Linux, CI, clippy, `cargo fmt`, any other crate. The kernel's use of `urls_in` only as far as the call site.
- Output against the old code at `3c2773a` directly; I compared with the reference DOM instead.
- A full 8 MB run. Ceiling figures are from 2 MB and extrapolated; the AT1 probe was kept to 100 MB.
- Templates against a reference: the reference serializer does not write template contents, so the comparison is meaningless.
- The scanner beyond reading it; the fifty-first review fuzzed it and it changed by 32 lines.
- Non-SIMD targets, where the tokenizer splits text differently.
- The i18n change in the same diff (`unseen_char`), beyond reading it.
- Memory of the library's own lists, beyond reasoning that entries match elements one to one.

## Status of the findings (added by the author of the fixes)

"Fixed" means written and tested by the author, awaiting independent verification. Every finding
was confirmed first. Timings and peaks of allocated memory are of one optimised parse (`urls_in`)
on Windows, on a machine busy with other builds.

| Finding | Status |
|---|---|
| AT1 | Confirmed, fixed. The peak was 136 MB for 9,853 bytes; the text is now refused with 8.5 MB, after 10 ms instead of 130 to 200. Elements (and so nodes), attributes and their bytes follow the length of the text above what the default limits allow, in every parse (`src/steps.rs`). The ordinary and pasted documents of the tests are accepted at the default limits and at three times their elements. **Two more things were found.** (a) The list of URLs could be far larger than the tree: a `srcset` of 4,000 candidates copied into paragraphs. Each URL is now listed once. (b) A refusal in `urls_in` was read as "names nothing" (`file_uses.rs`): a file whose address is spelled with character references (`&#48;`) in a refused text had no use recorded and was collected. That held for every earlier refusal, too. `corlith_media::named::ids_in` now decodes character references itself, without a parser, and `USES_VERSION` is 3, so existing sites are read once more before anything is collected. Tests: `a_short_text_cannot_make_a_large_tree`, `what_a_tree_may_hold_follows_the_bytes_parsed`, `ordinary_markup_is_accepted_at_raised_limits`, `each_url_is_listed_once_where_it_first_appears`; `corlith-media` `a_file_is_named_through_character_references_without_a_markup_reader`; kernel `at1_a_file_named_in_markup_too_large_to_parse_is_kept` |
| AT2 | Confirmed, fixed: each list of attributes copied for a comparison costs 48 steps besides its attributes. Comparing now takes 0.4 to 1.1 ns per step (up to 2.3 before); all shapes measured take 0.2 to 1.5 ns, and a text of NUL characters up to 2.3 ns, because the tokenizer reports each as an error. 250 differing elements and 2 MB are refused after 0.2 s (0.6 before). The README and ARCHITECTURE state the range; the fifty-first review has a correction note |
| AT3 | Confirmed; all four guards are kept, each with a test that counts steps: `nothing_is_built_once_a_budget_is_spent`, `every_reading_of_a_headings_text_is_paid`, `copying_attributes_into_an_element_made_again_is_paid`, `a_text_joined_to_another_is_paid` (on the tree itself: no markup reaches it). The plaintext shapes are also in `hostile()` and in the test of growth, which cannot find the first guard missing: the time stays linear without it |
| AT4 | Confirmed, fixed: the bound stays 20 s, or thirty times what ordinary text takes on the same machine at that moment if that is more, and an input is too slow only if it is three times in a row. The slowest input takes nine times as long as ordinary text. Not run on Linux |
| AT5 | Confirmed, documented (`Limits`, README): above 512 KiB, text that is hardly more than tags may be about 100 elements deep, and one with a few words in each element as deep as the ceiling allows. A test holds both. Raising the steps for deep markup would raise the time for a byte, so nothing was changed |
| AT6 | Confirmed, fixed: the sink says which `annotation-xml` holds HTML. Such content is now removed with its formula, as a browser reads it, where it was kept beside it before; `RENDERER_REVISION` is 4 for that. Test: `mathml_annotations_in_html_hold_html`, checked against the reference DOM |

What this changes for authors: at raised limits, a text whose open formatting elements make more
than 20,000 elements and one for every four bytes is refused; and at any limits, thousands of
formatting tags with attributes among dozens of open ones that differ. Of 160,000 generated
fragments without such an annotation, rendered in eight formats, every output, text and table of
contents is byte for byte what it was.

Still open: a file named only by what rendering brings together (an id broken up by a Markdown
escape) is not found in a text its format refuses to render. Such a text is shown escaped and
loads nothing. No run on Linux, and none of 8 MB that is accepted.

**Corrections (fifty-fourth review, AU5, AU8 to AU10).** The table and the text below it are as
written at the time; this is what the code does.

- AT1: nodes that are no elements have only the limit as a budget, four for each of `max_elements`.
  Their number follows the length without one, because the parser
  copies none and they take two bytes of the text or more on average. The search of the text itself decoded character references, but missed ids beside line breaks and
  across a percent escape broken by a tab or line break (AU1, AU2). It reads both now.
- "Thousands of formatting tags" is what the parser makes of the text, not what an author writes. At
  raised limits, a page in which every paragraph opens a `font` and never closes it, in 16 or more
  variants, was refused with 400 paragraphs (35 KB) at a depth of 256, and with 1,000 (88 KB) at the
  ceiling. At the default limits nothing is newly refused.
- AT4: the bound of a render is 20 s, or thirty times what ordinary text takes if that is more, and
  two minutes at most.
- AT6: an `annotation-xml` of HTML that is never closed takes the rest of the text with it, as in the
  reference tree. The rest is then removed with the formula, or refused as too deep.
- The open file named only by a Markdown escape is read from the text itself now (AU9), whether its
  format renders the text or not. What only rendering or parsing brings together is still not found
  in a text that is refused: an address continued on the next line of a Markdown quote, and one
  whose end only the parser knows.

**This is an agent review; human review of the security-critical change it covers remains outstanding.**
